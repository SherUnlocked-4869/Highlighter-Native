//! Only the tray host sees the control that preceded the panel. Associate
//! that identity with this opening, without retaining any clipboard content.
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
        unsafe {
            RemovePropW(panel, OWNER);
            RemovePropW(panel, WINDOW);
            RemovePropW(panel, CONTROL);
        }
    }
    pub fn set(self, panel: HWND) {
        Self::clear(panel);
        let pair = ((self.pid as usize) << 32) | self.thread as usize;
        unsafe {
            if !self.valid()
                || SetPropW(panel, WINDOW, self.window as _) == 0
                || SetPropW(panel, CONTROL, self.focus as _) == 0
                || SetPropW(panel, OWNER, pair as _) == 0
            {
                Self::clear(panel);
            }
        }
    }
    pub fn get(panel: HWND) -> Option<Self> {
        unsafe {
            let pair = GetPropW(panel, OWNER) as usize;
            let target = Self {
                window: GetPropW(panel, WINDOW) as usize,
                focus: GetPropW(panel, CONTROL) as usize,
                pid: (pair >> 32) as u32,
                thread: pair as u32,
            };
            target.valid().then_some(target)
        }
    }
}
