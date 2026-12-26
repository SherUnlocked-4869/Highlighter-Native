//! Tray actions and per-user hotkeys. The benchmark and layout instances have no Tools.
use super::*;
use platform_win::selection::{Target, Tool, ToolbarSettings};
use ui_process::TimedChild;
#[cfg(feature = "selection-timing")]
use platform_win::selection::latency::{Stage, Trace};
mod focus;
mod keys;
pub(crate) use focus::owns as owns_clipboard;
pub(super) use keys::{handle as hotkey, recording, request as shortcut_request, restore};
pub(super) mod gesture;
pub(super) use focus::Foreground;
pub(super) use gesture::{EVENT as GESTURE, handle as gesture_event};
pub(super) mod pause;
mod relay;
pub(super) use relay::{ARRIVAL, RECEIPT, TRANSFER_TIMER, incoming, poll, send_image};
pub(crate) use relay::{explain_clipboard, has_answer, restore_answer};
#[cfg(feature = "session-probe")]
pub use relay::{overlap_probe, session_probe};

use crate::home::{AUTO_SELECTION, CLIPBOARD, CLIPBOARD_KEY, SCREENSHOT_KEY, SELECTION_KEY};
pub(super) const SELECTION_ID: i32 = 2;
pub(super) const CLIPBOARD_ID: i32 = 3;
const MODS: u32 = MOD_CONTROL | MOD_SHIFT;
const TOOLBAR_LIMIT: Duration = Duration::from_secs(20);
const RESELECT_LIMIT: Duration = Duration::from_secs(2);
pub(super) const TOOLBAR_EXITED: u32 = WM_APP + 48;

struct Drag {
    points: [i32; 4],
    permit: pause::Permit,
}

#[cfg(test)]
impl Drag {
    fn sample(target: Target, points: [i32; 4]) -> Self {
        let mut policy = pause::Policy::default();
        policy.replace(Some(Default::default()));
        Self {
            points,
            permit: policy.permit(target).unwrap(),
        }
    }
}

// One slot, no text. A later invalid hotkey or disabling the binding also
// discards an earlier request that is still waiting for the old process.
#[derive(Default)]
enum NextToolbar {
    #[default]
    Idle,
    Dismiss,
    Replace(Target, Instant, Option<Drag>),
}

impl NextToolbar {
    fn automatic_pid(&self) -> Option<u32> {
        match self {
            Self::Replace(target, _, Some(_)) => Some(target.pid),
            _ => None,
        }
    }

    fn cancel_automatic(&mut self, pid: u32, running: Option<u32>) {
        if self.automatic_pid() == Some(pid) || (running == Some(pid) && matches!(self, Self::Idle))
        {
            *self = Self::Dismiss;
        }
    }

    fn hotkey(target: Option<Target>, now: Instant) -> Self {
        target.map_or(Self::Dismiss, |t| {
            Self::Replace(t, now + RESELECT_LIMIT, None)
        })
    }

    fn take_fresh(
        &mut self,
        enabled: bool,
        now: Instant,
        current: impl FnOnce() -> Option<Target>,
    ) -> Option<Target> {
        match std::mem::take(self) {
            Self::Replace(target, until, _)
                if enabled && now < until && target.accepts(current()) =>
            {
                Some(target)
            }
            _ => None,
        }
    }
}

struct Toolbar {
    child: TimedChild,
    automatic: Option<pause::Permit>,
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
    keys: keys::Keys,
    automatic: gesture::Automatic,
    pauses: pause::Session,
    selection_rules: pause::Policy,
    actions: ToolbarSettings,
    custom: Vec<(Tool, String, usize)>,
}

impl Tools {
    fn allows_gesture(&self, permit: &pause::Permit, pid: u32) -> bool {
        self.automatic.active()
            && !self.pauses.blocked(pid)
            && self.selection_rules.accepts(permit, pid)
    }

    fn cancel_automatic(&mut self, hwnd: HWND, pid: u32) {
        self.automatic.cancel_process(hwnd, pid);
        if let Some(bar) = &mut self.toolbar {
            let running = bar.automatic.as_ref().map(|permit| permit.pid);
            bar.next.cancel_automatic(pid, running);
            if running == Some(pid) {
                self.relay.cancel_toolbar();
                bar.dismiss_if_ready();
            }
        }
    }

