//! Pin the originating native control at hotkey dispatch. Handles and revision
//! numbers are only metadata, never a request for a control's value or text.
use windows_sys::Win32::{
    System::DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber},
    UI::WindowsAndMessaging::*,
};

// Lifecycle hints only. Neither message can authorize a selection or a copy.
pub const TOOLBAR_READY: u32 = WM_APP + 46;
pub const DISMISS_TOOLBAR: u32 = WM_APP + 47;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub window: usize,
    pub pid: u32,
    pub thread: u32,
    pub focus: usize,
    pub sequence: u32,
    pub owner: usize,
}

impl Target {
    pub fn external(self, host: u32) -> bool {
        self.window != 0
            && self.pid != 0
            && self.pid != host
            && self.thread != 0
            && self.focus != 0
            && self.sequence != 0
    }

    pub fn accepts(self, current: Option<Self>) -> bool {
        self.sequence != 0 && current == Some(self)
    }

    // EmptyClipboard has transferred ownership and may have synchronously
    // notified the former owner. Require the same foreground control again,
    // but the new revision belongs to our publishing window.
    pub fn accepts_after_clear(self, current: Option<Self>, publisher: usize) -> bool {
        current.is_some_and(|now| {
            publisher != 0
                && now.owner == publisher
                && now.sequence != 0
                && self.sequence != 0
                && now.window == self.window
                && now.pid == self.pid
                && now.thread == self.thread
                && now.focus == self.focus
        })
    }

    pub fn current() -> Option<Self> {
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(window, &mut pid);
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as _,
                ..Default::default()
            };
            let mut focus_pid = 0;
            if window.is_null()
                || thread == 0
                || pid == 0
                || pid == std::process::id()
                || IsWindowVisible(window) == 0
                || IsIconic(window) != 0
                || GetGUIThreadInfo(thread, &mut info) == 0
                || info.hwndActive != window
                || info.flags & (GUI_INMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE) != 0
                || info.hwndFocus.is_null()
                || GetAncestor(info.hwndFocus, GA_ROOT) != window
                || GetWindowThreadProcessId(info.hwndFocus, &mut focus_pid) == 0
                || focus_pid != pid
            {
                return None;
            }
            let sequence = GetClipboardSequenceNumber();
            let owner = GetClipboardOwner() as usize;
            let snapshot = Self {
                window: window as usize,
                pid,
                thread,
                focus: info.hwndFocus as usize,
                sequence,
                owner,
            };
            (snapshot.external(std::process::id())
                && GetClipboardSequenceNumber() == sequence
                && GetForegroundWindow() == window)
                .then_some(snapshot)
        }
    }

    // The child compares the entire canonical argument vector against its own
    // observation. A partially updated pair of executables cannot opt in.
    pub fn session_args(self) -> [String; 14] {
        [
            "--selection-display".into(),
            "--target-hwnd".into(),
            self.window.to_string(),
            "--target-pid".into(),
            self.pid.to_string(),
            "--target-thread".into(),
            self.thread.to_string(),
            "--target-focus".into(),
            self.focus.to_string(),
            "--target-sequence".into(),
            self.sequence.to_string(),
            "--target-owner".into(),
            self.owner.to_string(),
            "--session-pipe".into(),
        ]
    }
}

#[test]
fn intent_guard_after_clear_keeps_control_and_requires_publisher() {
    let old = Target {
        window: 3,
        pid: 10,
        thread: 2,
        focus: 4,
        sequence: 21,
        owner: 9,
    };
    let active = Target {
        sequence: 22,
        owner: 11,
        ..old
    };
    assert!(!old.accepts(Some(active)));
    assert!(old.accepts_after_clear(Some(active), 11));
    assert!(!old.accepts_after_clear(Some(old), 11));
    assert!(!old.accepts_after_clear(Some(Target { focus: 7, ..active }), 11));
    assert!(!old.accepts_after_clear(None, 11));
}
