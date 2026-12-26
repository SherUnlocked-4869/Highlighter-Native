//! Short-lived selection tool. A click dispatches an action. The opt-in
//! edit fallback is handled by the host before the toolbar is shown.
#![windows_subsystem = "windows"]

#[path = "selection-toolbar/bar.rs"]
mod bar;
#[path = "selection-toolbar/model.rs"]
mod model;
#[path = "selection-toolbar/regions.rs"]
mod regions;
#[path = "selection-toolbar/uia.rs"]
mod uia;
#[path = "selection-toolbar/watch.rs"]
mod watch;
use bar::{Bar, screen};
use model::{Action, Area, Target};
use platform_win::session::{Ack, Kind, Pipe, SelectionFallbacks, valid_lookup};
use std::time::{Duration, Instant};
#[cfg(feature = "selection-timing")]
use platform_win::selection::latency::{Stage, Trace};
use windows::Win32::{
    System::Com::*,
    UI::Accessibility::{CUIAutomation8, IUIAutomation2},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::WindowsAndMessaging::*,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn automation() -> Option<(Apartment, IUIAutomation2)> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let apartment = Apartment;
        let client: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        client.SetConnectionTimeout(500).ok()?;
        client.SetTransactionTimeout(500).ok()?;
        Some((apartment, client))
    }
}

fn matches_target(args: &[String], target: Target) -> bool {
    match args {
        [secondary] => secondary == "--secondary",
        [secondary, w, hwnd, p, pid] => {
            secondary == "--secondary"
                && w == "--target-hwnd"
                && p == "--target-pid"
                && hwnd.parse::<usize>().ok() == Some(target.window)
                && pid.parse::<u32>().ok() == Some(target.pid)
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Launch {
    Plain,
    Session,
}

fn launch(args: &[String], target: Target) -> Option<Launch> {
    // The shorter manual form cannot authorize a session. Compare the whole
    // hotkey snapshot before accepting a pipe or asking UIA for the selection.
    if matches_target(args, target) {
        Some(Launch::Plain)
    } else {
        (args == target.session_args().as_slice()).then_some(Launch::Session)
    }
}

fn collection_status(result: std::io::Result<Ack>) -> &'static str {
    match result {
        Ok(Ack::Stored) => "已收录到面板",
        Ok(Ack::Rejected) => "目标变更或面板拒收",
        Ok(Ack::Busy) => "面板忙，未收录",
        Err(_) => "收录结果未确认，未重发",
    }
}

fn lookup_history(text: &str, send: impl FnOnce(&str) -> std::io::Result<Ack>) -> &'static str {
    let query = text.trim();
    if !valid_lookup(query) {
        return if query.is_empty() {
            "请选择非空文字"
        } else if query.contains([
            '\r', '\n', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
        ]) {
            "查历史仅支持单行文字"
        } else if query.chars().any(char::is_control) {
            "搜索词不能含控制字符"
        } else {
            "搜索词超过 256 个 UTF-16 单元"
        };
    }
    match send(query) {
        Ok(Ack::Stored) => "已在面板应用搜索",
        Ok(Ack::Rejected) => "目标变更或面板拒绝搜索",
        Ok(Ack::Busy) => "面板忙，未搜索",
        Err(_) => "搜索结果未确认，未重发",
    }
}

// Prepare the transfer before locking. No UIA calls, clipboard payload reads
// or retry loop between the final sequence check and the write.
fn publish(
    bar: &Bar,
    target: Target,
    text: &str,
    private: bool,
    until: Instant,
) -> Result<(), &'static str> {
    const CF_UNICODETEXT: u32 = 13;
    let policy = platform_win::ClipboardPolicy::prepare(private)?;
    let units = platform_win::wide(text);
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of_val(units.as_slice()));
        if h.is_null() {
            return Err("无法分配复制所需的内存");
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            GlobalFree(h);
            return Err("无法准备复制内容");
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr.cast::<u16>(), units.len());
        SetLastError(ERROR_SUCCESS);
        if GlobalUnlock(h) != 0 || GetLastError() != ERROR_SUCCESS {
            GlobalFree(h);
            return Err("无法准备复制内容");
        }
        if OpenClipboard(bar.0) == 0 {
            GlobalFree(h);
            return Err("无法打开剪贴板");
        }
        let mut transferred = false;
        let result = if IsWindowVisible(bar.0) == 0
            || GetOpenClipboardWindow() != bar.0
            || !target.accepts(Target::current())
        {
            Err("目标或剪贴板已变化，已取消")
        } else if Instant::now() >= until {
            Err("复制超时，请重新选择")
        } else if EmptyClipboard() == 0 {
            Err("无法清空剪贴板")
        } else {
            policy.publish(bar.0, || {
                transferred = IsWindowVisible(bar.0) != 0
                    && Instant::now() < until
                    && target.accepts_after_clear(Target::current(), bar.0 as usize)
                    && !SetClipboardData(CF_UNICODETEXT, h).is_null();
                transferred
            })
        };
        let closed = CloseClipboard() != 0;
        // SetClipboardData transfers ownership even if closing later fails.
        if !transferred {
            GlobalFree(h);
        }
        result?;
        if !closed {
            return Err("已写入，关闭剪贴板失败");
        }
        Ok(())
    }
}

