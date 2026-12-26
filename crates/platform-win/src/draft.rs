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
    window: HWND,
    state: usize,
}

unsafe extern "system" fn find(hwnd: HWND, param: LPARAM) -> i32 {
    let query = unsafe { &mut *(param as *mut Query) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == query.pid {
        let flag = unsafe { GetPropW(hwnd, KEY) } as usize;
        if flag != 0 {
            query.window = hwnd;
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
    let state = query(pid)?.state;
    Some((state != CLEAN, state == SAVING))
}

/// Locate the transient editor by its owner-supplied PID and state property,
/// including minimized editors. The caller must still own the child process.
pub fn editor_window(pid: u32) -> Option<HWND> {
    Some(query(pid)?.window)
}

fn query(pid: u32) -> Option<Query> {
    let mut query = Query {
        pid,
        window: std::ptr::null_mut(),
        state: 0,
    };
    unsafe { EnumWindows(Some(find), (&mut query as *mut Query) as LPARAM) };
    (query.state != 0).then_some(query)
}

#[test]
fn only_this_process_marked_editor_is_returned_even_when_hidden() {
    use std::ptr::null_mut;
    let pid = std::process::id();
    let window = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    assert!(!window.is_null());
    assert_eq!(unsafe { IsWindowVisible(window) }, 0);
    let before = editor_window(pid);
    mark(Some(window), false, false);
    let clean = (editor_window(pid), pending(pid));
    mark(Some(window), true, false);
    let dirty = (editor_window(pid), pending(pid));
    mark(Some(window), true, true);
    let busy = (editor_window(pid), pending(pid));
    unsafe { DestroyWindow(window) };
    assert_eq!(before, None);
    assert_eq!(clean, (Some(window), (false, false)));
    assert_eq!(dirty, (Some(window), (true, false)));
    assert_eq!(busy, (Some(window), (true, true)));
    assert_eq!(editor_window(pid), None);
    assert_eq!(pending(pid), (true, false));
}
