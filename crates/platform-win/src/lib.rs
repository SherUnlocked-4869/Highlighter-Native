#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
compile_error!("Highlighter Native requires Windows 11 x64");

pub mod appearance;
pub mod battery;
mod clipboard;
pub mod corners;
pub mod draft;
pub mod layered;
pub mod locale;
mod memory_bitmap;
pub mod paste;
pub mod selection;
pub mod session;
pub mod toolbar_text;
mod transitions;
pub use clipboard::{ClipboardPolicy, clipboard_unchanged};
pub use memory_bitmap::MemoryBitmap;
pub use transitions::Opening;

use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Registry::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub const HOST: *const u16 = w!("Highlighter.Native.StageA.Host");
pub const PREFERENCES: *const u16 = w!("Software\\Highlighter-Native\\Preferences");
pub const PROBE: u32 = WM_APP + 12;
pub const REOPEN: u32 = WM_APP + 13;
pub const UI_PID: u32 = WM_APP + 14;
pub const LAYOUT_HOST: *const u16 = w!("Highlighter.Native.StageA.Layout");
pub const TEST_HOST: *const u16 = w!("Highlighter.Native.StageA.Bench");

pub fn initialize() -> Result<(), &'static str> {
    let mut build = [0u16; 32];
    let mut bytes = std::mem::size_of_val(&build) as u32;
    unsafe {
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            null_mut(),
            build.as_mut_ptr().cast(),
            &mut bytes,
        ) != 0
            || String::from_utf16_lossy(&build)
                .trim_matches('\0')
                .parse::<u32>()
                .unwrap_or_default()
                < 22000
        {
            return Err("Windows 11 x64 required");
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    locale::reload();
    Ok(())
}

pub fn secondary() -> Option<RECT> {
    unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetMonitorInfoW(m, &mut info) != 0 && info.dwFlags & MONITORINFOF_PRIMARY == 0 {
                *(data as *mut Option<RECT>) = Some(info.rcMonitor);
                return 0;
            }
        }
        1
    }
    let mut result = None;
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(visit),
            (&mut result as *mut Option<RECT>) as isize,
        );
    }
    result
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// Only address the benchmark instance owned by this launch.
pub fn probe(pid: u32, close: bool) -> Option<usize> {
    unsafe {
        let mut hwnd = null_mut();
        let mut actual = 0;
        loop {
            hwnd = FindWindowExW(null_mut(), hwnd, TEST_HOST, null_mut());
            if hwnd.is_null() {
                return None;
            }
            if GetWindowThreadProcessId(hwnd, &mut actual) != 0 && actual == pid {
                break;
            }
        }
        let mut reply = 0;
        let msg = if close { WM_CLOSE } else { PROBE };
        (SendMessageTimeoutW(
            hwnd,
            msg,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            500,
            &mut reply,
        ) != 0)
            .then_some(reply)
    }
}
