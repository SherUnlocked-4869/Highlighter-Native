//! Window bounds stay in physical pixels across DPI changes, even on a zoomed pin.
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

fn physical() -> bool {
    unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ) != 0
    }
}

pub(super) fn on_secondary(a: Area) -> bool {
    physical() && secondary().is_some_and(|screen| inside(a, screen))
}

pub(super) fn monitor(point: Option<POINT>) -> Option<RECT> {
    let mut p = POINT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if let Some(point) = point {
            p = point;
        } else {
            GetCursorPos(&mut p);
        }
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcMonitor)
    }
}

pub(super) fn on_display(a: Area) -> bool {
    physical() && monitor(Some(POINT { x: a.x, y: a.y })).is_some_and(|screen| inside(a, screen))
}

// A crop or pin only has to fit. A fresh mask must still match the whole
// monitor used by BitBlt, including its origin on a mixed-DPI desktop.
pub(super) fn full_display(a: Area) -> bool {
    physical()
        && monitor(Some(POINT { x: a.x, y: a.y })).is_some_and(|r| {
            r.left == a.x
                && r.top == a.y
                && r.right.checked_sub(r.left) == Some(a.w)
                && r.bottom.checked_sub(r.top) == Some(a.h)
        })
}

pub(super) fn covers_display(hwnd: HWND, a: Area) -> bool {
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        IsWindowVisible(hwnd) != 0
            && GetClientRect(hwnd, &mut client) != 0
            && ClientToScreen(hwnd, &mut origin) != 0
            && (origin.x, origin.y) == (a.x, a.y)
            && (client.right, client.bottom) == (a.w, a.h)
            && full_display(a)
    }
}

fn allowed(hwnd: HWND, a: Area) -> bool {
    if quiet(hwnd) {
        on_secondary(a)
    } else {
        on_display(a)
    }
}

pub(super) fn ready(hwnd: HWND, requested: Area) -> bool {
    let mut actual = RECT::default();
    let success = unsafe { GetWindowRect(hwnd, &mut actual) != 0 };
    success
        && actual.left == requested.x
        && actual.top == requested.y
        && actual.right.checked_sub(actual.left) == Some(requested.w)
        && actual.bottom.checked_sub(actual.top) == Some(requested.h)
        && (allowed(hwnd, requested)
            // Card padding or shadow may legitimately extend past the
            // monitor. Moving the content to fit would shift the selection.
            || (!quiet(hwnd) && physical()
                && CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.pinned && c.premultiplied))
                && pin_target(requested) == Some(requested)))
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
        let (Ok(sx), Ok(sy)) = (i16::try_from(point.x), i16::try_from(point.y)) else {
            return;
        };
        let _link = pin::group::link(hwnd);
        if !pin::begin(hwnd, (x, y), pin::Gesture::Move) {
            return;
        }
        let packed = sx as u16 as isize | ((sy as u16 as isize) << 16);
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, packed);
        // The native move runs a nested message loop. It may even have
        // closed the original pin by the time it returns.
        update(hwnd, |c| {
            if c.editor.pin_gesture == Some(pin::Gesture::Move) {
                c.editor.pin_gesture = None;
            }
        });
    }
}

// Detached editors handle reflow before this fallback. While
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
    // The new monitor can be smaller than the pin. Keep the leading edge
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
            pin::shape(hwnd);
            InvalidateRect(hwnd, null_mut(), 0);
            return;
        }
        // A detached pin can keep its pixels if relocation fails. A stale
        // desktop mask must still close before any queued Enter or Ctrl+C.
        if !pinned || !ocr::protect_proof(hwnd) {
            DestroyWindow(hwnd);
        }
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

// Retain a draggable patch in a real work area, not merely somewhere inside
// the virtual desktop's bounding rectangle. Small pins can still straddle a seam.
pub(super) fn reachable(a: Area, work: RECT) -> Option<Area> {
    let axis = |start: i32, length: i32, near: i32, far: i32| {
        if near >= far || length <= 0 {
            return None;
        }
        let grip = (length / 2).clamp(1, 24).min(far.saturating_sub(near));
        Some(start.clamp((near + grip).saturating_sub(length), far - grip))
    };
    Some(Area {
        x: axis(a.x, a.w, work.left, work.right)?,
        y: axis(a.y, a.h, work.top, work.bottom)?,
        ..a
    })
}

pub(super) fn pin_target(a: Area) -> Option<Area> {
    // The DPI suggestion can be much larger than the current view.
    // Choose a monitor using the actual physical extent after lock_pixels.
    let r = RECT {
        left: a.x,
        top: a.y,
        right: a.x.checked_add(a.w)?,
        bottom: a.y.checked_add(a.h)?,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let nearest = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(nearest, &mut info) == 0 {
            return None;
        }
    }
    reachable(a, info.rcWork)
}

pub(super) fn constrain(hwnd: HWND, a: Area, pinned: bool, pos: &mut WINDOWPOS) {
    let proposed = lock_pixels(a, pinned, pos);
    if pos.flags & SWP_HIDEWINDOW != 0 {
        return;
    }
    if pinned && !quiet(hwnd) {
        // Initial placement already matches the crop exactly. Leave it alone,
        // including selections over the taskbar, and only bound actual moves.
        if proposed != a {
            if let Some(target) = pin_target(proposed) {
                let target = pin::group::constrain(hwnd, target);
                pos.x = target.x;
                pos.y = target.y;
            } else {
                pos.flags |= SWP_NOMOVE;
            }
        }
        return;
    }
    if !allowed(hwnd, proposed) {
        if !pinned && reannotate::reflow::constrain(hwnd) {
            pos.flags |= SWP_NOMOVE | SWP_NOSIZE;
            return;
        }
        // Fail closed without destroying a window in the middle of SetWindowPos.
        pos.flags = (pos.flags & !SWP_SHOWWINDOW) | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW;
        reannotate::detach(hwnd);
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[test]
fn interaction_a_pin_movement() {
    let work = RECT {
        left: -1920,
        top: -1080,
        right: 0,
        bottom: -40,
    };
    let pin = Area {
        x: -40,
        y: -160,
        w: 180,
        h: 100,
    };
    assert_eq!(reachable(pin, work), Some(pin));
    let mut proposed = WINDOWPOS {
        x: -2400,
        y: 200,
        cx: 360,
        cy: 200,
        ..Default::default()
    };
    let moved = lock_pixels(pin, true, &mut proposed);
    assert_eq!((proposed.cx, proposed.cy), (180, 100));
    assert_eq!(
        reachable(moved, work),
        Some(Area {
            x: -2076,
            y: -64,
            ..pin
        })
    );
    let tiny = Area {
        x: -4,
        y: -44,
        w: 8,
        h: 8,
    };
    assert_eq!(reachable(tiny, work), Some(tiny));
    assert!(reachable(pin, RECT::default()).is_none());

    let mut editor = Editor::default();
    editor.pin_gesture = Some(pin::Gesture::Pass);
    assert!(editor.busy());
    cancel_intent(&mut editor, WM_KILLFOCUS);
    assert!(editor.pin_gesture.is_none() && !editor.busy());
    editor.pin_gesture = Some(pin::Gesture::Move);
    cancel_intent(&mut editor, WM_CAPTURECHANGED);
    assert!(editor.busy(), "native move loop has not returned yet");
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
