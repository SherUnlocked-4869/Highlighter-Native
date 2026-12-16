//! Session-only tray tools. The benchmark and layout instances have no Tools.
use super::*;
use platform_win::selection::Target;
use ui_process::TimedChild;
mod focus;
pub(crate) use focus::owns as owns_clipboard;
mod gesture;
pub(super) use focus::Foreground;
pub(super) use gesture::{EVENT as GESTURE, handle as gesture_event};
mod relay;
pub(super) use relay::{ARRIVAL, RECEIPT, TRANSFER_TIMER, incoming, poll, send_image};
#[cfg(feature = "session-probe")]
pub use relay::{overlap_probe, session_probe};

use crate::home::{
    AUTO_SELECTION, CLIPBOARD, CLIPBOARD_KEY, OPEN_LINK, SCREENSHOT_KEY, SEARCH_ENGINE,
    SELECTION_EXTRAS, SELECTION_KEY,
};
pub(super) const SELECTION_ID: i32 = 2;
pub(super) const CLIPBOARD_ID: i32 = 3;
const MODS: u32 = MOD_CONTROL | MOD_SHIFT;
const TOOLBAR_LIMIT: Duration = Duration::from_secs(20);
const RESELECT_LIMIT: Duration = Duration::from_secs(2);
pub(super) const TOOLBAR_EXITED: u32 = WM_APP + 48;

// One slot, no text. A later invalid hotkey or disabling the binding also
// discards an earlier request that is still waiting for the old process.
#[derive(Default)]
enum NextToolbar {
    #[default]
    Idle,
    Dismiss,
    Replace(Target, Instant),
}

impl NextToolbar {
    fn hotkey(target: Option<Target>, now: Instant) -> Self {
        target.map_or(Self::Dismiss, |t| Self::Replace(t, now + RESELECT_LIMIT))
    }

    fn take_fresh(
        &mut self,
        enabled: bool,
        now: Instant,
        current: impl FnOnce() -> Option<Target>,
    ) -> Option<Target> {
        match std::mem::take(self) {
            Self::Replace(target, until) if enabled && now < until && target.accepts(current()) => {
                Some(target)
            }
            _ => None,
        }
    }
}

struct Toolbar {
    child: TimedChild,
    window: usize,
    next: NextToolbar,
}

impl Toolbar {
    fn owns(&self, window: HWND) -> bool {
        let mut pid = 0;
        let mut class = [0u16; 64];
        unsafe {
            if window.is_null()
                || GetWindowThreadProcessId(window, &mut pid) == 0
                || pid != self.child.pid
            {
                return false;
            }
            let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
            len > 0
                && class[..len as usize]
                    .iter()
                    .copied()
                    .eq("Highlighter.Native.SelectionToolbar".encode_utf16())
                && self.child.running()
        }
    }

