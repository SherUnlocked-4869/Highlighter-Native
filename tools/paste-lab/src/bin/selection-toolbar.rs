//! Explicit, short-lived selection tool. No hooks, export, input injection or
//! clipboard reads. UI Automation failures are deliberately silent and local.
#![windows_subsystem = "windows"]

#[path = "selection-toolbar/bar.rs"]
mod bar;
#[path = "selection-toolbar/model.rs"]
mod model;
#[path = "selection-toolbar/uia.rs"]
mod uia;
use bar::{Bar, screen};
use model::{Area, Target};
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
        let result = if IsWindowVisible(bar.0) == 0 || !target.accepts(Target::current()) {
            Err("目标或剪贴板已变化，已取消")
        } else if Instant::now() >= until {
            Err("复制超时，请重新选择")
        } else if EmptyClipboard() == 0 {
            Err("无法清空剪贴板")
        } else {
            policy.publish(bar.0, || {
                transferred = !SetClipboardData(CF_UNICODETEXT, h).is_null();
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
    platform_win::initialize().ok()?;
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let target = Target::current()?;
    if !matches_target(&args, target) {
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
    )?;
    let choice = bar.choose(target, until)?;
    let text = choice.action.text(&selection.text)?;
    let status = if !selection.unchanged(&client, target, monitor) || screen() != Some(monitor) {
        "复核未通过，请重新选择"
    } else {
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