    fn selection_enabled(&self) -> bool {
        (!self.actions.empty() || !self.custom.is_empty())
            && (self.automatic.active() || self.selection == Some(true))
    }

    fn tool_enabled(&self, tool: Tool) -> bool {
        self.actions.enabled(tool) || self.custom.iter().any(|(id, _, _)| *id == tool)
    }

    pub(super) fn dismiss(&mut self, hwnd: HWND) {
        focus::cancel_lookup(self, hwnd);
        self.relay.answers.cancel(hwnd);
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
            | ((self.automatic.enabled as isize) << 8)
            | ((self.automatic.unavailable() as isize) << 23)
            | ((self.actions.engine as isize) << 9)
            | ((self.actions.enabled(Tool::Open) as isize) << 11)
            | ((self.actions.enabled(Tool::SingleLine) as isize) << 12)
    }

    pub fn append(&self, menu: HMENU, game: bool) -> bool {
        let binding = if game { MF_GRAYED } else { MF_STRING };
        unsafe {
            AppendMenuW(menu, MF_STRING, CLIPBOARD, caption("打开剪贴板历史").as_ptr()) != 0
                && AppendMenuW(menu, MF_SEPARATOR, 0, null_mut()) != 0
                && AppendMenuW(
                    menu,
                    binding
                        | if self.automatic.enabled {
                            MF_CHECKED
                        } else {
                            0
                        },
                    AUTO_SELECTION,
                    caption(if self.automatic.unavailable() {
                        "启用自动划词（监听失败）"
                    } else {
                        "启用自动划词"
                    }).as_ptr(),
                ) != 0
                && self
                    .notice
                    .or_else(|| {
                        self.relay
                            .answers
                            .restore_failed
                            .then_some("最近对话无法读取，请重新划词")
                    })
                    .or_else(|| {
                        self.relay
                            .answers
                            .explain_failed
                            .then_some("无法解释剪贴板，请重新复制非敏感文本（最多 10000 字符）")
                    })
                    .is_none_or(|message| {
                        AppendMenuW(menu, MF_GRAYED, 0, caption(message).as_ptr()) != 0
                    })
        }
    }

    pub fn stop(&mut self, hwnd: HWND) {
        self.automatic.configure(hwnd, false);
        focus::stop(self, hwnd);
        self.keys.pause(hwnd);
        self.toolbar.take();
        self.relay.stop(hwnd);
    }

    pub fn close(self) {
        if let Some(child) = self.clipboard {
            close_child(child);
        }
    }
}

#[cfg(test)]
fn next_binding(previous: Option<bool>, success: bool) -> Option<bool> {
    if previous == Some(true) {
        (!success).then_some(true)
    } else {
        Some(success)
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
    crate::tray::cancel(hwnd);
    STATE.with_borrow_mut(|s| {
        if s.game_mode == enabled {
            return;
        }
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        tools.automatic.pause(hwnd, enabled);
        if enabled {
            tools.dismiss(hwnd);
            tools.keys.pause(hwnd);
        } else {
            tools.keys.resume(hwnd);
        }
        tools.sync(&mut s.hotkey);
        s.game_mode = enabled;
    });
}

pub(super) fn reload_custom(hwnd: HWND) -> bool {
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return false;
        };
        // A slot can be reused or its prompt changed without a label change.
        // Withdraw the old click authority even when the layout looks identical.
        tools.dismiss(hwnd);
        tools.custom = crate::ai::custom_buttons(tools.actions);
        true
    })
}

// Suspend before the home process changes the encrypted value. A failed
// reload cannot leave a previously allowed reader active. Keep manual
// hotkeys and temporary, handle-bound tray pauses independent.
pub(super) fn selection_rules(hwnd: HWND, reload: bool) -> bool {
    let rules = reload.then(home::manual::List::load).and_then(Result::ok);
    let ready = !reload || rules.is_some();
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return false;
        };
        tools.selection_rules.replace(rules);
        if let Some(bar) = &mut tools.toolbar {
            if bar.next.automatic_pid().is_some()
                || bar.automatic.is_some() && matches!(bar.next, NextToolbar::Idle)
            {
                bar.next = NextToolbar::Dismiss;
            }
            if bar.automatic.is_some() {
                tools.relay.cancel_toolbar();
            }
            bar.dismiss_if_ready();
        }
        if reload && tools.automatic.enabled {
            // A new monitor also drops old button-downs and timer callbacks.
            tools.automatic.configure(hwnd, true);
        }
        ready
    })
}

