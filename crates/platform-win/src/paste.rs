//! Only the tray host sees the control that preceded the panel. Associate
//! that identity with this opening, without retaining any clipboard content.
use std::{ffi::c_void, ptr::NonNull};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::{
    Win32::{Foundation::HWND, UI::WindowsAndMessaging::*},
    core::w,
};
const WINDOW: *const u16 = w!("Highlighter.Paste.Window");
const CONTROL: *const u16 = w!("Highlighter.Paste.Control");
const OWNER: *const u16 = w!("Highlighter.Paste.Owner");

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Destination {
    pub window: usize,
    pub focus: usize,
    pub pid: u32,
    pub thread: u32,
}

impl Destination {
    pub fn valid(self) -> bool {
        let window = self.window as HWND;
        let control = self.focus as HWND;
        let mut pid = 0;
        let mut child = 0;
        unsafe {
            self.thread != 0
                && self.pid != 0
                && self.pid != std::process::id()
                && GetWindowThreadProcessId(window, &mut pid) == self.thread
                && pid == self.pid
                && GetWindowThreadProcessId(control, &mut child) != 0
                && child == pid
                && GetAncestor(control, GA_ROOT) == window
                && IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && IsWindowEnabled(window) != 0
                && IsWindowEnabled(control) != 0
        }
    }
    pub fn clear(panel: HWND) {
        if let Some(panel) = NonNull::new(panel) {
            Properties(panel).clear();
        }
    }
    pub fn set(self, panel: HWND) {
        if let Some(panel) = NonNull::new(panel) {
            Properties(panel).set(self);
        }
    }
    pub fn get(panel: HWND) -> Option<Self> {
        let target = Properties(NonNull::new(panel)?).get()?;
        target.valid().then_some(target)
    }
}

// HWND is an opaque, borrowed window identifier. Never dereference it or free
// the values of these properties. Only publish OWNER after both handles.
#[derive(Clone, Copy)]
struct Properties(NonNull<c_void>);
impl Properties {
    fn clear(self) {
        let panel = self.0.as_ptr();
        unsafe {
            RemovePropW(panel, OWNER);
            RemovePropW(panel, WINDOW);
            RemovePropW(panel, CONTROL);
        }
    }
    fn set(self, target: Destination) {
        self.clear();
        if !target.valid() {
            return;
        }
        let panel = self.0.as_ptr();
        let pair = ((target.pid as usize) << 32) | target.thread as usize;
        unsafe {
            if SetPropW(panel, WINDOW, target.window as _) == 0
                || SetPropW(panel, CONTROL, target.focus as _) == 0
                || SetPropW(panel, OWNER, pair as _) == 0
            {
                self.clear();
            }
        }
    }
    fn get(self) -> Option<Destination> {
        let panel = self.0.as_ptr();
        unsafe {
            let pair = NonNull::new(GetPropW(panel, OWNER))?;
            let window = NonNull::new(GetPropW(panel, WINDOW))?;
            let focus = NonNull::new(GetPropW(panel, CONTROL))?;
            if GetPropW(panel, OWNER) != pair.as_ptr() {
                return None;
            }
            let pair = pair.as_ptr() as usize;
            Some(Destination {
                window: window.as_ptr() as usize,
                focus: focus.as_ptr() as usize,
                pid: (pair >> 32) as u32,
                thread: pair as u32,
            })
        }
    }
}

#[test]
fn null_panel_has_no_paste_target() {
    let panel = std::ptr::null_mut();
    Destination::clear(panel);
    Destination {
        window: 0,
        focus: 0,
        pid: 0,
        thread: 0,
    }
    .set(panel);
    assert!(Destination::get(panel).is_none());
}
