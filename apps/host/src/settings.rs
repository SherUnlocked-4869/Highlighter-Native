//! Current-account switches. Read at action boundaries, never in paint loops.
pub mod data;
pub mod diagnostics;
pub mod favorites;
pub mod mask;
pub mod output;
pub mod pinned_tools;
mod privacy;
pub mod recording;
pub mod search;
pub mod skin;
pub mod watermark;
use crate::preferences;
pub use privacy::PrivacyRules;
use std::{
    fs,
    io::{self, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT},
        System::Registry::*,
    },
    core::w,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Switch(&'static str, bool);
pub const TRAY: Switch = Switch("EnableTray", true);
pub const TRAY_INSTANT: Switch = Switch("TrayInstantCapture", false);
pub const GAME: Switch = Switch("GameMode", false);
pub const LOG: Switch = Switch("RunLog", false);
pub const OCR: Switch = Switch("EnableOcr", true);
pub const TRANSLATION: Switch = Switch("EnableTranslation", true);
pub const AI: Switch = Switch("EnableAi", true);
pub const DOUBLE_COPY: Switch = Switch("DoubleClickCopy", true);
pub const SIMPLE_TOOLBAR: Switch = Switch("SimpleScreenshotToolbar", true);
pub const SHUTTER: Switch = Switch("ShutterSound", true);
pub const CAPTURE_CURSOR: Switch = Switch("CaptureCursor", false);
pub const AUTO_SAVE_COPY: Switch = Switch("AutoSaveOnCopy", false);
pub const KEEP_SERIAL: Switch = Switch("KeepSerialAcrossCaptures", false);
/// Usage collection is opt-in. No CLI log is enumerated while this is false.
pub const USAGE: Switch = Switch("UsageEnabled", false);
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum AfterOcr {
    Show,
    Copy,
    CopyClose,
}

impl AfterOcr {
    pub const ALL: [Self; 3] = [Self::Show, Self::Copy, Self::CopyClose];

    pub fn load() -> Self {
        preferences::get("AfterOcr")
            .and_then(|index| Self::ALL.get(index as usize).copied())
            .unwrap_or(Self::Show)
    }

    pub fn save(self) -> bool {
        preferences::set("AfterOcr", self as u32)
    }
}

pub const PIN_ZOOM_STEPS: [u32; 6] = [5, 10, 15, 20, 25, 50];

pub fn pin_zoom_step() -> u32 {
    preferences::get("PinZoomStep")
        .filter(|v| PIN_ZOOM_STEPS.contains(v))
        .unwrap_or(10)
}

pub fn set_pin_zoom_step(percent: u32) -> bool {
    PIN_ZOOM_STEPS.contains(&percent) && preferences::set("PinZoomStep", percent)
}

// Machine-local accessibility override. Kept out of the portable backup schema.
pub const REDUCE_MOTION: Switch = Switch("ReduceMotion", false);
pub const COMPACT: Switch = Switch("Compact", false);

pub fn set_language(language: platform_win::locale::Language) -> bool {
    use platform_win::locale;
    if !preferences::set(locale::KEY, language as u32) {
        return false;
    }
    locale::reload();
    locale::current() == language
}

pub fn enabled(key: Switch) -> bool {
    preferences::get(key.0).map_or(key.1, |value| value != 0)
}
// An explicit choice (including an imported zero) always wins. Only plain
// screen captures adopt the new default. Never rewrite a profile on upgrade.
pub(crate) fn simple_toolbar(capture: bool) -> bool {
    enabled(Switch(SIMPLE_TOOLBAR.0, capture && SIMPLE_TOOLBAR.1))
}
pub fn set(key: Switch, value: bool) -> bool {
    preferences::set(key.0, u32::from(value))
}

pub use platform_win::appearance::Appearance;

pub fn set_theme(theme: u32) -> bool {
    theme <= 2 && preferences::set("Theme", theme)
}
pub fn set_accent(rgb: u32) -> bool {
    rgb <= 0xffffff && preferences::set("MainColor", rgb)
}
pub fn set_radius(radius: u32) -> bool {
    radius <= 20 && preferences::set("BorderRadius", radius)
}

const STARTUP: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: *const u16 = w!("Highlighter Native");
fn startup_command() -> Option<Vec<u16>> {
    let host = std::env::current_exe()
        .ok()?
        .with_file_name("highlighter-host.exe");
    let line: Vec<u16> = std::iter::once(34)
        .chain(host.as_os_str().encode_wide())
        .chain("\" --start-to-tray".encode_utf16())
        .chain([0])
        .collect();
    (line.len() <= 260).then_some(line)
}

#[test]
fn startup_opens_the_native_tray_without_display_flags() {
    let exe = std::env::current_exe().unwrap();
    let mut command = std::ffi::OsString::from("\"");
    command.push(exe.with_file_name("highlighter-host.exe"));
    command.push("\" --start-to-tray");
    let expected: Vec<_> = command.encode_wide().chain([0]).collect();
    assert_eq!(
        startup_command(),
        (expected.len() <= 260).then_some(expected)
    );
}

pub fn auto_start() -> bool {
    let Some(command) = startup_command() else {
        return false;
    };
    let mut data = [0u16; 260];
    let mut n = size_of_val(&data) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            STARTUP,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut n,
        ) == ERROR_SUCCESS
            && n as usize == command.len() * 2
            && data[..command.len()] == command[..]
    }
}
pub fn set_auto_start(on: bool) -> bool {
    let Some(command) = startup_command() else {
        return false;
    };
    let mut key = null_mut();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            STARTUP,
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            null_mut(),
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let result = if on {
            RegSetValueExW(
                key,
                VALUE,
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, VALUE)
        };
        RegCloseKey(key);
        result == ERROR_SUCCESS || (!on && result == ERROR_FILE_NOT_FOUND)
    }
}
pub fn data_root() -> io::Result<PathBuf> {
    if let Some(path) = data::custom_root()? {
        return Ok(path);
    }
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?);
    if !root.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(root.join("Highlighter-Native"))
}

