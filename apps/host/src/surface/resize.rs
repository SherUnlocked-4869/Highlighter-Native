//! Handles and previews live in client pixels. Only button-up changes the crop.
use super::*;

const MOVE: Pt = (0, 0);
const HANDLES: [Pt; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

// Prefer the outside of the selection. At a monitor edge shift the affected
// grips inwards, shrinking them only if all three would no longer fit.
fn span(start: i32, length: i32, limit: i32, side: i32) -> (i32, i32) {
    let low = (start - 8).max(0);
    let high = (start + length + 8).min(limit);
    let size = 8.min((high - low) / 3);
    let pos = match side {
        -1 => low,
        1 => high - size,
        _ => (start + (length - size) / 2).clamp(low + size, high - 2 * size),
    };
    (pos, pos + size)
}

fn handle(a: Area, screen: Area, (x, y): Pt) -> RECT {
    let (left, right) = span(a.x, a.w, screen.w, x);
    let (top, bottom) = span(a.y, a.h, screen.h, y);
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn hit(a: Area, screen: Area, (x, y): Pt, ctrl: bool) -> Option<Pt> {
    for side in HANDLES {
        let r = handle(a, screen, side);
        if (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y) {
            return Some(side);
        }
    }
    // The continuous grab strip is outside the crop. A plain stroke may
    // start even at the first/last selected pixel between visible handles.
    let side = |p, start, len| {
        if p < start {
            -1
        } else if p >= start + len {
            1
        } else {
            0
        }
    };
    let direction = (side(x, a.x, a.w), side(y, a.y, a.h));
    if direction == MOVE {
        return ctrl.then_some(MOVE);
    }
    ((a.x - 4..a.x + a.w + 4).contains(&x) && (a.y - 4..a.y + a.h + 4).contains(&y))
        .then_some(direction)
}

pub(super) struct Drag {
    side: Pt,
    press: Pt,
    preview: Area,
}

impl Drag {
    fn target(&self, a: Area, screen: Area, p: Pt) -> Area {
        // Always measure from the press. No jump from grabbing the outer
        // handle, no accumulated rounding or drift when reversing direction.
        let axis = |start: i32, length: i32, limit: i32, side: i32, from: i32, to: i32| {
            let delta = to - from;
            let end = start + length;
            if self.side == MOVE {
                ((start + delta).clamp(0, limit - length), length)
            } else if side < 0 {
                // An exterior grip may start several pixels before the edge.
                // Still allow the user to reach the last pixel of the monitor.
                let next = if to <= 0 && delta < 0 {
                    0
                } else {
                    (start + delta).clamp(0, end - 8)
                };
                (next, end - next)
            } else if side > 0 {
                let end = if to >= limit - 1 && delta > 0 {
                    limit
                } else {
                    (end + delta).clamp(start + 8, limit)
                };
                (start, end - start)
            } else {
                (start, length)
            }
        };
        let (x, w) = axis(a.x, a.w, screen.w, self.side.0, self.press.0, p.0);
        let (y, h) = axis(a.y, a.h, screen.h, self.side.1, self.press.1, p.1);
        Area { x, y, w, h }
    }
}

impl Canvas {
    pub(super) fn preview(&self) -> Area {
        if !self.editing
            && let Some(a) = self.smart.as_ref().and_then(|s| s.current())
        {
            return a;
        }
        self.editor
            .adjusting
            .as_ref()
            .map_or(self.selection, |d| d.preview)
    }

    pub(super) fn adjustable(&self) -> bool {
        self.editing
            && self.editor.sampling.is_none()
            && !self.pinned
            && self.editor.reedit.is_none()
            && (!self.editor.whiteboard || self.editor.tool == Tool::Select)
            && self.pass.interactive()
            && !self.editor.marked()
            && !self.editor.hide_tools
    }

    pub(super) fn invalidate_handles(&self, hwnd: HWND) {
        for side in HANDLES {
            let r = handle(self.selection, self.screen, side);
            unsafe {
                InvalidateRect(hwnd, &r, 0);
            }
        }
    }

    pub(super) fn handles(&self, dc: HDC, a: Area) {
        unsafe {
            SelectObject(dc, GetStockObject(WHITE_BRUSH));
            for side in HANDLES {
                let r = handle(a, self.screen, side);
                Rectangle(dc, r.left, r.top, r.right, r.bottom);
            }
        }
    }

    pub(super) fn begin_adjust(&mut self, p: Pt, ctrl: bool) -> bool {
        if self.adjustable()
            && let Some(side) = hit(self.selection, self.screen, p, ctrl)
        {
            self.editor.adjusting = Some(Drag {
                side,
                press: p,
                preview: self.selection,
            });
            self.editor.status = None;
            return true;
        }
        if ctrl {
            // A blocked move must not turn into ink or a new text label.
            self.editor.status = Some(if self.editor.hide_tools {
                "按 F7 显示选区后再调整"
            } else if self.editor.marked() {
                "先撤销标注再调整选区，避免遮挡错位"
            } else {
                "按住 Ctrl 在选区内拖动"
            });
        }
        ctrl
    }

    pub(super) fn track_adjust(&mut self, p: Pt, done: bool, valid: bool) -> bool {
        let Some(drag) = self.editor.adjusting.as_mut() else {
            return false;
        };
        if !valid {
            self.editor.adjusting = None;
            return true;
        }
        let next = drag.target(self.selection, self.screen, p);
        if done {
            self.editor.adjusting = None;
            self.replace_selection(next);
        } else if drag.preview == next {
            return false;
        } else {
            drag.preview = next;
        }
        true
    }
}

pub(super) fn refresh_editor_cursor(hwnd: HWND) {
    let capture = unsafe { GetCapture() };
    if (capture.is_null() || capture == hwnd)
        && CANVASES.with(|all| {
            all.try_borrow()
                .is_ok_and(|all| all.get(&hwnd).is_some_and(|c| !c.pinned))
        })
    {
        cursor(hwnd, true);
    }
}

fn cursor_at(c: &Canvas, point: Pt, ctrl: bool, foreground: bool) -> Option<HCURSOR> {
    let shared = |id| Some(unsafe { LoadCursorW(null_mut(), id) });
    if c.editor.privacy.is_some() {
        return shared(IDC_APPSTARTING);
    }
    if let Some(pointer) = c.control_cursor(point) {
        return shared(pointer);
    }
    if c.pinned {
        // OCR text-mark mode sets its I-beam before this fallback.
        return shared(if c.button(point).is_some() {
            IDC_HAND
        } else {
            IDC_ARROW
        });
    }
    if !foreground {
        return None;
    }
    if c.editor.composing || !c.editing {
        return shared(IDC_CROSS);
    }
    let side = if let Some(drag) = &c.editor.adjusting {
        Some(drag.side)
    } else if c.adjustable() && !c.editor.busy() {
        hit(c.selection, c.screen, point, ctrl)
    } else {
        None
    };
    match side {
        Some(MOVE) => shared(IDC_SIZEALL),
        Some((0, _)) => shared(IDC_SIZENS),
        Some((_, 0)) => shared(IDC_SIZEWE),
        Some((x, y)) if x == y => shared(IDC_SIZENWSE),
        Some(_) => shared(IDC_SIZENESW),
        None => c.brush_cursor(point, ctrl).or_else(|| shared(IDC_CROSS)),
    }
}

pub(super) fn cursor(hwnd: HWND, verify_hit: bool) -> bool {
    let mut p = POINT::default();
    unsafe {
        if GetCursorPos(&mut p) == 0
            || (verify_hit && WindowFromPoint(p) != hwnd)
            || ScreenToClient(hwnd, &mut p) == 0
        {
            return false;
        }
        let ctrl = GetKeyState(VK_CONTROL.into()) < 0;
        let foreground = session::foreground(hwnd);
        let cursor = CANVASES.with(|all| {
            let all = all.try_borrow().ok()?;
            cursor_at(all.get(&hwnd)?, (p.x, p.y), ctrl, foreground)
        });
        let Some(cursor) = cursor else { return false };
        if cursor.is_null() {
            return false;
        }
        SetCursor(cursor);
        true
    }
}

#[test]
fn brush_respects_controls_and_selection_gestures() {
    let screen = Area {
        w: 1024,
        h: 480,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
    c.selection = Area {
        x: 40,
        y: 32,
        w: 920,
        h: 300,
    };
    c.editing = true;
    c.editor.tool = Tool::Pen;
    let shared = |id| Some(unsafe { LoadCursorW(null_mut(), id) });
    let p = (300, 140);
    let pen = cursor_at(&c, p, false, true);
    assert!(pen.is_some() && pen != shared(IDC_CROSS));
    assert_eq!(cursor_at(&c, p, true, true), shared(IDC_SIZEALL));
    assert_eq!(cursor_at(&c, (39, 140), false, true), shared(IDC_SIZEWE));
    assert_eq!(cursor_at(&c, (10, 140), false, true), shared(IDC_CROSS));
    let bar = c.strip_bounds().unwrap();
    let gap = (bar.x + 1, bar.y + 1);
    assert_eq!(cursor_at(&c, gap, false, true), shared(IDC_ARROW));
    c.editor.pressed = Some(Action::Pick(Tool::Pen));
    assert_eq!(cursor_at(&c, p, false, true), shared(IDC_CROSS));
    c.editor.pressed = None;
    c.editor.sampling = Some(Default::default());
    assert_eq!(cursor_at(&c, p, false, true), shared(IDC_CROSS));
    c.editor.escape();
    assert_eq!(cursor_at(&c, p, false, true), pen);
    c.reframe(VK_F6, false);
    assert_eq!(cursor_at(&c, p, false, true), shared(IDC_CROSS));
}

#[test]
fn workflow_a_selection_handles() {
    let screen = Area {
        x: -320,
        y: -180,
        w: 320,
        h: 180,
    };
    let crop = Area {
        x: 50,
        y: 20,
        w: 100,
        h: 70,
    };
    for a in [
        crop,
        Area {
            x: 0,
            y: 0,
            ..screen
        },
        Area {
            x: 312,
            y: 172,
            w: 8,
            h: 8,
        },
    ] {
        for side in HANDLES {
            let r = handle(a, screen, side);
            assert!(r.left >= 0 && r.top >= 0 && r.right <= screen.w && r.bottom <= screen.h);
            let press = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            assert_eq!(hit(a, screen, press, false), Some(side));
            let drag = Drag {
                side,
                press,
                preview: a,
            };
            assert_eq!(drag.target(a, screen, press), a);
            let small = drag.target(a, screen, (-600 * side.0, -600 * side.1));
            assert_eq!(small.w, if side.0 == 0 { a.w } else { 8 });
            assert_eq!(small.h, if side.1 == 0 { a.h } else { 8 });
        }
    }
    assert_eq!(hit(crop, screen, (50, 20), false), None);
    assert_eq!(hit(crop, screen, (49, 40), false), Some((-1, 0)));
    assert_eq!(hit(crop, screen, (75, 45), true), Some(MOVE));
    let drag = Drag {
        side: MOVE,
        press: (75, 45),
        preview: crop,
    };
    assert_eq!(
        drag.target(crop, screen, (500, -70)),
        Area {
            x: 220,
            y: 0,
            ..crop
        }
    );

    let mut editor = Editor::default();
    let mut caption = Vec::new();
    editor.text(&mut caption, '中' as usize);
    editor.revise(false, &mut caption);
    editor.adjusting = Some(drag);
    assert!(editor.busy());
    cancel_intent(&mut editor, WM_KILLFOCUS);
    assert!(!editor.busy());
    editor.revise(true, &mut caption);
    assert_eq!(caption, ['中' as u16]);
    editor.revise(false, &mut caption);
    editor.new_selection();
    editor.revise(true, &mut caption);
    assert!(caption.is_empty());
}
