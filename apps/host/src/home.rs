//! The home window and tray share the host's session and shortcut registrations.
use super::*;

pub const COMMAND: u32 = WM_APP + 28;
pub const STATUS: usize = 0;
pub const CAPTURE: usize = 4;
pub const CLIPBOARD: usize = 5;
pub const SCREENSHOT_KEY: usize = 6;
pub const SELECTION_KEY: usize = 7;
pub const CLIPBOARD_KEY: usize = 8;
pub const REGION_PIN: usize = 9;
pub const REGION_OCR: usize = 10;
pub const REGION_COPY: usize = 11;
pub const REGION_FAST: usize = 12;
pub const REGION_SAVE_AS: usize = 13;
pub const AUTO_SELECTION: usize = 14;
pub const SEARCH_ENGINE: usize = 15;
pub const OPEN_LINK: usize = 16;
pub const SELECTION_EXTRAS: usize = 17;
pub const REGION_ACTIONS: [(usize, &str); 5] = [
    (REGION_PIN, "截图贴图"),
    (REGION_OCR, "截图识字"),
    (REGION_COPY, "截图复制"),
    (REGION_FAST, "快速保存"),
    (REGION_SAVE_AS, "另存为"),
];

pub(super) fn dispatch(host: HWND, command: usize, window: HWND) -> isize {
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0
        || !STATE.with_borrow(|s| {
            s.tools.is_some()
                && s.child
                    .as_ref()
                    .is_some_and(|c| c.id() == pid && !c.exited())
        })
    {
        return 0;
    }
    match command {
        STATUS => {}
        CAPTURE | REGION_PIN..=REGION_SAVE_AS if !STATE.with_borrow(|s| s.game_mode) => {
            surface::region(host, command);
        }
        CLIPBOARD
        | SCREENSHOT_KEY
        | SELECTION_KEY
        | CLIPBOARD_KEY
        | AUTO_SELECTION..=SELECTION_EXTRAS => tools::action(host, command, None),
        _ => return 0,
    }
    STATE.with_borrow(|s| {
        s.tools.as_ref().map_or(0, |t| {
            t.bindings(s.hotkey) | if s.game_mode { 128 } else { 0 }
        })
    })
}

// Match the original default without ever hiding another application's window.
fn owns(window: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    STATE.with_borrow(|s| {
        s.child
            .as_ref()
            .is_some_and(|child| child.id() == pid && !child.exited())
    })
}

pub(super) fn hide_for_capture() -> Option<HWND> {
    if STATE.with_borrow(|s| s.include_home || s.child.is_none()) {
        return None;
    }
    unsafe {
        let mut window = null_mut();
        loop {
            window = FindWindowExW(null_mut(), window, null_mut(), w!("Highlighter"));
            if window.is_null() {
                return None;
            }
            if owns(window) && IsWindowVisible(window) != 0 && IsIconic(window) == 0 {
                if ShowWindow(window, SW_HIDE) == 0 {
                    return None;
                }
                windows_sys::Win32::Graphics::Dwm::DwmFlush();
                return Some(window);
            }
        }
    }
}

pub(super) fn show_after_capture(window: HWND) {
    if owns(window) {
        unsafe {
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
    }
}
