//! Both cold and warm opens use the invocation display's last position.
//! Refit outside a GPUI borrow so DPI messages can re-enter.
use super::*;
use std::cell::RefCell;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::*,
    },
};

thread_local! {
    static PREFERRED: RefCell<PanelPlacement> = RefCell::new(PanelPlacement::load());
}

pub(super) fn preferred_size() -> (u16, u16) {
    PREFERRED.with_borrow(PanelPlacement::size)
}

struct Screen {
    name: String,
    work: RECT,
    dpi: u32,
}

impl Screen {
    fn read(monitor: HMONITOR) -> Option<Self> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let (mut dpi, mut dy) = (96, 96);
        unsafe {
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) == 0 {
                return None;
            }
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        }
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        Some(Self {
            name: String::from_utf16_lossy(&info.szDevice[..end]),
            work: info.monitorInfo.rcWork,
            dpi: dpi.clamp(96, 960),
        })
    }

    fn target(&self, panel: &PanelPlacement) -> Option<(i32, i32, i32, i32)> {
        layout(self.work, self.dpi, panel.size(), panel.offset(&self.name))
    }

    fn record(&self, panel: &mut PanelPlacement, rect: RECT, resized: bool) -> bool {
        let Some((x, y, _, _)) = self.target(panel) else {
            return false;
        };
        let logical = |pixels: i32| f64::from(pixels) * 96. / f64::from(self.dpi);
        // SetWindowPos uses the outer rectangle. Only an interactive resize
        // may replace the preferred size, never a temporary small-screen fit.
        let size_changed = resized
            && panel.set_size((
                logical(rect.right.saturating_sub(rect.left)).round() as u16,
                logical(rect.bottom.saturating_sub(rect.top)).round() as u16,
            ));
        // Don't turn an automatic clamp or DPI conversion into a new preference.
        if (x, y) == (rect.left, rect.top) && !size_changed {
            return false;
        }
        let offset = |p: i32, start: i32| logical(p.saturating_sub(start)).clamp(0., 65535.);
        panel.set_offset(
            &self.name,
            (
                offset(rect.left, self.work.left),
                offset(rect.top, self.work.top),
            ),
        );
        true
    }
}

fn remember(hwnd: HWND, resized: bool) {
    let mut rect = RECT::default();
    let monitor = unsafe {
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || IsZoomed(hwnd) != 0
            || GetWindowRect(hwnd, &mut rect) == 0
        {
            return;
        }
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    };
    let Some(screen) = Screen::read(monitor) else {
        return;
    };
    PREFERRED.with_borrow_mut(|panel| {
        screen.record(panel, rect, resized);
        panel.flush();
    });
}

pub(super) fn remember_resize(hwnd: HWND) {
    remember(hwnd, true);
}

pub(super) fn remember_position(hwnd: HWND) {
    remember(hwnd, false);
}

