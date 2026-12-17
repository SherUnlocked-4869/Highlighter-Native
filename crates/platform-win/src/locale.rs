//! UI captions only. Leave document text, prompts, protocol keys and user
//! names untouched. Rendering reads a process-local snapshot, never HKCU.
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::{Foundation::*, System::Registry::*, UI::WindowsAndMessaging::WM_APP};
mod backups;
mod general;
mod native;
mod pages;
mod panels;
mod recording;
mod search;
mod shell;
mod tray;
mod usage;

pub const KEY: &str = "InterfaceLanguage";
pub const CHANGED: u32 = WM_APP + 132;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Language {
    #[default]
    Simplified = 0,
    English = 1,
    Traditional = 2,
}

impl Language {
    // Persisted indices, in the same order as the original language menu.
    pub const ALL: [Self; 3] = [Self::Simplified, Self::English, Self::Traditional];

    pub fn name(self) -> &'static str {
        match self {
            Self::Simplified => "简体中文",
            Self::English => "English",
            Self::Traditional => "繁體中文",
        }
    }
}

static ACTIVE: AtomicU32 = AtomicU32::new(0);

pub fn current() -> Language {
    Language::ALL[ACTIVE.load(Ordering::Relaxed) as usize]
}

/// A window message is only a hint. Read the saved setting, ignoring any
/// message payload. Registration happens before a window's final reload.
pub fn reload() -> bool {
    let mut value = 0u32;
    let mut len = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            crate::PREFERENCES,
            crate::wide(KEY).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        )
    };
    match status {
        ERROR_SUCCESS if len == 4 && (value as usize) < Language::ALL.len() => {}
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_UNSUPPORTED_TYPE => {
            value = 0
        }
        _ => return false,
    }
    ACTIVE.swap(value, Ordering::Relaxed) != value
}

pub fn pick<T>(zh: T, en: T, tw: T) -> T {
    match current() {
        Language::Simplified => zh,
        Language::English => en,
        Language::Traditional => tw,
    }
}

/// Canonical captions double as stable search anchors. Translate only at
/// display time, and keep the source caption if a translation is missing.
pub fn tr(key: &str) -> &str {
    localize(key, || {
        common(key)
            .or_else(|| panels::lookup(key))
            .or_else(|| native::lookup(key))
    })
}

/// Original config.usage.* keys carry their zh-CN, English and Traditional
/// columns in one table. Callers that display an original key use this helper
/// because simplified mode normally treats the key itself as the caption.
pub fn usage_text(key: &str) -> &str {
    match usage::lookup3(key) {
        Some((zh, en, tw)) => pick(zh, en, tw),
        None => key,
    }
}

fn common(key: &str) -> Option<(&'static str, &'static str)> {
    general::lookup(key)
        .or_else(|| shell::lookup(key))
        .or_else(|| tray::lookup(key))
        .or_else(|| backups::lookup(key))
        .or_else(|| pages::lookup(key))
        .or_else(|| usage::lookup(key))
        .or_else(|| search::lookup(key))
        .or_else(|| recording::lookup(key))
}

// Short labels take precedence in space-constrained tools. For instance,
// "选择" is the Select tool in the editor but Choose in a folder picker.
pub fn tool_label(key: &str) -> &str {
    localize(key, || {
        native::lookup(key)
            .or_else(|| common(key))
            .or_else(|| panels::lookup(key))
    })
}

pub fn panel_label(key: &str) -> &str {
    localize(key, || {
        panels::lookup(key)
            .or_else(|| common(key))
            .or_else(|| native::lookup(key))
    })
}

fn localize(key: &str, lookup: impl FnOnce() -> Option<(&'static str, &'static str)>) -> &str {
    let language = current();
    if language == Language::Simplified {
        return key;
    }
    let Some((en, tw)) = lookup() else {
        return key;
    };
    if language == Language::English {
        en
    } else {
        tw
    }
}

/// Format only the selected branch. Rust checks each locale's placeholders.
#[macro_export]
macro_rules! tr_format {
    ($zh:literal, $en:literal, $tw:literal $($args:tt)*) => {
        match $crate::locale::current() {
            $crate::locale::Language::Simplified => format!($zh $($args)*),
            $crate::locale::Language::English => format!($en $($args)*),
            $crate::locale::Language::Traditional => format!($tw $($args)*),
        }
    };
}
