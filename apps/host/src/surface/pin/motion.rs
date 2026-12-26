//! Local movement for ordinary pins. Window position is independent of the
//! original capture coordinates and of the source-pixel selection.
use super::*;
use std::cell::Cell;

thread_local! {
    static MOVING: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub(in crate::surface) fn active(hwnd: HWND) -> bool {
    MOVING.get() == hwnd
}

pub(super) fn ordinary(c: &Canvas) -> bool {
    c.pinned
        && c.pass.interactive()
        && c.editor.pin.id != 0
        && c.editor.pin.long.is_none()
        && !c.editor.pin.batch_hidden
        && c.editor.reedit.is_none()
        && !c.editor.recognition.occupies_pin()
        && !c.editor.composing
        && !c.editor.busy()
}

fn shifted(area: Area, key: u16, shift: bool) -> Option<Area> {
    let step = if shift { 10 } else { 1 };
    let (dx, dy) = match key {
        VK_LEFT => (-step, 0),
        VK_RIGHT => (step, 0),
        VK_UP => (0, -step),
        VK_DOWN => (0, step),
        _ => return None,
    };
    Some(Area {
        x: area.x.checked_add(dx)?,
        y: area.y.checked_add(dy)?,
        ..area
    })
}

pub(super) fn move_to(hwnd: HWND, id: u64, target: Area) -> bool {
    if interactive_id(hwnd) != Some(id) {
        return false;
    }
    // WM_WINDOWPOSCHANGING applies the same reachable work-area constraint
    // as dragging. WM_WINDOWPOSCHANGED publishes the actual physical origin.
    // A keyboard step can synchronously move followers before User32
    // returns from positioning the leader. Keep the outer DPI guard.
    let outer = MOVING.replace(hwnd);
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            target.x,
            target.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        ) != 0
    };
    MOVING.set(outer);
    ok
}

pub(in crate::surface) fn nudge(hwnd: HWND, key: u16) -> bool {
    let Some((id, area)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd).filter(|c| ordinary(c))?;
        Some((c.editor.pin.id, c.screen))
    }) else {
        return false;
    };
    let shift = unsafe {
        if !MOVING.get().is_null()
            || !focused(hwnd)
            || !GetCapture().is_null()
            || [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(|k| GetKeyState(k.into()) < 0)
            || live::pointer_zoom(hwnd)
            || session::hidden(hwnd)
            || zoom::sizing(hwnd)
        {
            return false;
        }
        GetKeyState(VK_SHIFT.into()) < 0
    };
    let Some(target) = shifted(area, key, shift) else {
        return false;
    };
    session::changed(hwnd);
    let _link = group::link(hwnd);
    move_to(hwnd, id, target);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_and_ten_pixel_steps_cross_zero_without_changing_zoom_or_size() {
        let a = Area {
            x: -1,
            y: -6,
            w: 256,
            h: 116,
        };
        assert_eq!(shifted(a, VK_RIGHT, false), Some(Area { x: 0, ..a }));
        assert_eq!(shifted(a, VK_DOWN, true), Some(Area { y: 4, ..a }));
        let mut b = a;
        for _ in 0..25 {
            b = shifted(b, VK_LEFT, true).unwrap();
            b = shifted(b, VK_UP, false).unwrap();
        }
        assert_eq!(
            b,
            Area {
                x: -251,
                y: -31,
                ..a
            }
        );
        assert!(shifted(a, VK_F7, true).is_none());
        assert!(shifted(Area { x: i32::MAX, ..a }, VK_RIGHT, false).is_none());
    }

    #[test]
    fn keyboard_motion_excludes_noninteractive_hidden_and_busy_surfaces() {
        let screen = Area {
            x: 0,
            y: 0,
            w: 96,
            h: 72,
        };
        let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
        assert!(!ordinary(&c));
        c.pinned = true;
        c.editor.pin.id = 1;
        assert!(ordinary(&c));
        for mode in [Mode::Through, Mode::Changing] {
            c.pass = mode;
            assert!(!ordinary(&c));
        }
        c.pass = Mode::Interactive;
        c.editor.pin.batch_hidden = true;
        assert!(!ordinary(&c));
        c.editor.pin.batch_hidden = false;
        c.editor.composing = true;
        assert!(!ordinary(&c));
        c.editor.composing = false;
        c.editor.pin_gesture = Some(Gesture::Move);
        assert!(!ordinary(&c));
        c.editor.pin_gesture = None;
        assert!(ordinary(&c));
    }
}