    fn dismiss_if_ready(&self) {
        let window = self.window as HWND;
        if !matches!(self.next, NextToolbar::Idle) && self.owns(window) {
            unsafe {
                PostMessageW(window, selection::DISMISS_TOOLBAR, 0, 0);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Tools {
    clipboard: Option<UiChild>,
    focus: Option<focus::Request>,
    clipboard_key: Option<bool>,
    selection: Option<bool>,
    toolbar: Option<Toolbar>,
    relay: relay::Relay,
    notice: Option<&'static str>,
    paused_keys: [bool; 3],
    automatic: Option<gesture::Monitor>,
    resume_automatic: bool,
    engine: u8,
    open_link: bool,
    extras: bool,
}

fn label(name: &str, chord: &str, state: Option<bool>) -> Vec<u16> {
    let status = match state {
        None => "启用",
        Some(true) => "停用",
        Some(false) => "注册失败，重试",
    };
    wide(&format!("{status}{name}\t{chord}"))
}

impl Tools {
    fn selection_enabled(&self) -> bool {
        self.automatic.is_some() || self.selection == Some(true)
    }

    fn dismiss(&mut self, hwnd: HWND) {
        focus::cancel_lookup(self, hwnd);
        if let Some(bar) = &mut self.toolbar {
            bar.next = NextToolbar::Dismiss;
            bar.dismiss_if_ready();
        }
        self.relay.cancel_toolbar();
    }

    pub fn bindings(&self, screenshot: Option<bool>) -> isize {
        let code = |value| -> isize {
            match value {
                None => 0,
                Some(true) => 1,
                Some(false) => 2,
            }
        };
        64 | code(screenshot)
            | (code(self.selection) << 2)
            | (code(self.clipboard_key) << 4)
            | ((self.automatic.is_some() as isize) << 8)
            | ((self.engine as isize) << 9)
            | ((self.open_link as isize) << 11)
            | ((self.extras as isize) << 12)
    }

    pub fn append(&self, menu: HMENU, screenshot: Option<bool>, game: bool) -> bool {
        let binding = if game { MF_GRAYED } else { MF_STRING };
        let f1 = label("截图快捷键", "F1", screenshot);
        let selection = label("划词快捷键", "Ctrl+Shift+F8", self.selection);
        let clipboard = label("剪贴板快捷键", "Ctrl+Shift+F9", self.clipboard_key);
        unsafe {
            AppendMenuW(menu, MF_STRING, CLIPBOARD, w!("剪贴板")) != 0
                && AppendMenuW(menu, MF_SEPARATOR, 0, null_mut()) != 0
                && AppendMenuW(menu, binding, SCREENSHOT_KEY, f1.as_ptr()) != 0
                && AppendMenuW(
                    menu,
                    binding
                        | if self.automatic.is_some() {
                            MF_CHECKED
                        } else {
                            0
                        },
                    AUTO_SELECTION,
                    w!("划词工具栏"),
                ) != 0
                && AppendMenuW(menu, binding, SELECTION_KEY, selection.as_ptr()) != 0
                && AppendMenuW(menu, binding, CLIPBOARD_KEY, clipboard.as_ptr()) != 0
                && self.notice.is_none_or(|message| {
                    AppendMenuW(menu, MF_GRAYED, 0, wide(message).as_ptr()) != 0
                })
                && AppendMenuW(menu, MF_SEPARATOR, 0, null_mut()) != 0
        }
    }

    pub fn stop(&mut self, hwnd: HWND) {
        self.automatic.take();
        focus::stop(self, hwnd);
        for (id, state) in [
            (SELECTION_ID, self.selection),
            (CLIPBOARD_ID, self.clipboard_key),
        ] {
            if state == Some(true) {
                unsafe {
                    UnregisterHotKey(hwnd, id);
                }
            }
        }
        self.toolbar.take();
        self.relay.stop(hwnd);
    }

    pub fn close(self) {
        if let Some(child) = self.clipboard {
            close_child(child);
        }
    }
}

fn next_binding(previous: Option<bool>, success: bool) -> Option<bool> {
    if previous == Some(true) {
        (!success).then_some(true)
    } else {
        Some(success)
    }
}

fn toggle(
    hwnd: HWND,
    key: i32,
    mods: u32,
    vk: u16,
    state: &mut Option<bool>,
) -> Option<&'static str> {
    let disabling = *state == Some(true);
    let success = unsafe {
        if disabling {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(hwnd, key) != 0 || GetLastError() == ERROR_HOTKEY_NOT_REGISTERED
        } else {
            RegisterHotKey(hwnd, key, mods | MOD_NOREPEAT, vk.into()) != 0
        }
    };
    *state = next_binding(*state, success);
    match (disabling, success) {
        (false, false) => Some("快捷键冲突或不可用，未启用"),
        (true, false) => Some("停用失败，快捷键仍保留"),
        _ => None,
    }
}

pub(crate) fn surface_notice(message: &'static str) {
    // A synchronous WM_PAINT may arrive during another host operation.
    // Dropping a secondary status hint is preferable to re-entering STATE.
    let _ = STATE.try_with(|state| {
        if let Ok(mut s) = state.try_borrow_mut()
            && let Some(tools) = s.tools.as_mut()
        {
            tools.notice = Some(message);
        }
    });
}

pub(super) fn game_mode(hwnd: HWND, enabled: bool) {
    let keys = [SCREENSHOT_KEY, SELECTION_KEY, CLIPBOARD_KEY];
    let paused = STATE.with_borrow_mut(|s| {
        let tools = s.tools.as_mut()?;
        if enabled {
            tools.resume_automatic = tools.automatic.take().is_some();
            tools.dismiss(hwnd);
            tools.paused_keys =
                [s.hotkey, tools.selection, tools.clipboard_key].map(|v| v == Some(true));
        } else if std::mem::take(&mut tools.resume_automatic) {
            tools.automatic = gesture::Monitor::start(hwnd);
            if tools.automatic.is_none() {
                tools.notice = Some("自动划词未能恢复");
            }
        }
        s.game_mode = false;
        Some(tools.paused_keys)
    });
    if let Some(paused) = paused {
        for (command, resume) in keys.into_iter().zip(paused) {
            let active = STATE.with_borrow(|s| {
                let t = s.tools.as_ref().unwrap();
                (match command {
                    SCREENSHOT_KEY => s.hotkey,
                    SELECTION_KEY => t.selection,
                    _ => t.clipboard_key,
                }) == Some(true)
            });
            if resume && active == enabled {
                action(hwnd, command, None);
            }
        }
        STATE.with_borrow_mut(|s| s.game_mode = enabled);
    }
}

pub(super) fn action(hwnd: HWND, action: usize, previous: Option<Foreground>) {
    if action == CLIPBOARD {
        open_clipboard(previous);
        return;
    }
    let icon = STATE.with_borrow_mut(|s| {
        if s.game_mode {
            return None;
        }
        let tools = s.tools.as_mut()?;
        tools.notice = match action {
            SCREENSHOT_KEY => toggle(hwnd, KEY, 0, VK_F1, &mut s.hotkey),
            SELECTION_KEY => {
                let notice = toggle(hwnd, SELECTION_ID, MODS, VK_F8, &mut tools.selection);
                if !tools.selection_enabled() {
                    tools.dismiss(hwnd);
                }
                notice
            }
            AUTO_SELECTION => {
                if tools.automatic.take().is_some() {
                    tools.dismiss(hwnd);
                    None
                } else {
                    tools.automatic = gesture::Monitor::start(hwnd);
                    tools.automatic.is_none().then_some("无法开启自动划词")
                }
            }
            SEARCH_ENGINE => {
                tools.engine = (tools.engine + 1) % 3;
                None
            }
            OPEN_LINK => {
                tools.open_link = !tools.open_link;
                tools.dismiss(hwnd);
                None
            }
            SELECTION_EXTRAS => {
                tools.extras = !tools.extras;
                tools.dismiss(hwnd);
                None
            }
            CLIPBOARD_KEY => toggle(hwnd, CLIPBOARD_ID, MODS, VK_F9, &mut tools.clipboard_key),
            _ => return None,
        };
        let status = |binding| match binding {
            Some(true) => "开",
            Some(false) => "注册失败",
            None => "关",
        };
        let tip = wide(&format!(
            "Highlighter · F1 {} · 划词 {} · 剪贴板 {}",
            status(s.hotkey),
            if tools.automatic.is_some() {
                "开"
            } else {
                status(tools.selection)
            },
            status(tools.clipboard_key)
        ));
        s.icon.szTip.fill(0);
        s.icon.szTip[..tip.len()].copy_from_slice(&tip);
        Some(s.icon)
    });
    if let Some(icon) = icon {
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &icon);
        }
    }
}

fn child_path(name: &str) -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

pub(super) fn show_clipboard(lp: isize) {
    if matches(lp, MODS, VK_F9)
        && STATE.with_borrow(|s| {
            s.tools
                .as_ref()
                .is_some_and(|t| t.clipboard_key == Some(true))
        })
    {
        open_clipboard(None);
    }
}

fn open_clipboard(previous: Option<Foreground>) {
    // Capture the caller before process creation can give the user time to switch away.
    let requested = Instant::now();
    let origin = Foreground::current();
    let panel = STATE.with_borrow_mut(|s| {
        let tools = s.tools.as_mut().ok_or("当前模式不可用")?;
        tools.notice = None;
        tools.ensure_panel().map(|pid| (s.icon.hWnd, pid))
    });
    match panel {
        Ok((host, pid)) => focus::open(host, pid, origin, previous, requested),
        Err(message) => surface_notice(message),
    }
}

pub(super) fn matches(lp: isize, modifiers: u32, key: u16) -> bool {
    (lp & !(MOD_NOREPEAT as isize)) == (((key as isize) << 16) | modifiers as isize)
}

pub(super) fn select(lp: isize) {
    if !matches(lp, MODS, VK_F8)
        || !STATE.with_borrow(|s| s.tools.as_ref().is_some_and(|t| t.selection == Some(true)))
    {
        return;
    }
    show_selection(Target::current());
}

fn show_selection(target: Option<Target>) {
    let request = NextToolbar::hotkey(target, Instant::now());
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        focus::cancel_lookup(tools, s.icon.hWnd);
        if let Some(bar) = tools.toolbar.as_mut().filter(|bar| bar.child.running()) {
            bar.next = request;
            bar.dismiss_if_ready();
            return;
        }
        tools.toolbar.take();
        tools.launch_toolbar(s.icon.hWnd, request);
    });
}

