//! Only known Native preferences may cross the backup boundary. Paths,
//! provider credentials, startup and the dialog-history opt-in stay local.
use super::*;
use std::{collections::BTreeMap, ptr::null};
use windows_sys::Win32::Storage::FileSystem::{
    CommitTransaction, CreateTransaction, RollbackTransaction,
};

pub(super) type Profile = BTreeMap<String, Option<Vec<u8>>>;
const FAILED: &str = "无法更新 Native 设置，原设置与数据目录未切换。";
const RETIRED_AI_DEFAULTS: &str = "AIDefaultsV1";

// A limit of four denotes REG_DWORD. All other values are REG_BINARY.
fn fields() -> impl Iterator<Item = (String, usize)> {
    [
        "Theme",
        platform_win::locale::KEY,
        "MainColor",
        "BorderRadius",
        "SkinOpacity",
        "Tools",
        "ToolbarLayout",
        "Clipboard",
        "ClipboardPanelSize",
        "SelectionResultSize",
        "SelectionClipboardFallback",
        "ScreenshotHistory",
        "ScreenshotHistoryLimit",
        "ScreenshotHistoryAlertMiB",
        "CaptureOutputStylePreset",
        "LongCaptureHorizontal",
        "AfterOcr",
        crate::local_ocr::KEY,
        PrivacyRules::KEY,
        "PinZoomStep",
        TRAY.0,
        TRAY_INSTANT.0,
        GAME.0,
        LOG.0,
        OCR.0,
        AI.0,
        TRANSLATION.0,
        DOUBLE_COPY.0,
        SIMPLE_TOOLBAR.0,
        pinned_tools::KEY,
        COMPACT.0,
        SHUTTER.0,
        CAPTURE_CURSOR.0,
        AUTO_SAVE_COPY.0,
        KEEP_SERIAL.0,
        crate::settings::USAGE.0,
    ]
    .into_iter()
    .map(|name| (name.to_owned(), 4))
    .chain(crate::home::KEY_COMMANDS.map(|cmd| (format!("Shortcut.{cmd}"), 4)))
    .chain(
        [
            (favorites::KEY, favorites::MAX_BYTES),
            ("ClipboardPolicyV1", 40_000),
            ("LocalSearchV1", crate::settings::search::MAX_BYTES),
            ("RecordingSettingsV1", crate::settings::recording::MAX_BYTES),
            ("AIToolbarV1", 2 * 1024 * 1024),
            ("UpdateSource", crate::update::SOURCE_LIMIT),
            ("SelectionMask", 96),
            ("ScreenshotWatermark", 2048),
            ("ScreenshotNameTemplate", 1024),
            ("CustomCss", crate::settings::skin::MAX_CSS_BYTES),
        ]
        .map(|(name, limit)| (name.to_owned(), limit)),
    )
    .chain(
        [
            "Rect",
            "Ellipse",
            "Arrow",
            "Line",
            "Pen",
            "Highlight",
            "Text",
            "Serial",
            "Blur",
        ]
        .map(|tool| (format!("CaptureStyle.{tool}"), 10)),
    )
}

pub(super) fn snapshot() -> Result<Profile, &'static str> {
    fields()
        .map(|(name, limit)| {
            let bytes = if limit == 4 {
                preferences::read_number(&name).map(|n| n.map(|v| v.to_le_bytes().to_vec()))
            } else {
                preferences::binary(&name, limit)
            }
            .map_err(|_| "无法完整读取偏好设置，备份已停止")?;
            Ok((name, bytes))
        })
        .collect()
}

pub(super) fn valid(values: &Profile) -> bool {
    // Accept the retired key in older backups. Only fields() are exported or applied.
    let mut allowed: BTreeMap<_, _> = fields().collect();
    allowed.insert(RETIRED_AI_DEFAULTS.to_owned(), 2 * 1024 * 1024);
    !values.is_empty()
        && values.iter().all(|(name, data)| {
            allowed.get(name).is_some_and(|&limit| {
                data.as_ref().is_none_or(|v| {
                    if name == platform_win::locale::KEY {
                        <[u8; 4]>::try_from(v.as_slice()).is_ok_and(|bytes| {
                            (u32::from_le_bytes(bytes) as usize)
                                < platform_win::locale::Language::ALL.len()
                        })
                    } else if name == crate::local_ocr::KEY {
                        <[u8; 4]>::try_from(v.as_slice()).is_ok_and(|bytes| {
                            crate::local_ocr::Options::valid(u32::from_le_bytes(bytes))
                        })
                    } else if name == favorites::KEY {
                        favorites::Favorites::decode(v).is_some()
                    } else if name == pinned_tools::KEY {
                        <[u8; 4]>::try_from(v.as_slice()).is_ok_and(|bytes| {
                            pinned_tools::Slots::decode(u32::from_le_bytes(bytes)).is_some()
                        })
                    } else if name == TRAY_INSTANT.0 || name == SIMPLE_TOOLBAR.0 {
                        <[u8; 4]>::try_from(v.as_slice())
                            .is_ok_and(|bytes| u32::from_le_bytes(bytes) <= 1)
                    } else if name == PrivacyRules::KEY {
                        <[u8; 4]>::try_from(v.as_slice()).is_ok_and(|bytes| {
                            PrivacyRules::decode(u32::from_le_bytes(bytes)).is_some()
                        })
                    } else if limit == 4 {
                        v.len() == 4
                    } else {
                        v.len() <= limit
                    }
                })
            })
        })
}