pub(super) fn hide(hwnd: HWND) -> bool {
    remember_position(hwnd);
    unsafe { ShowWindow(hwnd, SW_HIDE) != 0 && IsWindowVisible(hwnd) == 0 }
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

fn layout(
    work: RECT,
    dpi: u32,
    size: (u16, u16),
    offset: Option<(f64, f64)>,
) -> Option<(i32, i32, i32, i32)> {
    let w = work.right.checked_sub(work.left)?;
    let h = work.bottom.checked_sub(work.top)?;
    if w <= 0 || h <= 0 {
        return None;
    }
    let scale = |n: f64| (n * f64::from(dpi) / 96.).round() as i32;
    let width = scale(size.0.into()).min(w);
    let height = scale(size.1.into()).min(h);
    let (dx, dy) = match offset {
        Some((x, y)) => (scale(x).clamp(0, w - width), scale(y).clamp(0, h - height)),
        None => ((w - width) / 2, (h - height) / 3),
    };
    Some((work.left + dx, work.top + dy, width, height))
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
        if let Some(screen) = Screen::read(monitor) {
            let target = PREFERRED.with_borrow(|panel| screen.target(panel));
            if let Some(rect) = target {
                place(hwnd, screen.work, rect);
            }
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

    const DEFAULT: (u16, u16) = PanelPlacement::DEFAULT;

    fn screen(name: &str, dpi: u32, [left, top, right, bottom]: [i32; 4]) -> Screen {
        Screen {
            name: name.into(),
            dpi,
            work: RECT {
                left,
                top,
                right,
                bottom,
            },
        }
    }

    fn rect((left, top, w, h): (i32, i32, i32, i32)) -> RECT {
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }

    #[test]
    fn move_without_resize_restores_the_last_pixel_on_each_invocation_display() {
        let main = screen("A", 144, [0, 0, 1920, 1050]);
        let left = screen("B", 96, [-1600, -120, 0, 780]);
        let mut panel = PanelPlacement::default();
        let moved = (101, 53, 1260, 930);
        assert!(main.record(&mut panel, rect(moved), false));
        assert_eq!(main.target(&panel), Some(moved));
        assert!(!main.record(&mut panel, rect(moved), false));
        assert_eq!(left.target(&panel), Some((-1220, -27, 840, 620)));
        let other = (-1578, -100, 840, 620);
        assert!(left.record(&mut panel, rect(other), false));
        assert_eq!(left.target(&panel), Some(other));
        assert_eq!(main.target(&panel), Some(moved));
        let later = (568, 94, 1260, 930);
        assert!(main.record(&mut panel, rect(later), false));
        assert_eq!(main.target(&panel), Some(later));
        assert_eq!(panel.size(), DEFAULT);
    }

    #[test]
    fn dpi_and_work_area_changes_preserve_the_offset_and_user_size() {
        let original = screen("A", 120, [-2000, 40, 0, 1240]);
        let mut panel = PanelPlacement::default();
        let resized = (-1750, 190, 1200, 750);
        assert!(original.record(&mut panel, rect(resized), true));
        assert_eq!(panel.size(), (960, 600));
        assert_eq!(original.target(&panel), Some(resized));
        let shifted = screen("A", 144, [80, -40, 2000, 1160]);
        assert_eq!(shifted.target(&panel), Some((380, 140, 1440, 900)));
        let small = screen("A", 144, [80, -40, 1580, 910]);
        let clamped = (140, 10, 1440, 900);
        assert_eq!(small.target(&panel), Some(clamped));
        assert!(!small.record(&mut panel, rect(clamped), false));
        assert_eq!(original.target(&panel), Some(resized));
    }

    #[test]
    fn offscreen_drag_restores_whole_window_inside_the_work_area() {
        let main = screen("A", 96, [40, 10, 1640, 1010]);
        let mut panel = PanelPlacement::default();
        assert!(main.record(&mut panel, rect((-100, 800, 840, 620)), false));
        assert_eq!(main.target(&panel), Some((40, 390, 840, 620)));
    }

    fn hidden_window() -> HWND {
        use std::ptr::null_mut;
        use windows_sys::core::w;
        let hwnd = unsafe {
            CreateWindowExW(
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
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }

    #[test]
    fn hidden_win32_window_returns_to_the_recorded_outer_rect_after_only_a_move() {
        let screen = screen("A", 144, [-1920, 40, 0, 1090]);
        let mut panel = PanelPlacement::default();
        let hwnd = hidden_window();
        let initial = screen.target(&panel).unwrap();
        let mut before = RECT::default();
        let mut after = RECT::default();
        unsafe {
            place(hwnd, screen.work, initial);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                -1819,
                93,
                0,
                0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            GetWindowRect(hwnd, &mut before);
            screen.record(&mut panel, before, false);
            place(hwnd, screen.work, initial);
            place(hwnd, screen.work, screen.target(&panel).unwrap());
            GetWindowRect(hwnd, &mut after);
            let hidden = IsWindowVisible(hwnd) == 0;
            DestroyWindow(hwnd);
            assert!(hidden);
        }
        assert_eq!((before.left, before.top), (-1819, 93));
        assert_eq!(correction(screen.work, after, (-1819, 93, 1260, 930)), None);
    }

    #[test]
    fn hidden_win32_panel_fits_below_gpui_minimum_without_changing_later_resize_rules() {
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::Shell::{
            DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass,
        };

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
            let hwnd = hidden_window();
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
            place(hwnd, work, layout(work, 144, DEFAULT, None).unwrap());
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
        assert_eq!(layout(main, 144, DEFAULT, None), Some((330, 40, 1260, 930)));
        assert_eq!(
            layout(left, 96, DEFAULT, None),
            Some((-1220, -27, 840, 620))
        );
        assert_eq!(
            layout(left, 120, (960, 600), None),
            Some((-1400, -70, 1200, 750))
        );
    }

    #[test]
    fn oversized_minimum_is_relaxed_for_one_correction_only() {
        let work = RECT {
            left: -700,
            top: 36,
            right: -20,
            bottom: 510,
        };
        let target = layout(work, 144, DEFAULT, None).unwrap();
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
        let screen = Screen {
            name: "small".into(),
            work: tiny,
            dpi: 144,
        };
        let mut panel = PanelPlacement::default();
        assert_eq!(screen.target(&panel), Some((-700, 36, 680, 474)));
        assert!(!screen.record(&mut panel, tiny, false));
        assert_eq!(layout(RECT::default(), 96, DEFAULT, None), None);
        assert_eq!(panel.size(), DEFAULT);
    }
}
