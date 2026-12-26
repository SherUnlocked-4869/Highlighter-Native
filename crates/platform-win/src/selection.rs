//! Pin the originating native control at hotkey dispatch. Handles and revision
//! numbers are only metadata, never a request for a control's value or text.
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, GetLastError, SetLastError},
    System::DataExchange::{CountClipboardFormats, GetClipboardOwner, GetClipboardSequenceNumber},
    UI::WindowsAndMessaging::*,
};

#[cfg(feature = "selection-timing")]
pub mod latency;

// Lifecycle hints only. Neither message can authorize a selection or a copy.
pub const TOOLBAR_READY: u32 = WM_APP + 46;
pub const DISMISS_TOOLBAR: u32 = WM_APP + 47;
// A slow reader may not have created an HWND to dismiss yet.
pub const TOOLBAR_PENDING: u32 = WM_APP + 143;
pub const WINC_READ: isize = 1;
pub const AUTO_READ: isize = 2;

// A hint for gesture timing and initial web focus discovery only. The
// foreground, process, control, selection and gesture still need validation.
pub fn chromium_renderer(window: usize) -> bool {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(window as _, name.as_mut_ptr(), name.len() as i32) };
    n > 0
        && name[..n as usize]
            .iter()
            .copied()
            .eq("Chrome_RenderWidgetHostHWND".encode_utf16())
}

// Bound waits on the UI thread while a reader or an OCR worker is starting.
// This query can only veto a gesture already authorized over the host pipe.
pub fn toolbar_pending(host: usize, pid: u32, mode: isize) -> bool {
    let mut pending = 0;
    unsafe {
        SendMessageTimeoutW(
            host as _,
            TOOLBAR_PENDING,
            pid as usize,
            mode,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            60,
            &mut pending,
        ) != 0
            && pending == 1
    }
}

pub const COPY_IN_PROGRESS: *const u16 = windows_sys::core::w!("Highlighter.Native.Selection.Copy");
pub const RESTORED_SEQUENCE: *const u16 =
    windows_sys::core::w!("Highlighter.Native.Selection.Restored");

