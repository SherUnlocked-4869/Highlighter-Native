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

/// The launcher, preferences window and toolbar share one compact snapshot.
/// Only button identities and settings cross the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tool {
    Copy,
    Search,
    Open,
    SingleLine,
    Lookup,
    Collect,
}
impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "复制",
            Self::Search => "搜索",
            Self::Open => "跳转",
            Self::SingleLine => "单行复制",
            Self::Lookup => "查历史",
            Self::Collect => "收录",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarSettings {
    pub order: [Tool; 6],
    visible: u8,
    pub engine: u8,
}

impl Default for ToolbarSettings {
    fn default() -> Self {
        Self::from_legacy(false, false, 0)
    }
}

impl ToolbarSettings {
    const VERSION: u32 = 1 << 28;
    const TOOLS: [Tool; 6] = [
        Tool::Copy,
        Tool::Search,
        Tool::Open,
        Tool::SingleLine,
        Tool::Lookup,
        Tool::Collect,
    ];
    pub fn from_legacy(open: bool, extras: bool, engine: u8) -> Self {
        let mut result = Self {
            order: Self::TOOLS,
            visible: 3 | ((open as u8) << 2) | if extras { 56 } else { 0 },
            engine: engine.min(2),
        };
        if !open {
            result.order[2..].rotate_left(1);
        }
        result
    }
    pub fn enabled(self, action: Tool) -> bool {
        self.visible & (1 << action as u8) != 0
    }
    pub fn empty(self) -> bool {
        self.visible == 0
    }
    pub fn toggle(&mut self, action: Tool) {
        self.visible ^= 1 << action as u8;
        // The optional URL action leaves the order when disabled and rejoins at the end.
        if action == Tool::Open {
            self.move_to(action, self.order.len() - 1);
        }
    }
    pub fn move_to(&mut self, action: Tool, target: usize) {
        let Some(index) = self.order.iter().position(|a| *a == action) else {
            return;
        };
        let last =
            self.order.len() - 1 - usize::from(action != Tool::Open && !self.enabled(Tool::Open));
        let target = target.min(last);
        if index < target {
            self.order[index..=target].rotate_left(1)
        } else {
            self.order[target..=index].rotate_right(1)
        }
    }
    pub fn encode(self) -> u32 {
        let mut bits = Self::VERSION | self.visible as u32 | ((self.engine as u32) << 24);
        for (i, action) in self.order.into_iter().enumerate() {
            bits |= (action as u32) << (6 + 3 * i);
        }
        bits
    }
    pub fn decode(bits: u32) -> Option<Self> {
        if bits & 0xfc00_0000 != Self::VERSION || (bits >> 24) & 3 > 2 {
            return None;
        }
        let mut order = Self::TOOLS;
        let mut seen = 0u8;
        for (i, slot) in order.iter_mut().enumerate() {
            let id = ((bits >> (6 + 3 * i)) & 7) as usize;
            *slot = *Self::TOOLS.get(id)?;
            if seen & (1 << id) != 0 {
                return None;
            }
            seen |= 1 << id;
        }
        let result = Self {
            order,
            visible: bits as u8 & 63,
            engine: ((bits >> 24) & 3) as u8,
        };
        (result.enabled(Tool::Open) || result.order.last() == Some(&Tool::Open)).then_some(result)
    }
}
