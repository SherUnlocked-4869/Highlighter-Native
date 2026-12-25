//! Dirty flags between the owner and its own UI children. No text or file
//! names travel through window messages. Hidden windows are included.
use windows_sys::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::w,
};

const KEY: *const u16 = w!("Highlighter.Native.EditorState.v1");
const CLEAN: usize = 1;
const DIRTY: usize = 2;
const SAVING: usize = 3;

pub fn mark(window: Option<HWND>, changed: bool, saving: bool) {
    if let Some(hwnd) = window {
        let flag = if saving {
            SAVING
        } else if changed {
            DIRTY
        } else {
            CLEAN
        };
        unsafe {
            if SetPropW(hwnd, KEY, flag as HANDLE) == 0 {
                // Never keep a stale clean flag if the state cannot be published.
                RemovePropW(hwnd, KEY);
            }
        }
    }
}

struct Query {
    pid: u32,
    state: usize,
}

unsafe extern "system" fn find(hwnd: HWND, param: LPARAM) -> i32 {
    let query = unsafe { &mut *(param as *mut Query) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == query.pid {
        let flag = unsafe { GetPropW(hwnd, KEY) } as usize;
        if flag != 0 {
            query.state = flag;
            return 0;
        }
    }
    1
}

/// Check only live, owned single-editor processes. Missing state during
/// startup, shutdown or a failed query must never authorize an update.
pub fn pending(pid: u32) -> (bool, bool) {
    marked(pid).unwrap_or((true, false))
}

/// The home process can be idle or warming without an editor. Only a page
/// which opted in to protecting its transient work needs to be counted.
pub fn marked(pid: u32) -> Option<(bool, bool)> {
    let mut query = Query { pid, state: 0 };
    unsafe { EnumWindows(Some(find), (&mut query as *mut Query) as LPARAM) };
    (query.state != 0).then_some((query.state != CLEAN, query.state == SAVING))
}