#[test]
fn screenshot_slots_are_optional_and_reject_unknown_or_duplicate_tools() {
    let mut profile = Profile::from([(SIMPLE_TOOLBAR.0.to_owned(), None)]);
    assert!(valid(&profile));
    for (value, ok) in [(0u32, true), (1, true), (2, false)] {
        profile.insert(SIMPLE_TOOLBAR.0.to_owned(), Some(value.to_le_bytes().to_vec()));
        assert_eq!(valid(&profile), ok);
    }
    profile.insert(SIMPLE_TOOLBAR.0.to_owned(), None);
    for (value, ok) in [(0u32, true), (0x102, true), (0x101, false), (0xff, false)] {
        profile.insert(pinned_tools::KEY.to_owned(), Some(value.to_le_bytes().to_vec()));
        assert_eq!(valid(&profile), ok);
    }
}

#[test]
fn tray_quick_capture_is_optional_and_strictly_boolean() {
    let mut values = Profile::from([(TRAY.0.to_owned(), None)]);
    assert!(valid(&values));
    for flag in 0u32..=2 {
        values.insert(TRAY_INSTANT.0.to_owned(), Some(flag.to_le_bytes().to_vec()));
        assert_eq!(valid(&values), flag <= 1);
    }
}

#[test]
fn manual_selection_paths_are_local_and_never_part_of_a_profile() {
    let key = crate::home::manual::KEY;
    assert!(fields().all(|(name, _)| name != key));
    assert!(!valid(&Profile::from([(key.to_owned(), Some(vec![1]))])));
}

#[test]
fn selection_ocr_consent_is_never_restored_from_a_profile() {
    let profile = Profile::from([(
        "SelectionWincOcr".to_owned(),
        Some(1u32.to_le_bytes().to_vec()),
    )]);
    assert!(!valid(&profile));
}

#[test]
fn image_translation_consent_is_never_imported_from_a_profile() {
    let profile = Profile::from([("AIImageTranslationConsentV1".to_owned(), Some(vec![1]))]);
    assert!(!valid(&profile));
}

#[test]
fn privacy_backup_accepts_older_profiles_and_rejects_invalid_switches() {
    let mut profile = Profile::from([("Theme".to_owned(), None)]);
    assert!(valid(&profile));
    for (value, expected) in [
        (None, true),
        (Some(vec![0; 4]), true),
        (Some(63u32.to_le_bytes().to_vec()), true),
        (Some(64u32.to_le_bytes().to_vec()), false),
        (Some(vec![0; 3]), false),
    ] {
        profile.insert(PrivacyRules::KEY.to_owned(), value);
        assert_eq!(valid(&profile), expected);
    }
}

fn set_value(key: HKEY, name: &str, kind: u32, data: Option<&[u8]>) -> bool {
    let name = platform_win::wide(name);
    unsafe {
        if let Some(data) = data {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                kind,
                data.as_ptr(),
                data.len() as u32,
            ) == ERROR_SUCCESS
        } else {
            matches!(
                RegDeleteValueW(key, name.as_ptr()),
                ERROR_SUCCESS | ERROR_FILE_NOT_FOUND
            )
        }
    }
}

// The location, active screenshot library and preferences become visible
// together. No best-effort sequence of registry writes on the live profile.
fn transaction(write: impl FnOnce(HKEY) -> bool) -> Result<(), &'static str> {
    unsafe {
        let tx = CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, null());
        if tx == INVALID_HANDLE_VALUE || tx.is_null() {
            return Err(FAILED);
        }
        let mut key = null_mut();
        let opened = RegCreateKeyTransactedW(
            HKEY_CURRENT_USER,
            preferences::ROOT,
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
            tx,
            null(),
        ) == ERROR_SUCCESS;
        let written = opened && write(key);
        if opened {
            RegCloseKey(key);
        }
        let committed = written && CommitTransaction(tx) != 0;
        if !committed {
            RollbackTransaction(tx);
        }
        CloseHandle(tx);
        committed.then_some(()).ok_or(FAILED)
    }
}

pub(super) fn publish(
    dest: Option<&Path>,
    values: Option<&Profile>,
    captures: bool,
) -> Result<(), &'static str> {
    transaction(|key| {
        if let Some(profile) = values {
            for (name, limit) in fields() {
                let kind = if limit == 4 { REG_DWORD } else { REG_BINARY };
                if let Some(value) = profile.get(&name)
                    && !set_value(key, &name, kind, value.as_deref())
                {
                    return false;
                }
            }
        }
        (!captures || set_value(key, "ScreenshotHistoryDirectory", REG_BINARY, None))
            && dest.is_none_or(|path| set_value(key, KEY, REG_BINARY, Some(&encode(path))))
    })
}

pub(super) fn reset() -> Result<(), &'static str> {
    // Keep local manual-selection exclusions. Only the dedicated list
    // manager can remove them after explaining that automatic reads resume.
    transaction(|key| {
        fields().all(|(name, _)| set_value(key, &name, REG_BINARY, None))
            && [
                REDUCE_MOTION.0,
                "SaveSelectionConversations",
                "AIProvidersV1",
                "AIImageTranslationConsentV1",
                RETIRED_AI_DEFAULTS,
                "LocalSearchV1",
                crate::settings::search::PanelPlacement::KEY,
                "RecordingSettingsV1",
                "ScreenshotExportDirectory",
                "LastScreenshotDirectory",
                "SkinPath",
                "TranslationBridgeV1",
            ]
            .iter()
            .all(|name| set_value(key, name, REG_BINARY, None))
    })?;
    if auto_start() && !set_auto_start(false) {
        return Err("偏好已重置，但无法取消开机自启。");
    }
    Ok(())
}
