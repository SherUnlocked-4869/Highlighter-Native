//! Persist the client size only when the user finishes resizing. The host
//! chooses the monitor and keeps the position on that monitor between opens.
use super::*;
use gpui::{Pixels, Size};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const MIN: (u16, u16) = (380, 420);
const DEFAULT: (u16, u16) = (404, 500);

fn valid((width, height): (u16, u16)) -> bool {
    (MIN.0..=16384).contains(&width) && (MIN.1..=16384).contains(&height)
}

thread_local! {
    static PREFERRED: Cell<(u16, u16)> = Cell::new(
        prefs::clipboard_panel_size().filter(|&v| valid(v)).unwrap_or(DEFAULT)
    );
}

pub(super) fn opening(area: Bounds<Pixels>) -> (Bounds<Pixels>, Size<Pixels>) {
    let clipped = |(width, height): (u16, u16)| {
        size(
            px(f32::from(width)).min(area.size.width),
            px(f32::from(height)).min(area.size.height),
        )
    };
    let size = clipped(PREFERRED.get());
    let mut origin = area.origin;
    origin.x += (area.size.width - size.width) / 2.;
    origin.y += (area.size.height - size.height) / 3.;
    (Bounds { origin, size }, clipped(MIN))
}

pub(super) fn remember(hwnd: HWND) {
    let mut client = RECT::default();
    unsafe {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 || GetClientRect(hwnd, &mut client) == 0 {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let logical = |n: i32| ((n.saturating_mul(96) + dpi / 2) / dpi).clamp(0, 65535) as u16;
        let value = (logical(client.right), logical(client.bottom));
        if valid(value) && PREFERRED.replace(value) != value {
            prefs::save_clipboard_panel_size(value.0, value.1);
        }
    }
}

pub(super) fn restore(w: &Window, presentation: u64, cx: &mut Context<Panel>) {
    let Some(hwnd) = home::handle(w) else { return };
    // Let the host's asynchronous move and WM_DPICHANGED finish first.
    // SetWindowPos dispatches native resize events synchronously, so release
    // the GPUI entity borrow before fitting the window to the work area.
    let hwnd = hwnd as usize;
    cx.spawn(async move |panel, cx| {
        if panel
            .read_with(cx, |panel, _| {
                !panel.parked && panel.presentation == presentation
            })
            .unwrap_or(false)
        {
            fit(hwnd as HWND);
        }
    })
    .detach();
}

fn fit(hwnd: HWND) {
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        let mut outer = RECT::default();
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || IsZoomed(hwnd) != 0
            || GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
            || GetWindowRect(hwnd, &mut outer) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return;
        }
        let work = monitor.rcWork;
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let scale = |n: u16| (i32::from(n) * dpi + 48) / 96;
        let preferred = PREFERRED.get();
        let width = scale(preferred.0).min(work.right - work.left);
        let height = scale(preferred.1).min(work.bottom - work.top);
        if width <= 0 || height <= 0 {
            return;
        }
        let x = origin.x.clamp(work.left, work.right - width);
        let y = origin.y.clamp(work.top, work.bottom - height);
        if width == client.right && height == client.bottom && origin.x == x && origin.y == y {
            return;
        }
        SetWindowPos(
            hwnd,
            null_mut(),
            outer.left + x - origin.x,
            outer.top + y - origin.y,
            outer.right - outer.left + width - client.right,
            outer.bottom - outer.top + height - client.bottom,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}