fn ensure_directory(root: &Path) -> io::Result<()> {
    if let Err(e) = fs::create_dir(root)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub fn open_root() -> Result<(), &'static str> {
    let root = data_root().map_err(|_| "无法确定软件数据目录")?;
    ensure_directory(&root).map_err(|_| "无法访问软件数据目录")?;
    open_directory(&root)
}

fn open_directory(root: &Path) -> Result<(), &'static str> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let dir: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let opened = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            dir.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (opened as isize > 32)
        .then_some(())
        .ok_or("无法打开文件夹")
}

// Only lifecycle events, never window titles, paths or user content.
pub(crate) fn log(event: &'static str) {
    if !enabled(LOG) {
        return;
    }
    let Ok(root) = data_root() else { return };
    if ensure_directory(&root).is_err() {
        return;
    }
    let path = root.join("run.log");
    if let Ok(mut file) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        && let Ok(meta) = file.metadata()
        && meta.is_file()
        && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    {
        use std::io::{Seek, SeekFrom};
        if meta.len() >= 256 * 1024 && file.set_len(0).is_err() {
            return;
        }
        if file.seek(SeekFrom::End(0)).is_err() {
            return;
        }
        let mut t = SYSTEMTIME::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        }
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {} {event}",
            t.wYear,
            t.wMonth,
            t.wDay,
            t.wHour,
            t.wMinute,
            t.wSecond,
            env!("CARGO_PKG_VERSION")
        );
    }
}

pub fn pick_accent(owner: HWND, old: u32) -> Option<u32> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let flip = |rgb: u32| (rgb & 0xff00) | ((rgb & 255) << 16) | (rgb >> 16);
    let mut swatches = [0u32; 16];
    let mut picker = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as _,
        hwndOwner: owner,
        rgbResult: flip(old),
        lpCustColors: swatches.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    (unsafe { ChooseColorW(&mut picker) } != 0).then(|| flip(picker.rgbResult))
}
