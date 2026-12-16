//! Screen coordinates and DIB dimensions stay in physical pixels. No resampling.
use super::*;
use windows_sys::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetThreadDpiAwarenessContext,
};

pub(super) fn current(hwnd: HWND) -> Option<(Area, bool)> {
    CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| (c.screen, c.pinned)))
}

fn inside(a: Area, screen: RECT) -> bool {
    a.x >= screen.left
        && a.y >= screen.top
        && a.x.checked_add(a.w).is_some_and(|r| r <= screen.right)
        && a.y.checked_add(a.h).is_some_and(|b| b <= screen.bottom)
}

pub(super) fn on_secondary(a: Area) -> bool {
    let physical = unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ) != 0
    };
    physical && secondary().is_some_and(|screen| inside(a, screen))
}

pub(super) fn ready(hwnd: HWND, requested: Area) -> bool {
    let mut actual = RECT::default();
    let success = unsafe { GetWindowRect(hwnd, &mut actual) != 0 };
    success
        && actual.left == requested.x
        && actual.top == requested.y
        && actual.right.checked_sub(actual.left) == Some(requested.w)
        && actual.bottom.checked_sub(actual.top) == Some(requested.h)
        && on_secondary(requested)
}

fn quiet(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 }
}

pub(super) fn drag(hwnd: HWND, (x, y): Pt) {
    let mut point = POINT { x, y };
    unsafe {
        if quiet(hwnd) || ClientToScreen(hwnd, &mut point) == 0 {
            return;
        }
        // WM_NCLBUTTONDOWN uses signed screen coordinates, including negative origins.
        let (Ok(x), Ok(y)) = (i16::try_from(point.x), i16::try_from(point.y)) else {
            return;
        };
        let packed = x as u16 as isize | ((y as u16 as isize) << 16);
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, packed);
    }
}

// Only a finished interactive pin can survive a monitor or DPI change. While
// dragging, keep the suggested origin so the pin can straddle two monitors.
fn relocate(
    a: Area,
    pinned: bool,
    probe: bool,
    suggested: Option<RECT>,
    monitor: Option<RECT>,
) -> Option<Area> {
    if !pinned || probe {
        return None;
    }
    if let Some(r) = suggested {
        return Some(Area {
            x: r.left,
            y: r.top,
            ..a
        });
    }
    let r = monitor?;
    if r.right <= r.left || r.bottom <= r.top {
        return None;
    }
    // The new monitor can be smaller than the DIB. Keep the leading edge
    // accessible and preserve all pixels, including those currently offscreen.
    Some(Area {
        x: a.x.clamp(r.left, r.right.saturating_sub(a.w).max(r.left)),
        y: a.y.clamp(r.top, r.bottom.saturating_sub(a.h).max(r.top)),
        ..a
    })
}

pub(super) fn display_changed(hwnd: HWND, a: Area, pinned: bool, suggested: Option<RECT>) {
    unsafe {
        let probe = quiet(hwnd);
        let monitor = if pinned && !probe && suggested.is_none() {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            let nearest = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            (GetMonitorInfoW(nearest, &mut info) != 0).then_some(info.rcMonitor)
        } else {
            None
        };
        if let Some(next) = relocate(a, pinned, probe, suggested, monitor)
            && SetWindowPos(
                hwnd,
                null_mut(),
                next.x,
                next.y,
                next.w,
                next.h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) != 0
        {
            InvalidateRect(hwnd, null_mut(), 0);
            return;
        }
        // A posted close would leave queued Enter/Ctrl+C targeting stale pixels.
        DestroyWindow(hwnd);
    }
}

fn lock_pixels(a: Area, pinned: bool, pos: &mut WINDOWPOS) -> Area {
    if pos.flags & SWP_NOSIZE == 0 {
        pos.cx = a.w;
        pos.cy = a.h;
    }
    if !pinned && pos.flags & SWP_NOMOVE == 0 {
        pos.x = a.x;
        pos.y = a.y;
    }
    if pos.flags & SWP_NOMOVE == 0 {
        Area {
            x: pos.x,
            y: pos.y,
            ..a
        }
    } else {
        a
    }
}

pub(super) fn constrain(hwnd: HWND, a: Area, pinned: bool, pos: &mut WINDOWPOS) {
    let proposed = lock_pixels(a, pinned, pos);
    if pos.flags & SWP_HIDEWINDOW != 0 || (pinned && !quiet(hwnd)) {
        return;
    }
    if !on_secondary(proposed) {
        // Fail closed without destroying a window in the middle of SetWindowPos.
        pos.flags = (pos.flags & !SWP_SHOWWINDOW) | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW;
        CANVASES.with_borrow_mut(|all| all.remove(&hwnd));
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[test]
fn pin_display_transition() {
    let pin = Area {
        x: -620,
        y: -101,
        w: 401,
        h: 239,
    };
    // The proposed box is larger, but a DPI change may only reposition the pin.
    let scaled = RECT {
        left: -179,
        top: 22,
        right: 463,
        bottom: 404,
    };
    let moved = relocate(pin, true, false, Some(scaled), None).unwrap();
    assert_eq!(
        moved,
        Area {
            x: -179,
            y: 22,
            ..pin
        }
    );
    let mut pos = WINDOWPOS {
        x: scaled.left,
        y: scaled.top,
        cx: 642,
        cy: 382,
        ..Default::default()
    };
    assert_eq!(lock_pixels(pin, true, &mut pos), moved);
    assert_eq!((pos.cx, pos.cy), (401, 239));
    assert_eq!(lock_pixels(pin, false, &mut pos), pin);
    assert_eq!((pos.x, pos.y), (-620, -101));
    let remaining = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    assert!(!inside(moved, remaining));
    let restored = relocate(moved, true, false, None, Some(remaining)).unwrap();
    assert_eq!(restored, Area { x: 0, ..moved });
    assert!(inside(restored, remaining));
    let smaller = RECT {
        left: -300,
        top: -200,
        right: 0,
        bottom: 0,
    };
    assert_eq!(
        relocate(pin, true, false, None, Some(smaller)),
        Some(Area {
            x: -300,
            y: -200,
            ..pin
        })
    );
    assert_eq!(relocate(pin, false, false, Some(scaled), None), None);
    assert_eq!(relocate(pin, true, true, None, Some(remaining)), None);
    assert_eq!(relocate(pin, true, false, None, None), None);
    assert!(!inside(
        Area {
            x: i32::MAX,
            ..restored
        },
        remaining
    ));
}
