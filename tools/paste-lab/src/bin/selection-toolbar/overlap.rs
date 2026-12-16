//! A synthetic, display-only instance. It never enters the selection or
//! clipboard paths, even if a mouse message arrives during measurement.
use super::{Area, Bar, draw, screen};
use std::{
    cell::Cell,
    io::{self, Write},
    thread,
    time::Instant,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::*,
    },
};

thread_local! {
    static FIRST_GDI: Cell<Option<Instant>> = const { Cell::new(None) };
}

unsafe extern "system" fn display_only(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                if draw(hwnd)
                    && FIRST_GDI.get().is_none()
                    && IsWindowVisible(hwnd) != 0
                    && GdiFlush() != 0
                {
                    FIRST_GDI.set(Some(Instant::now()));
                }
                0
            }
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_MOUSEFIRST..=WM_MOUSELAST | WM_MOUSELEAVE => 0,
            WM_CLOSE | WM_CANCELMODE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE
            | WM_MOUSEACTIVATE | WM_ERASEBKGND => super::proc(hwnd, msg, wp, lp),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn work_area(monitor: Area) -> Option<Area> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let point = POINT {
            x: monitor.0,
            y: monitor.1,
        };
        let handle = MonitorFromPoint(point, MONITOR_DEFAULTTONULL);
        if handle.is_null()
            || GetMonitorInfoW(handle, &mut info) == 0
            || info.dwFlags & MONITORINFOF_PRIMARY != 0
        {
            return None;
        }
    }
    let w = info.rcWork;
    let area = Area(w.left, w.top, w.right, w.bottom);
    monitor.contains(area).then_some(area)
}

pub(crate) fn run(until: Instant) -> Option<()> {
    // This standalone process must also expire if DWM or the host pipe stalls.
    let _watchdog = thread::Builder::new()
        .name("overlap-bar-deadline".into())
        .spawn(move || {
            thread::sleep(until.saturating_duration_since(Instant::now()));
            std::process::exit(124);
        })
        .ok()?;
    platform_win::initialize().ok()?;
    let monitor = screen()?;
    let work = work_area(monitor)?;
    let anchor = Area(work.2 - 96, work.3 - 24, work.2 - 16, work.3 - 8);
    if !work.contains(anchor) || !unsafe { GetActiveWindow() }.is_null() {
        return None;
    }
    let sample = crate::model::selected(&"副屏合成示例".encode_utf16().collect::<Vec<_>>())?;
    let start = Instant::now();
    let bar = Bar::prepare(
        monitor,
        anchor,
        sample.chars().count(),
        true,
        Some(display_only),
    )?
    .reveal();
    let gdi = FIRST_GDI.get()?.duration_since(start).as_micros();
    unsafe { DwmFlush().ok()? };
    let dwm = start.elapsed().as_micros();
    let mut r = RECT::default();
    unsafe {
        if screen() != Some(monitor)
            || GetWindowRect(bar.0, &mut r) == 0
            || !work.contains(Area(r.left, r.top, r.right, r.bottom))
            || IsWindowVisible(bar.0) == 0
            || GetWindowLongW(bar.0, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0
            || !GetActiveWindow().is_null()
            || Instant::now() >= until
        {
            return None;
        }
    }
    {
        let mut output = io::stdout().lock();
        writeln!(output, "bar-ready {} {gdi} {dwm}", bar.0 as usize).ok()?;
        output.flush().ok()?;
    }
    // Bar::prepare installed an 80 ms timer. Do not use the interactive
    // pump here, since it checks global key state.
    unsafe {
        while Instant::now() < until && IsWindowVisible(bar.0) != 0 {
            let mut msg = MSG::default();
            if GetMessageW(&mut msg, bar.0, 0, 0) <= 0 {
                break;
            }
            DispatchMessageW(&msg);
        }
    }
    Some(())
}
