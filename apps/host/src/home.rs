//! The home window and tray share the host's session and shortcut registrations.
use super::*;

pub const COMMAND: u32 = WM_APP + 28;
pub const STATUS: usize = 0;
pub const CAPTURE: usize = 4;
pub const CLIPBOARD: usize = 5;
pub const SCREENSHOT_KEY: usize = 6;
pub const SELECTION_KEY: usize = 7;
pub const CLIPBOARD_KEY: usize = 8;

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
        CAPTURE => surface::open(host, false),
        CLIPBOARD | SCREENSHOT_KEY | SELECTION_KEY | CLIPBOARD_KEY => {
            tools::action(host, command, None)
        }
        _ => return 0,
    }
    STATE.with_borrow(|s| s.tools.as_ref().map_or(0, |t| t.bindings(s.hotkey)))
}