pub(super) fn toolbar_settings(hwnd: HWND, value: Option<u32>) -> isize {
    STATE.with_borrow_mut(|s| {
        let Some(tools) = &mut s.tools else { return 0 };
        if let Some(value) = value {
            let Some(settings) = ToolbarSettings::decode(value) else {
                return 0;
            };
            if settings != tools.actions {
                if !preferences::set("ToolbarLayout", value) {
                    return 0;
                }
                tools.dismiss(hwnd);
                tools.actions = settings;
                tools.custom = crate::ai::custom_buttons(settings);
            }
        }
        tools.actions.encode() as isize
    })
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
            SCREENSHOT_KEY..=CLIPBOARD_KEY => {
                tools.toggle_key(hwnd, action - SCREENSHOT_KEY, &mut s.hotkey)
            }
            AUTO_SELECTION => {
                let enabled = !tools.automatic.enabled;
                tools.automatic.configure(hwnd, enabled);
                if !enabled {
                    tools.dismiss(hwnd);
                }
                None
            }
            _ => return None,
        };
        let status = |binding| locale::tr(match binding {
            Some(true) => "开",
            Some(false) => "注册失败",
            None => "关",
        });
        let tip = wide(&platform_win::tr_format!(
            "Highlighter · 截图 {} · 划词 {} · 剪贴板 {}",
            "Highlighter · Capture {} · Selection {} · Clipboard {}",
            "Highlighter · 截圖 {} · 劃詞 {} · 剪貼簿 {}",
            status(s.hotkey),
            if tools.automatic.active() {
                status(Some(true))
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
        if action == AUTO_SELECTION {
            preferences::save();
        }
        tray::tip_changed(icon.hWnd);
    }
}

fn child_path(name: &str) -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

pub(super) fn sync_clipboard() {
    let pid = STATE.with_borrow_mut(|s| {
        let t = s.tools.as_mut()?;
        if home::listening(home::clipboard_options()) {
            match t.ensure_panel() {
                Ok(pid) => Some(pid),
                Err(e) => {
                    t.notice = Some(e);
                    None
                }
            }
        } else {
            t.clipboard
                .as_ref()
                .filter(|child| !child.exited())
                .map(UiChild::id)
        }
    });
    if let Some(hwnd) = pid.and_then(panel_control) {
        unsafe {
            PostMessageW(hwnd, home::CLIP_UPDATE, 0, 0);
        }
    }
}
pub(super) fn clipboard_manager() -> Option<HWND> {
    STATE
        .with_borrow(|s| s.tools.as_ref()?.clipboard.as_ref().map(UiChild::id))
        .and_then(panel_control)
}
pub(super) fn clipboard_counts() -> isize {
    let Some(window) = clipboard_manager() else {
        return 0;
    };
    let mut counts = 0;
    unsafe {
        SendMessageTimeoutW(
            window,
            home::CLIP_STATS,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            120,
            &mut counts,
        );
    }
    counts as isize
}
fn panel_control(pid: u32) -> Option<HWND> {
    let mut window = null_mut();
    unsafe {
        loop {
            window = FindWindowExW(
                HWND_MESSAGE,
                window,
                w!("Highlighter.Native.ClipboardSession"),
                home::CLIP_CONTROL,
            );
            if window.is_null() {
                return None;
            }
            let mut actual = 0;
            GetWindowThreadProcessId(window, &mut actual);
            if actual == pid {
                return Some(window);
            }
        }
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

fn show_selection(target: Option<Target>) {
    request_selection(NextToolbar::hotkey(target, Instant::now()));
}

fn request_selection(request: NextToolbar) {
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        if let NextToolbar::Replace(target, _, Some(drag)) = &request
            && !tools.allows_gesture(&drag.permit, target.pid)
        {
            return;
        }
        focus::cancel_lookup(tools, s.icon.hWnd);
        tools.relay.answers.cancel(s.icon.hWnd);
        if let Some(bar) = tools.toolbar.as_mut().filter(|bar| bar.child.running()) {
            bar.next = request;
            bar.dismiss_if_ready();
            return;
        }
        tools.toolbar.take();
        tools.launch_toolbar(s.icon.hWnd, request);
    });
}

// A new gesture can already have replaced a reader that has no window yet.
// This only vetoes delayed reads. It never authorizes an action or supplies text.
pub(super) fn toolbar_pending(pid: usize, mode: isize) -> bool {
    STATE.with(|state| {
        state.try_borrow().is_ok_and(|s| {
            !s.game_mode
                && s.tools.as_ref().is_some_and(|tools| {
                    tools.selection_enabled()
                        && !tools.automatic.awaiting_gesture()
                        && tools.toolbar.as_ref().is_some_and(|bar| {
                            bar.child.pid as usize == pid
                                && matches!(bar.next, NextToolbar::Idle)
                                && bar.automatic.as_ref().is_none_or(|permit| {
                                    tools.allows_gesture(permit, permit.pid)
                                })
                                && match mode {
                                    0 => bar.window == 0,
                                    selection::AUTO_READ => bar.automatic.is_some(),
                                    selection::WINC_READ => {
                                        bar.automatic.is_some()
                                            && crate::home::winc_ocr_allowed()
                                    }
                                    _ => false,
                                }
                        })
                })
        })
    })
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
        #[cfg(feature = "selection-timing")]
        let mut trace = match &next {
            NextToolbar::Replace(_, until, _) => Trace::dispatch((*until - RESELECT_LIMIT).elapsed()),
            _ => Trace::default(),
        };
        let drag = match &mut next {
            NextToolbar::Replace(_, _, drag) => drag.take(),
            _ => None,
        };
        let Some(target) =
            next.take_fresh(self.selection_enabled(), Instant::now(), Target::current)
        else {
            return;
        };
        if drag
            .as_ref()
            .is_some_and(|drag| !self.allows_gesture(&drag.permit, target.pid))
        {
            return;
        }
        let gesture = drag.as_ref().map(|d| {
            let [x1, y1, x2, y2] = d.points;
            format!("--selection-gesture:{x1}:{y1}:{x2}:{y2}")
        });
        let until = Instant::now() + TOOLBAR_LIMIT;
        let options = format!("--toolbar-actions:{}", self.actions.encode());
        let snapshot = target.session_args();
        let mut args = snapshot.iter().map(String::as_str).collect::<Vec<_>>();
        args.push(&options);
        if let Some(flag) = gesture.as_deref() {
            args.push(flag);
        }
        let launched = child_path("selection-toolbar.exe")
            .and_then(|exe| {
                #[cfg(feature = "selection-timing")]
                trace.mark(Stage::SpawnBegin);
                let child = UiChild::spawn(&exe, &args, true);
                #[cfg(feature = "selection-timing")]
                trace.mark(Stage::SpawnEnd);
                child
            })
            .and_then(|child| {
                self.relay.toolbar(
                    host,
                    child,
                    until,
                    target,
                    self.custom.clone(),
                    gesture.is_some(),
                )
            });
        #[cfg(feature = "selection-timing")]
        if launched.is_ok() { trace.publish(); }
        self.notice = launched.is_err().then_some("无法启动划词工具栏");
        if launched.is_ok() && self.automatic.enabled {
            self.pauses.remember(target);
        }
        self.toolbar = launched.ok().map(|child| Toolbar {
            child,
            automatic: drag.map(|drag| drag.permit),
            window: 0,
            next: NextToolbar::Idle,
        });
    }
}

#[test]
fn first_selection_before_copy_can_launch_but_never_survives_a_copy() {
    let now = Instant::now();
    let first = Target {
        window: 40,
        pid: 2,
        thread: 3,
        focus: 4,
        sequence: 0,
        owner: 0,
    };
    let drag = || {
        NextToolbar::Replace(
            first,
            now + RESELECT_LIMIT,
            Some(Drag::sample(first, [2, 8, 72, 8])),
        )
    };
    assert!(first.external(10));
    for mut pending in [drag(), NextToolbar::hotkey(Some(first), now)] {
        assert!(pending.take_fresh(true, now, || Some(first)) == Some(first));
    }
    let copied = Target {
        sequence: 9,
        ..first
    };
    assert!(drag().take_fresh(true, now, || Some(copied)).is_none());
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