pub(super) fn toolbar_ready(window: HWND) {
    STATE.with_borrow_mut(|s| {
        if let Some(bar) = s.tools.as_mut().and_then(|t| t.toolbar.as_mut())
            && bar.owns(window)
        {
            bar.window = window as usize;
            bar.dismiss_if_ready();
        }
    });
}

pub(super) fn toolbar_exited(hwnd: HWND, pid: usize) {
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        // Posted messages are hints. A stale exit cannot consume a newer
        // toolbar's request or replace a still-running process.
        let Some(bar) = tools
            .toolbar
            .take_if(|bar| bar.child.pid as usize == pid && !bar.child.running())
        else {
            return;
        };
        tools.launch_toolbar(hwnd, bar.next);
    });
}

impl Tools {
    fn launch_toolbar(&mut self, host: HWND, mut next: NextToolbar) {
        self.relay.cancel_toolbar();
        let Some(target) =
            next.take_fresh(self.selection_enabled(), Instant::now(), Target::current)
        else {
            return;
        };
        let until = Instant::now() + TOOLBAR_LIMIT;
        let options = format!(
            "--toolbar-actions={}",
            (self.open_link as u8) | ((self.extras as u8) << 1)
        );
        let snapshot = target.session_args();
        let mut args = snapshot.iter().map(String::as_str).collect::<Vec<_>>();
        args.push(&options);
        let launched = child_path("selection-toolbar.exe")
            .and_then(|exe| UiChild::spawn(&exe, &args, true))
            .and_then(|child| self.relay.toolbar(host, child, until, target));
        self.notice = launched.is_err().then_some("无法启动划词工具栏");
        self.toolbar = launched.ok().map(|child| Toolbar {
            child,
            window: 0,
            next: NextToolbar::Idle,
        });
    }
}