fn clipboard_format_count() -> Option<i32> {
    unsafe {
        // CountClipboardFormats returns zero for both failure and an empty clipboard.
        SetLastError(ERROR_SUCCESS);
        let count = CountClipboardFormats();
        (GetLastError() == ERROR_SUCCESS).then_some(count)
    }
}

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
    // The self-drawn editor has no native child. Both hosts verify this
    // independently before exchanging a Winc selection mask.
    pub fn is_winc_editor(self) -> bool {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, HWND},
            System::Threading::*,
        };
        if self.window != self.focus {
            return false;
        }
        unsafe {
            let mut name = [0u16; 64];
            let n = GetClassNameW(self.window as HWND, name.as_mut_ptr(), name.len() as i32);
            if n <= 0
                || !name[..n as usize]
                    .iter()
                    .copied()
                    .eq("Window Class".encode_utf16())
            {
                return false;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.pid);
            if process.is_null() {
                return false;
            }
            let mut path = [0u16; 1024];
            let mut n = path.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n);
            CloseHandle(process);
            ok != 0
                && path[..n as usize]
                    .rsplit(|&ch| ch == b'\\' as u16)
                    .next()
                    .is_some_and(|file| {
                        String::from_utf16_lossy(file).eq_ignore_ascii_case("winc.exe")
                    })
        }
    }

    fn well_formed(self) -> bool {
        self.window != 0
            && self.pid != 0
            && self.thread != 0
            && self.focus != 0
            && (self.sequence != 0 || self.owner == 0)
    }

    pub fn external(self, host: u32) -> bool {
        self.well_formed() && self.pid != host
    }

    // A fresh sign-in can have revision zero until the first copy. Zero
    // can also mean access denied. Only accept an ownerless, verifiably
    // empty clipboard. Never open it here (publish may already hold it).
    fn verified(self, host: u32, formats: impl FnOnce() -> Option<i32>) -> bool {
        self.external(host) && (self.sequence != 0 || formats() == Some(0))
    }

    pub fn accepts(self, current: Option<Self>) -> bool {
        self.well_formed() && current == Some(self)
    }

    // EmptyClipboard has transferred ownership and may have synchronously
    // notified the former owner. Require the same foreground control again,
    // but the new revision belongs to our publishing window.
    pub fn accepts_after_clear(self, current: Option<Self>, publisher: usize) -> bool {
        current.is_some_and(|now| {
            publisher != 0
                && now.owner == publisher
                && now.sequence != 0
                && self.well_formed()
                && now.window == self.window
                && now.pid == self.pid
                && now.thread == self.thread
                && now.focus == self.focus
        })
    }

    /// The opt-in clipboard path targets only standard, non-password edit
    /// controls with a bounded, nonempty selection. Never request a document.
    pub fn edit_range(self) -> Option<[u32; 2]> {
        use windows_sys::Win32::UI::{
            Controls::{EM_GETPASSWORDCHAR, EM_GETSEL},
            Input::KeyboardAndMouse::IsWindowEnabled,
        };
        if !self.accepts(Self::current()) {
            return None;
        }
        unsafe {
            let hwnd = self.focus as windows_sys::Win32::Foundation::HWND;
            let mut name = [0u16; 64];
            let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
            if n <= 0 || IsWindowVisible(hwnd) == 0 || IsWindowEnabled(hwnd) == 0 {
                return None;
            }
            let class = String::from_utf16(&name[..n as usize])
                .ok()?
                .to_ascii_lowercase();
            if !matches!(
                class.as_str(),
                "edit"
                    | "richedit"
                    | "richedit20w"
                    | "richedit20a"
                    | "richedit50w"
                    | "richeditd2d"
                    | "richeditd2dpt"
            ) || GetWindowLongW(hwnd, GWL_STYLE) & ES_PASSWORD != 0
            {
                return None;
            }
            let mut result = 0;
            let flags = SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT;
            let (mut start, mut end) = (u32::MAX, u32::MAX);
            if SendMessageTimeoutW(hwnd, EM_GETPASSWORDCHAR, 0, 0, flags, 120, &mut result) == 0
                || result != 0
                || SendMessageTimeoutW(
                    hwnd,
                    EM_GETSEL,
                    (&mut start as *mut u32) as usize,
                    (&mut end as *mut u32) as isize,
                    flags,
                    120,
                    &mut result,
                ) == 0
                || !(1..=4096).contains(&end.checked_sub(start)?)
                || !self.accepts(Self::current())
            {
                return None;
            }
            Some([start, end])
        }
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
            (snapshot.verified(std::process::id(), clipboard_format_count)
                && (sequence != 0 || GetClipboardOwner().is_null())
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
fn first_selection_requires_verified_empty_clipboard_and_stable_focus() {
    let first = Target {
        window: 3,
        pid: 10,
        thread: 2,
        focus: 4,
        sequence: 0,
        owner: 0,
    };
    assert!(first.verified(12, || Some(0)));
    assert!(!first.verified(12, || None));
    assert!(!first.verified(12, || Some(1)));
    assert!(!first.verified(10, || Some(0)));
    let owned = Target { owner: 11, ..first };
    assert!(!owned.verified(12, || Some(0)));
    assert!(!owned.accepts(Some(owned)));
    assert!(first.accepts(Some(first)));
    assert!(!first.accepts(Some(Target { focus: 7, ..first })));
    assert!(!first.accepts(Some(owned)));
    assert!(!first.accepts(None));
    let copied = Target {
        sequence: 9,
        ..first
    };
    assert!(copied.verified(12, || panic!("no format probe after the first copy")));
    assert!(!first.accepts(Some(copied)));
    assert!(!copied.accepts(Some(first)));
    assert!(!first.accepts_after_clear(Some(owned), 11));
    let published = Target {
        owner: 11,
        ..copied
    };
    assert!(first.accepts_after_clear(Some(published), 11));
    assert!(!first.accepts_after_clear(Some(published), 12));
    assert!(!first.accepts_after_clear(
        Some(Target {
            focus: 7,
            ..published
        }),
        11
    ));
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
    Translate,
    Explain,
    Custom0,
    Custom1,
    Custom2,
    Custom3,
    Custom4,
    Custom5,
    Custom6,
    Custom7,
    Custom8,
    Custom9,
    Custom10,
    Custom11,
    // Keep the original eight DWORD IDs and all twelve custom slots stable.
    ImageTranslate,
    Todo,
}
impl Tool {
    pub fn custom(slot: u8) -> Option<Self> {
        [
            Self::Custom0,
            Self::Custom1,
            Self::Custom2,
            Self::Custom3,
            Self::Custom4,
            Self::Custom5,
            Self::Custom6,
            Self::Custom7,
            Self::Custom8,
            Self::Custom9,
            Self::Custom10,
            Self::Custom11,
        ]
        .get(slot as usize)
        .copied()
    }
    pub fn slot(self) -> Option<u8> {
        (self as u8)
            .checked_sub(Self::Custom0 as u8)
            .filter(|_| (self as u8) <= Self::Custom11 as u8)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "复制",
            Self::Search => "搜索",
            Self::Open => "跳转",
            Self::SingleLine => "单行复制",
            Self::Lookup => "查历史",
            Self::Collect => "收录",
            Self::Translate => "翻译",
            Self::ImageTranslate => "图片翻译",
            Self::Todo => "待办",
            Self::Explain => "解释",
            _ => "自定义功能",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarSettings {
    pub order: [Tool; 8],
    visible: u8,
    pub engine: u8,
}

impl Default for ToolbarSettings {
    fn default() -> Self {
        Self::from_legacy(false, false, 0)
    }
}

impl ToolbarSettings {
    const VERSION: u32 = 1 << 31;
    const ANSWERS: u8 = (1 << Tool::Translate as u8) | (1 << Tool::Explain as u8);
    // Persisted IDs. Existing actions keep their original numbers.
    const TOOLS: [Tool; 8] = [
        Tool::Copy,
        Tool::Search,
        Tool::Open,
        Tool::SingleLine,
        Tool::Lookup,
        Tool::Collect,
        Tool::Translate,
        Tool::Explain,
    ];
    pub fn from_legacy(open: bool, extras: bool, engine: u8) -> Self {
        let mut result = Self {
            order: Self::TOOLS,
            visible: 3 | Self::ANSWERS | ((open as u8) << 2) | if extras { 56 } else { 0 },
            engine: engine.min(2),
        };
        result.order[2..].rotate_right(2);
        if !open {
            result.order[4..].rotate_left(1);
        }
        result
    }
    pub fn enabled(self, action: Tool) -> bool {
        (action as usize) < self.order.len() && self.visible & (1 << action as u8) != 0
    }
    pub fn empty(self) -> bool {
        self.visible == 0
    }
    pub fn toggle(&mut self, action: Tool) {
        if action as usize >= self.order.len() {
            return;
        }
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
        // Seven 3-bit IDs determine the eighth, leaving room for all eight
        // visibility bits and the engine in the existing DWORD.
        let mut bits = Self::VERSION | self.visible as u32 | ((self.engine as u32) << 29);
        for (i, action) in self.order.into_iter().take(7).enumerate() {
            bits |= (action as u32) << (8 + 3 * i);
        }
        bits
    }
    pub fn decode(bits: u32) -> Option<Self> {
        let legacy = bits & Self::VERSION == 0;
        let (count, shift, engine, mut visible) = if legacy {
            if bits & 0xfc00_0000 != 1 << 28 {
                return None;
            }
            (6, 6, (bits >> 24) & 3, bits as u8 & 63)
        } else {
            (7, 8, (bits >> 29) & 3, bits as u8)
        };
        if engine > 2 {
            return None;
        }
        let mut order = Self::TOOLS;
        let mut seen = 0u8;
        for (i, slot) in order.iter_mut().take(count).enumerate() {
            let id = ((bits >> (shift + 3 * i)) & 7) as usize;
            if (legacy && id >= 6) || seen & (1 << id) != 0 {
                return None;
            }
            *slot = Self::TOOLS[id];
            seen |= 1 << id;
        }
        if legacy {
            // Preserve the relative order of all six original buttons and
            // an explicitly disabled toolbar.
            let search = order.iter().position(|tool| *tool == Tool::Search)?;
            order[search + 1..].rotate_right(2);
            if visible != 0 {
                visible |= Self::ANSWERS;
            }
        } else {
            order[7] = Self::TOOLS[(!seen).trailing_zeros() as usize];
        }
        let result = Self {
            order,
            visible,
            engine: engine as u8,
        };
        (result.enabled(Tool::Open) || result.order.last() == Some(&Tool::Open)).then_some(result)
    }
}