fn run() -> Option<()> {
    #[cfg(feature = "selection-timing")]
    let mut trace = {
        let mut trace = Trace::default();
        trace.mark(Stage::HelperEntry);
        trace
    };
    let until = Instant::now() + Duration::from_secs(12);
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["--capture-regions"] {
        platform_win::initialize().ok()?;
        return regions::run();
    }
    if args.iter().any(|arg| arg == "--overlap-bar") {
        // Never let a missing feature or malformed probe command reach the
        // foreground, clipboard, session or UIA path.
        #[cfg(feature = "overlap-probe")]
        if args == ["--secondary", "--overlap-bar"] {
            return bar::overlap::run(until);
        }
        return None;
    }
    platform_win::initialize().ok()?;
    let target = Target::current()?;
    // Only a full host session can include the physical drag/double-click
    // coordinates. The existing keyboard and manual forms have no gesture.
    let (args, gesture) = match args.split_last() {
        Some((last, base)) if base.len() == 15 => (base, Some(uia::Gesture::parse(last)?)),
        _ => (args.as_slice(), None),
    };
    let (args, actions) = match args.split_last() {
        Some((last, args)) if args.len() == 14 && last.starts_with("--toolbar-actions:") => {
            let flags = last
                .strip_prefix("--toolbar-actions:")?
                .parse::<usize>()
                .ok()?;
            (args, flags)
        }
        _ => (args, 0),
    };
    let hosted = launch(args, target)? == Launch::Session;
    let mut fallbacks = SelectionFallbacks::default();
    let mut pipe = if hosted {
        let mut pipe = Pipe::connect(Kind::Text).ok()?;
        let (custom, enabled) = pipe.read_buttons().ok()?;
        fallbacks = enabled;
        if actions > 3 {
            let settings =
                platform_win::selection::ToolbarSettings::decode(u32::try_from(actions).ok()?)?;
            if settings.empty() && custom.is_empty() {
                return None;
            }
        }
        model::install_custom(custom)?;
        Some(pipe)
    } else {
        None
    };
    if Instant::now() >= until || !target.accepts(Target::current()) {
        return None;
    }
    // A window can span monitors. Select by the actual text rectangles,
    // independent of the cursor and of the monitor containing most of the window.
    let desktop = if hosted {
        unsafe {
            let (x, y) = (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
            );
            Area(
                x,
                y,
                x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        }
    } else {
        screen()?
    };
    let source = watch::Source::start(target, desktop)?;
    // A list edit can revoke an already launched automatic reader while
    // it connects to the host. Check before creating or querying UIA.
    if gesture.is_some() && !pipe.as_ref().is_some_and(|p| source.pending(p, 0)) {
        return None;
    }
    let (_apartment, client) = automation()?;
    #[cfg(feature = "selection-timing")]
    trace.mark(Stage::UiaBegin);
    let direct = uia::Selection::read(&client, target, desktop, gesture, || {
        pipe.as_ref().is_some_and(|p| source.pending(p, 0))
    });
    #[cfg(feature = "selection-timing")]
    trace.mark(Stage::UiaEnd);
    let resolved = match direct {
        Some(selection) if fallbacks.winc => {
            pipe.as_mut()?.winc_ocr(None).ok()?;
            Some(selection)
        }
        None if fallbacks.winc => Some(uia::Selection::from_winc(
            &client,
            target,
            desktop,
            gesture?,
            pipe.as_mut()?,
            &source,
        )?),
        direct => direct,
    };
    let (selection, target) = match resolved {
        Some(selection) => {
            if fallbacks.clipboard {
                pipe.as_mut()?.selection_source(None).ok()?;
            }
            (selection, target)
        }
        None if fallbacks.clipboard
            && gesture.is_none_or(|g| g.starts_in(target.focus))
            && Instant::now() < until
            && source.anchored()
            && (gesture.is_none() || pipe.as_ref().is_some_and(|p| source.pending(p, 0))) =>
        {
            uia::Selection::from_edit(&client, target, desktop, pipe.as_mut()?)?
        }
        None => return None,
    };
    #[cfg(feature = "selection-timing")]
    trace.mark(Stage::Resolved);
    let monitor = bar::selection_screen(selection.bounds)?;
    if !hosted && monitor != desktop {
        return None;
    }
    if Instant::now() >= until {
        return None;
    }
    let bar = Bar::show(
        monitor,
        &selection,
        actions,
        target,
        pipe.is_some(),
        &source,
    )?;
    #[cfg(feature = "selection-timing")]
    trace.mark(Stage::Ready);
    if let Some(host) = pipe.as_ref().and_then(Pipe::toolbar_window) {
        unsafe {
            PostMessageW(
                host as HWND,
                platform_win::selection::TOOLBAR_READY,
                bar.0 as usize,
                0,
            );
        }
    }
    #[cfg(feature = "selection-timing")]
    trace.publish();
    let choice = bar.choose(target, until, &source)?;
    if choice.action == Action::Close || (choice.action.uses_panel() && choice.private) {
        return None;
    }
    let unchanged = selection.unchanged(&client, target, monitor, |mode| {
        if gesture.is_none() {
            return mode == platform_win::selection::AUTO_READ;
        }
        pipe.as_ref().is_some_and(|p| source.pending(p, mode))
    });
    if bar::selection_screen(selection.bounds) != Some(monitor)
        || !bar.confirm(target, until, &source)
    {
        return None;
    }
    let status = if !unchanged {
        "复核未通过，请重新选择"
    } else if choice.action.uses_panel() {
        let pipe = pipe.as_mut()?;
        if unsafe { IsWindowVisible(bar.0) } == 0
            || !target.accepts(Target::current())
            || Instant::now() >= until
        {
            "目标已变化或超时，已取消"
        } else if choice.action == Action::ImageTranslate {
            if !bar.hide_for_capture()
                || !source.anchored()
                || !target.accepts(Target::current())
                || Instant::now() >= until
            {
                return None;
            }
            return (pipe.image_translation(selection.image_bounds()).ok()? == Ack::Stored)
                .then_some(());
        } else if matches!(choice.action, Action::Search | Action::Open) {
            match pipe.browse(&selection.text, choice.action == Action::Open) {
                Ok(Ack::Stored) => return Some(()),
                _ => "未能打开浏览器",
            }
        } else if let Some(tool) = choice.action.answer() {
            use platform_win::selection::Tool;
            // Position the result relative to the actual strip, including
            // monitor-edge clamping. Selection validation above still uses
            // the original text range and its screen bounds.
            let mut strip = RECT::default();
            if unsafe { GetWindowRect(bar.0, &mut strip) } == 0 {
                return None;
            }
            let anchor = [strip.left, strip.top, strip.right, strip.bottom];
            match pipe.answer(tool, &selection.text, anchor) {
                Ok(Ack::Stored) => return Some(()),
                Ok(Ack::Busy) => "请先关闭一个对话窗口",
                _ if tool == Tool::Translate => "未能打开翻译窗口",
                _ if tool == Tool::Explain => "未能打开解释窗口",
                _ => "未能打开自定义功能",
            }
        } else if choice.action == Action::Todo {
            match pipe.todo(&selection.text) {
                Ok(Ack::Stored) => return Some(()),
                Ok(Ack::Busy) => "请先完成待办转入",
                _ => "未能打开待办预览",
            }
        } else if choice.action == Action::Lookup {
            lookup_history(&selection.text, |query| pipe.lookup(query))
        } else {
            // Send the original once. An interrupted reply may follow a commit.
            collection_status(pipe.offer_text(&selection.text))
        }
    } else {
        let text = choice.action.text(&selection.text)?;
        match publish(&bar, target, &text, choice.private, until) {
            Ok(()) if choice.private => "已复制并标记跳过历史",
            Ok(()) => return Some(()),
            Err(message) => message,
        }
    };
    bar.feedback(status, target, &source);
    Some(())
}

fn intersects(a: Area, b: Area) -> bool {
    a.0 < b.2 && a.1 < b.3 && b.0 < a.2 && b.1 < a.3
}
fn main() {
    let _ = run();
}

#[test]
fn workflow_a_history_lookup_is_connected_explicit_and_never_truncated() {
    use bar::Choice;
    use model::Layout;
    use platform_win::selection::{Tool, ToolbarSettings};
    let mut settings = ToolbarSettings::default();
    assert!(!settings.enabled(Tool::Lookup));
    settings.toggle(Tool::Lookup);
    let plain = Layout::new(144, false).with_options(settings.encode() as usize);
    let connected = Layout::new(144, true).with_options(settings.encode() as usize);
    assert!(!plain.buttons().any(|(action, ..)| action.uses_panel()));
    let (action, lookup, _) = connected.buttons().last().unwrap();
    assert_eq!(action, Action::Lookup);
    // The trailing inset and the button edge round separately at 150% DPI.
    assert_eq!(
        lookup.2,
        connected.px(platform_win::locale::pick(416, 566, 416))
    );
    assert_eq!(connected.width(), lookup.2 + connected.px(6));
    assert_eq!(lookup.1, connected.px(6));
    assert_eq!(lookup.3, connected.px(40));
    let work = Area(-960, -80, 0, 1120);
    let selected = Area(-20, -76, -3, -48);
    let bar = connected.position(work, selected).unwrap();
    assert!(work.contains(bar) && !intersects(bar, selected));
    let x = (lookup.0 + lookup.2) / 2;
    let hit = connected.hit(x, connected.px(21));
    assert_eq!(hit, Some(Action::Lookup));
    assert_eq!(plain.hit(x, plain.px(21)), None);
    assert_eq!(connected.hit(lookup.0 - 1, lookup.1), None);
    assert_eq!(connected.hit(lookup.2, lookup.1), None);
    let shifted = Choice {
        action: Action::Lookup,
        private: true,
    };
    assert_eq!(shifted.released(hit, true).unwrap().action, Action::Close);
    assert!(Action::Lookup.text("sample").is_none());

    let limit = "😀".repeat(128);
    let result = lookup_history(&format!(" \t{limit}\r\n"), |query| {
        assert_eq!(query, limit);
        Ok(Ack::Stored)
    });
    assert_eq!(result, "已在面板应用搜索");
    let over_limit = format!("{limit}a");
    for (invalid, expected) in [
        ("  ", "请选择非空文字"),
        ("甲\n乙", "查历史仅支持单行文字"),
        ("甲\u{2028}乙", "查历史仅支持单行文字"),
        ("甲\t乙", "搜索词不能含控制字符"),
        (over_limit.as_str(), "搜索词超过 256 个 UTF-16 单元"),
    ] {
        assert_eq!(
            lookup_history(invalid, |_| panic!("invalid query sent")),
            expected
        );
    }
}

#[test]
fn intent_guard_toolbar_requires_the_complete_hotkey_snapshot() {
    let target = Target {
        window: 17,
        pid: 21,
        thread: 3,
        focus: 4,
        sequence: 5,
        owner: 0,
    };
    let command = "--selection-display --target-hwnd 17 --target-pid 21 --target-thread 3 --target-focus 4 --target-sequence 5 --target-owner 0 --session-pipe";
    let args = command
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(launch(&args, target), Some(Launch::Session));
    let first = Target {
        sequence: 0,
        ..target
    };
    let initial_args = first.session_args();
    assert_eq!(launch(&initial_args, first), Some(Launch::Session));
    assert_eq!(launch(&initial_args, target), None);
    assert_eq!(launch(&args, first), None);
    let mut manual = args.clone();
    manual[0] = "--secondary".into();
    assert_eq!(launch(&manual, target), None);
    for changed in [
        Target {
            window: 18,
            ..target
        },
        Target { pid: 22, ..target },
        Target {
            thread: 9,
            ..target
        },
        Target { focus: 9, ..target },
        Target {
            sequence: 6,
            ..target
        },
        Target { owner: 9, ..target },
    ] {
        assert_eq!(launch(&args, changed), None);
    }
    let mut partial = args[..5].to_owned();
    partial.push("--session-pipe".into());
    assert_eq!(launch(&partial, target), None);
}

#[test]
fn session_pipe_toolbar_requires_host_click_and_ack() {
    use bar::Choice;
    use model::Layout;
    use platform_win::selection::{Tool, ToolbarSettings};
    let target = Target {
        window: 41,
        pid: 8,
        thread: 1,
        focus: 2,
        sequence: 3,
        owner: 4,
    };
    let mode = |input: &str| {
        let args = input
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        launch(&args, target)
    };
    let host = "--secondary --target-hwnd 41 --target-pid 8";
    let session_command = target.session_args().join(" ");
    assert_eq!(mode("--secondary"), Some(Launch::Plain));
    assert_eq!(mode(host), Some(Launch::Plain));
    assert_eq!(mode(&session_command), Some(Launch::Session));
    assert_eq!(mode("--secondary --session-pipe"), None);
    assert_eq!(
        mode(&session_command.replace("--target-pid 8", "--target-pid 9")),
        None
    );
    assert_eq!(mode(&format!("{session_command} --session-pipe")), None);

    let mut settings = ToolbarSettings::default();
    assert!(!settings.enabled(Tool::Collect));
    settings.toggle(Tool::Collect);
    let plain = Layout::new(120, false).with_options(settings.encode() as usize);
    let session = Layout::new(120, true).with_options(settings.encode() as usize);
    let (action, rect, _) = session.buttons().last().unwrap();
    assert_eq!(action, Action::Collect);
    let hit = |layout: Layout| layout.hit((rect.0 + rect.2) / 2, layout.px(20));
    assert_eq!(hit(plain), None);
    assert_eq!(hit(Layout::new(120, true)), None);
    assert_eq!(hit(session), Some(Action::Collect));
    // Close is a cancellation result, not a clickable trailing button.
    for layout in [plain, session] {
        assert!(!layout.buttons().any(|(action, ..)| action == Action::Close));
        assert_eq!(layout.hit(layout.width() - 1, layout.px(20)), None);
    }
    assert!(session.width() > plain.width());
    let collect = Choice {
        action: Action::Collect,
        private: false,
    };
    let shifted = Choice {
        private: true,
        ..collect
    };
    let release = |choice: Choice, private| choice.released(hit(session), private).unwrap().action;
    assert_eq!(release(collect, false), Action::Collect);
    assert_eq!(release(shifted, true), Action::Close);
    assert_eq!(release(shifted, false), Action::Close);
    assert_eq!(release(collect, true), Action::Close);
    assert!(collect.released(Some(Action::Copy), false).is_none());
    assert!(Action::Collect.text("sample").is_none());
    assert_eq!(collection_status(Ok(Ack::Stored)), "已收录到面板");
    assert_eq!(collection_status(Ok(Ack::Rejected)), "目标变更或面板拒收");
    assert_eq!(collection_status(Ok(Ack::Busy)), "面板忙，未收录");
    assert_eq!(
        collection_status(Err(std::io::ErrorKind::BrokenPipe.into())),
        "收录结果未确认，未重发"
    );
}

#[test]
fn toolbar_guard_requires_complete_host_identity_or_manual_secondary_flag() {
    let target = Target {
        window: 17,
        pid: 21,
        thread: 3,
        focus: 4,
        sequence: 5,
        owner: 6,
    };
    let valid = |input: &str| {
        matches_target(
            &input
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            target,
        )
    };
    assert!(valid("--secondary"));
    assert!(valid("--secondary --target-hwnd 17 --target-pid 21"));
    for wrong in [
        "",
        "--target-hwnd 17 --target-pid 21",
        "--secondary --target-pid 21",
        "--secondary --target-hwnd 71 --target-pid 21",
        "--secondary --target-hwnd 17 --target-pid 12",
    ] {
        assert!(!valid(wrong));
    }
}