#[test]
fn live_tools_reselection_consumes_only_the_latest_valid_hotkey_once() {
    let start = Instant::now();
    let original = Target {
        window: 40,
        pid: 2,
        thread: 3,
        focus: 4,
        sequence: 5,
        owner: 0,
    };
    let latest = Target {
        focus: 9,
        ..original
    };
    let later = start + Duration::from_millis(100);
    let mut next = NextToolbar::default();
    for (target, now) in [(original, start), (latest, later)] {
        next = NextToolbar::hotkey(Some(target), now);
    }
    // The first deadline has passed. The second request is still fresh.
    let at = start + RESELECT_LIMIT;
    assert!(next.take_fresh(true, at, || Some(latest)) == Some(latest));
    let unexpected = || -> Option<Target> { panic!("no authorized hotkey") };
    assert!(next.take_fresh(true, at, unexpected).is_none());
    let pending = || NextToolbar::hotkey(Some(latest), later);
    assert!(pending().take_fresh(false, at, unexpected).is_none());
    assert!(
        pending()
            .take_fresh(true, later + RESELECT_LIMIT, unexpected)
            .is_none()
    );
    assert!(pending().take_fresh(true, at, || Some(original)).is_none());
    assert!(
        NextToolbar::hotkey(None, later)
            .take_fresh(true, at, unexpected)
            .is_none()
    );
}

#[test]
fn editor_tray_tools() {
    assert_eq!(next_binding(None, false), Some(false));
    assert_eq!(next_binding(Some(false), true), Some(true));
    assert_eq!(next_binding(Some(true), false), Some(true));
    assert_eq!(next_binding(Some(true), true), None);
    let key = ((VK_F8 as isize) << 16) | MODS as isize;
    assert!(matches(key, MODS, VK_F8));
    assert!(!matches(key, 0, VK_F1));
    assert!(!matches(key ^ MOD_SHIFT as isize, MODS, VK_F8));
    let t = Target {
        window: 0x20,
        pid: 5,
        thread: 1,
        focus: 2,
        sequence: 7,
        owner: 0,
    };
    assert!(!Target { window: 0, ..t }.external(3));
    assert!(!Target { pid: 0, ..t }.external(3));
    assert!(!Target { pid: 3, ..t }.external(3));
    assert!(t.external(3));
    assert_eq!(t.session_args()[2], "32");
    assert_eq!(t.session_args()[4], "5");
}
