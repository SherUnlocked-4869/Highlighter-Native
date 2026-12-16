//! Explicitly opted-in desktop test. Only the two HWNDs created below are
//! passed to UIA. No foreground query, global input, clipboard or publish path.
use super::{Area, Span, Target, confirmed, safe_native};
use crate::{Bar, automation, screen};
use std::{
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND as WindowHandle, Graphics::Dwm::DwmFlush};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::UpdateWindow,
        UI::{
            Controls::EM_SETSEL, Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::*,
        },
    },
    core::w,
};

struct Panel(HWND);
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.0, 1);
            DestroyWindow(self.0);
        }
    }
}

fn bounds(window: HWND) -> Area {
    let mut r = RECT::default();
    assert_ne!(unsafe { GetWindowRect(window, &mut r) }, 0);
    Area(r.left, r.top, r.right, r.bottom)
}

fn inspect_owned(target: Target, masked: usize, monitor: Area) -> (Area, usize) {
    let (_apartment, client) = automation().expect("UI Automation client");
    let edit = target.focus as HWND;
    let password = masked as HWND;
    unsafe {
        for handle in [edit, password] {
            let mut pid = 0;
            assert_eq!(GetWindowThreadProcessId(handle, &mut pid), target.thread);
            assert_eq!(pid, std::process::id());
            assert_eq!(GetParent(handle) as usize, target.window);
        }
        let protected = client.ElementFromHandle(WindowHandle(password)).unwrap();
        assert!(!safe_native(password, target));
        assert!(confirmed(&protected, target).is_none());
        eprintln!("password rejected before selection");

        assert!(safe_native(edit, target));
        let element = client.ElementFromHandle(WindowHandle(edit)).unwrap();
        confirmed(&element, target).expect("explicit IsPassword=false and enabled visible EDIT");
        let (first, start) = Span::inspect(&client, &element, target, monitor)
            .expect("GetSelection and bounded rectangles");
        assert!(bounds(edit).contains(start));
        assert!(first.text().as_deref() == Some("ALPHA"));
        eprintln!("single range with {} visible rectangles", first.lines.len());

        // Equal words in one control. Text equality alone cannot catch this move.
        SendMessageW(edit, EM_SETSEL, 8, 13);
        let (second, end) =
            Span::inspect(&client, &element, target, monitor).expect("moved selection");
        assert!(bounds(edit).contains(end) && start != end);
        assert!(!first.matches(&second));
        let text = second.text().expect("synthetic text");
        assert!(text == "ALPHA");
        eprintln!("same text at a new position rejected");
        (end, text.chars().count())
    }
}

#[test]
#[ignore = "visible secondary monitor and explicit disposable EDIT fixture only"]
fn toolbar_owned_edit_uia() {
    platform_win::initialize().unwrap();
    let monitor = screen().expect("secondary monitor required");
    let x = monitor.0 + (monitor.2 - monitor.0 - 380) / 2;
    let y = monitor.1 + (monitor.3 - monitor.1 - 112) / 2;
    assert!(monitor.contains(Area(x, y, x + 380, y + 112)));
    unsafe {
        assert!(GetActiveWindow().is_null());
        let panel = Panel(CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            x,
            y,
            380,
            112,
            null_mut(),
            null_mut(),
            null_mut(),
            std::ptr::null(),
        ));
        assert!(!panel.0.is_null());
        assert_ne!(SetLayeredWindowAttributes(panel.0, 0, 255, LWA_ALPHA), 0);
        let field = |top, style| {
            let hwnd = CreateWindowExW(
                0,
                w!("EDIT"),
                w!("ALPHA / ALPHA"),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_NOHIDESEL as u32 | style,
                12,
                top,
                356,
                32,
                panel.0,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            hwnd
        };
        let edit = field(12, 0);
        let password = field(60, ES_PASSWORD as u32) as usize;
        let target = Target {
            window: panel.0 as usize,
            pid: std::process::id(),
            thread: GetWindowThreadProcessId(panel.0, null_mut()),
            focus: edit as usize,
            sequence: 0,
            owner: 0,
        };
        assert!(screen() == Some(monitor) && monitor.contains(bounds(panel.0)));
        assert_ne!(SetTimer(panel.0, 1, 10, None), 0);
        ShowWindow(panel.0, SW_SHOWNOACTIVATE);
        SendMessageW(edit, EM_SETSEL, 0, 5);
        UpdateWindow(panel.0);
        assert_ne!(IsWindowVisible(edit), 0);
        assert!(GetActiveWindow().is_null());

        // The MTA reader owns no windows. Pump this thread for the EDIT proxy.
        let until = Instant::now() + Duration::from_secs(8);
        let reader = thread::spawn(move || inspect_owned(target, password, monitor));
        while !reader.is_finished() {
            assert!(Instant::now() < until, "UIA worker timeout");
            let mut msg = MSG::default();
            assert!(GetMessageW(&mut msg, null_mut(), 0, 0) > 0);
            DispatchMessageW(&msg);
        }
        let (selection, count) = reader.join().unwrap();
        let bar = Bar::show_owned(monitor, selection, count).expect("secondary toolbar");
        DwmFlush().unwrap();
        let area = bounds(bar.0);
        assert!(monitor.contains(area) && !crate::intersects(area, selection));
        assert_ne!(IsWindowVisible(bar.0), 0);
        assert_ne!(
            GetWindowLongW(bar.0, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
            0
        );
        assert!(GetActiveWindow().is_null());
        eprintln!(
            "toolbar {}x{}, non-activating and clear of selection",
            area.2 - area.0,
            area.3 - area.1
        );
    }
}
