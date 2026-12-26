//! Both cold and warm opens use the display picked at invocation. Refit only
//! when hidden or minimized, outside a GPUI borrow, so DPI messages can re-enter.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::*,
    },
};

pub(super) const DEFAULT: (u16, u16) = (840, 620);

thread_local! {
    static PREFERRED: Cell<(u16, u16)> = const { Cell::new(DEFAULT) };
}

pub(super) fn remember(hwnd: HWND) {
    if let Some(size) = window_frame::logical_client_size(hwnd)
        && size.0 > 0
        && size.1 > 0
    {
        PREFERRED.set(size);
    }
}

fn invocation() -> HMONITOR {
    unsafe {
        let host = FindWindowW(platform_win::HOST, std::ptr::null());
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !host.is_null() {
            let monitor = GetPropW(host, search::PANEL_MONITOR);
            if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
                return monitor;
            }
        }
        // The original monitor may have disappeared while the process started.
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
    }
}

pub(super) fn display(cx: &App) -> Option<Rc<dyn gpui::PlatformDisplay>> {
    let monitor = invocation();
    cx.displays()
        .into_iter()
        .find(|d| u64::from(d.id()) == monitor as u64)
        .or_else(|| home::display(cx))
}

fn layout(work: RECT, dpi: u32, size: (u16, u16)) -> Option<(i32, i32, i32, i32)> {
    let w = work.right.checked_sub(work.left)?;
    let h = work.bottom.checked_sub(work.top)?;
    if w <= 0 || h <= 0 {
        return None;
    }
    let scale = |n: u16| ((u32::from(n) * dpi.clamp(96, 960) + 48) / 96) as i32;
    let width = scale(size.0).min(w);
    let height = scale(size.1).min(h);
    Some((
        work.left + (w - width) / 2,
        work.top + (h - height) / 3,
        width,
        height,
    ))
}

fn correction(work: RECT, actual: RECT, (x, y, w, h): (i32, i32, i32, i32)) -> Option<u32> {
    if (actual.left, actual.top, actual.right, actual.bottom) == (x, y, x + w, y + h) {
        return None;
    }
    // On a smaller, high-DPI display the old GPUI minimum track size can
    // exceed the *whole* work area. Bypass that validation only on this one
    // programmatic correction. A subsequent user resize still has its minimum.
    let too_large = actual.right.saturating_sub(actual.left) > work.right.saturating_sub(work.left)
        || actual.bottom.saturating_sub(actual.top) > work.bottom.saturating_sub(work.top);
    Some(if too_large {
        SWP_NOSENDCHANGING | SWP_NOCOPYBITS
    } else {
        0
    })
}

pub(super) fn fit_on_open(hwnd: HWND) {
    unsafe {
        let minimized = IsIconic(hwnd) != 0;
        if !minimized && IsWindowVisible(hwnd) != 0 {
            return;
        }
        let monitor = invocation();
        // Restoring after the move would reinstate the old monitor's rect.
        if minimized || IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let (mut dpi, mut dy) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        if let Some(rect) = layout(info.rcWork, dpi, PREFERRED.get()) {
            place(hwnd, info.rcWork, rect);
        }
    }
}

fn place(hwnd: HWND, work: RECT, (x, y, w, h): (i32, i32, i32, i32)) {
    unsafe {
        let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags);
        // A WM_DPICHANGED handler can replace our target with the suggested
        // rectangle on a different scale. Correct it at most once.
        let mut actual = RECT::default();
        if GetWindowRect(hwnd, &mut actual) != 0
            && let Some(extra) = correction(work, actual, (x, y, w, h))
        {
            SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags | extra);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_win32_panel_fits_below_gpui_minimum_without_changing_later_resize_rules() {
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::Shell::{
            DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass,
        };
        use windows_sys::core::w;

        // Simulate GPUI's 620 x 420 minimum at 150% without opening the
        // product, enumerating displays, reading the cursor or showing a window.
        unsafe extern "system" fn minimum(
            hwnd: HWND,
            msg: u32,
            w: usize,
            l: isize,
            _: usize,
            _: usize,
        ) -> isize {
            if msg == WM_GETMINMAXINFO && l != 0 {
                unsafe { (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 930, y: 630 } };
                return 0;
            }
            unsafe { DefSubclassProc(hwnd, msg, w, l) }
        }
        let work = RECT {
            left: -700,
            top: 36,
            right: -20,
            bottom: 510,
        };
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_THICKFRAME,
                0,
                0,
                1100,
                900,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!hwnd.is_null());
            let installed = SetWindowSubclass(hwnd, Some(minimum), 1, 0);
            let normal_resize = || {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    -700,
                    36,
                    680,
                    474,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let mut r = RECT::default();
                GetWindowRect(hwnd, &mut r);
                (r.right - r.left, r.bottom - r.top)
            };
            let before = normal_resize();
            place(hwnd, work, layout(work, 144, DEFAULT).unwrap());
            let mut actual = RECT::default();
            GetWindowRect(hwnd, &mut actual);
            let hidden = IsWindowVisible(hwnd) == 0;
            let after = normal_resize();
            RemoveWindowSubclass(hwnd, Some(minimum), 1);
            DestroyWindow(hwnd);
            assert_ne!(installed, 0);
            assert!(hidden);
            assert_eq!(before, (930, 630));
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (-700, 36, -20, 510)
            );
            assert_eq!(after, before);
        }
    }

    #[test]
    fn cold_and_warm_place_the_same_logical_size_on_the_target_display() {
        let main = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1050,
        };
        let left = RECT {
            left: -1600,
            top: -120,
            right: 0,
            bottom: 780,
        };
        assert_eq!(layout(main, 144, DEFAULT), Some((330, 40, 1260, 930)));
        assert_eq!(layout(left, 96, DEFAULT), Some((-1220, -27, 840, 620)));
        assert_eq!(layout(left, 120, (960, 600)), Some((-1400, -70, 1200, 750)));
    }

    #[test]
    fn oversized_minimum_is_relaxed_for_one_correction_only() {
        let work = RECT {
            left: -700,
            top: 36,
            right: -20,
            bottom: 510,
        };
        let target = layout(work, 144, DEFAULT).unwrap();
        let too_large = RECT {
            right: 230,
            bottom: 666,
            ..work
        };
        assert_eq!(
            correction(work, too_large, target),
            Some(SWP_NOSENDCHANGING | SWP_NOCOPYBITS)
        );
        assert_eq!(correction(work, work, target), None);
        let shifted = RECT {
            left: 0,
            top: 0,
            right: 680,
            bottom: 474,
        };
        assert_eq!(correction(work, shifted, target), Some(0));
    }

    #[test]
    fn small_screen_clips_without_mutating_preferred_size() {
        let tiny = RECT {
            left: -700,
            top: 36,
            right: -20,
            bottom: 510,
        };
        assert_eq!(layout(tiny, 144, DEFAULT), Some((-700, 36, 680, 474)));
        assert_eq!(layout(RECT::default(), 96, DEFAULT), None);
        assert_eq!(PREFERRED.get(), DEFAULT);
    }
}
