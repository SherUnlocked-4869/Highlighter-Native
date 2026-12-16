//! Explicit, short-lived selection tool. Only a verified hardware click can
//! publish to the clipboard or send selected text to a connected session.
#![windows_subsystem = "windows"]

#[path = "selection-toolbar/bar.rs"]
mod bar;
#[path = "selection-toolbar/model.rs"]
mod model;
#[path = "selection-toolbar/uia.rs"]
mod uia;
use bar::{Bar, screen};
use model::{Action, Area, Target};
use platform_win::session::{Ack, Kind, Pipe};
use std::time::{Duration, Instant};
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
    let until = Instant::now() + Duration::from_secs(12);
    let args = std::env::args().skip(1).collect::<Vec<_>>();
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
    let hosted = launch(&args, target)? == Launch::Session;
    let mut pipe = if hosted {
        Pipe::connect(Kind::Text).ok()
    } else {
        None
    };
    if Instant::now() >= until || !target.accepts(Target::current()) {
        return None;
    }
    let monitor = screen()?;
    let mut r = RECT::default();
    if unsafe { GetWindowRect(target.window as HWND, &mut r) } == 0
        || !intersects(monitor, Area(r.left, r.top, r.right, r.bottom))
    {
        return None;
    }
    let (_apartment, client) = automation()?;
    let selection = uia::Selection::read(&client, target, monitor)?;
    if Instant::now() >= until {
        return None;
    }
    let bar = Bar::show(
        monitor,
        selection.bounds,
        selection.text.chars().count(),
        target,
        pipe.is_some(),
    )?;
    if hosted {
        unsafe {
            let host = FindWindowW(platform_win::HOST, std::ptr::null());
            if !host.is_null() {
                PostMessageW(
                    host,
                    platform_win::selection::TOOLBAR_READY,
                    bar.0 as usize,
                    0,
                );
            }
        }
    }
    let choice = bar.choose(target, until)?;
    if choice.action == Action::Close || (choice.action == Action::Collect && choice.private) {
        return None;
    }
    let status = if !selection.unchanged(&client, target, monitor) || screen() != Some(monitor) {
        "复核未通过，请重新选择"
    } else if choice.action == Action::Collect {
        if unsafe { IsWindowVisible(bar.0) } == 0
            || !target.accepts(Target::current())
            || Instant::now() >= until
        {
            "目标已变化或超时，未收录"
        } else {
            // Send the original once. An interrupted reply may follow a commit.
            collection_status(pipe.as_mut()?.offer_text(&selection.text))
        }
    } else {
        let text = choice.action.text(&selection.text)?;
        match publish(&bar, target, &text, choice.private, until) {
            Ok(()) if choice.private => "已复制并标记跳过历史",
            Ok(()) => "已复制",
            Err(message) => message,
        }
    };
    bar.feedback(status, target);
    Some(())
}

fn intersects(a: Area, b: Area) -> bool {
    a.0 < b.2 && a.1 < b.3 && b.0 < a.2 && b.1 < a.3
}
fn main() {
    let _ = run();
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
    let command = "--secondary --target-hwnd 17 --target-pid 21 --target-thread 3 --target-focus 4 --target-sequence 5 --target-owner 0 --session-pipe";
    let args = command
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(launch(&args, target), Some(Launch::Session));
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

    let plain = Layout::new(120, false);
    let session = Layout::new(120, true);
    let hit = |layout: Layout, x| layout.hit(layout.px(x), layout.px(20));
    assert_eq!(hit(plain, 260), Some(Action::Close));
    assert_eq!(hit(plain, 290), None);
    assert_eq!(hit(session, 290), Some(Action::Collect));
    assert_eq!(hit(session, 320), Some(Action::Close));
    assert!(session.width() > plain.width());
    let collect = Choice {
        action: Action::Collect,
        private: false,
    };
    let shifted = Choice {
        private: true,
        ..collect
    };
    let release =
        |choice: Choice, private| choice.released(hit(session, 290), private).unwrap().action;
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
