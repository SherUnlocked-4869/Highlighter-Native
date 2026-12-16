//! Source pixels touched by the current annotation preview. The caller unions
//! the bounds before and after a move, including either position of a lens.
use super::*;

fn padded(r: Area, pad: i32) -> Area {
    Area {
        x: r.x - pad,
        y: r.y - pad,
        w: r.w + 2 * pad,
        h: r.h + 2 * pad,
    }
}

fn include_lens(mut damage: Area, lens: &Shape, crop: Area) -> Area {
    let r = padded(
        lens.lens_rect(crop),
        lens.style.thickness(Tool::Lens) / 2 + 2,
    );
    damage = objects::include(damage, (r.x, r.y));
    objects::include(damage, (r.x + r.w - 1, r.y + r.h - 1))
}

impl Shape {
    // Only a draft's moving tip can use the short bound. Replaying the
    // scene after a different object moves always needs the whole stroke.
    pub(super) fn paint_bounds(&self, crop: Area, drawing: bool) -> Option<Area> {
        let width = self.style.thickness(self.tool);
        // Include both the selected object's 9 px grips and round pen caps.
        let mut pad = (width / 2 + 3).max(5);
        let r = match self.tool {
            Tool::Select | Tool::Text | Tool::Serial => return None,
            Tool::Watermark => return Some(self.rect),
            Tool::Pen | Tool::Highlight if drawing => {
                // Extending a freehand path leaves all earlier points fixed.
                let [.., a, b] = self.path.as_slice() else {
                    return None;
                };
                objects::include(objects::dot(self.point(*a)), self.point(*b))
            }
            Tool::Arrow => {
                pad = (width * 3).max(10) + 2;
                self.rect
            }
            // Moving or resizing transforms the whole stroke. Mosaic also
            // reanchors its sampling grid whenever the stroke bounds change.
            _ => self.rect,
        };
        let mut damage = padded(r, pad);
        if self.tool == Tool::Lens {
            damage = include_lens(damage, self, crop);
        }
        Some(damage)
    }
}

impl Editor {
    pub(in crate::surface) fn annotation_damage(&self, crop: Area) -> Option<Area> {
        let (item, drawing) = match (&self.draft, &self.drag) {
            (Some(item), None) => (item, true),
            (None, Some(drag)) => (&drag.preview, false),
            _ => return None,
        };
        self.item_damage(crop, item, drawing)
    }

    fn item_damage(&self, crop: Area, item: &Shape, drawing: bool) -> Option<Area> {
        let mut damage = item.paint_bounds(crop, drawing)?;
        if matches!(item.tool, Tool::Mask | Tool::Mosaic) {
            // A redaction covering even part of a lens source switches the
            // entire remote image to black, independently of drawing order.
            let mask = damage;
            for lens in self.items.iter().filter(|v| v.tool == Tool::Lens) {
                let a = lens.rect;
                if mask.x < a.x + a.w
                    && a.x < mask.x + mask.w
                    && mask.y < a.y + a.h
                    && a.y < mask.y + mask.h
                {
                    damage = include_lens(damage, lens, crop);
                }
            }
        }
        let x = damage.x.max(crop.x);
        let y = damage.y.max(crop.y);
        let w = (damage.x + damage.w).min(crop.x + crop.w) - x;
        let h = (damage.y + damage.h).min(crop.y + crop.h) - y;
        (w > 0 && h > 0).then_some(Area { x, y, w, h })
    }
}

impl Canvas {
    // Return true when the partial update replaces the full-window redraw.
    pub(in crate::surface) fn begin_stroke(&mut self, hwnd: HWND, point: Pt) -> bool {
        let first = self.adjustable();
        let local = self.editor.reedit.is_none() && self.editor.selected.is_none();
        if local {
            // The history toggle disappears while dragging. Invalidate its
            // old position while the pre-stroke layout is still available.
            self.invalidate_hover(hwnd, Some(Action::SkipHistory));
        }
        self.editor.begin(point);
        if !local || self.editor.draft.is_none() {
            return false;
        }
        if first {
            self.invalidate_handles(hwnd);
            let caption = RECT {
                left: 0,
                top: 0,
                right: self.screen.w,
                bottom: 48,
            };
            unsafe {
                InvalidateRect(hwnd, &caption, 0);
            }
        }
        let bounds = self.editor.annotation_damage(self.selection);
        self.invalidate_changes(hwnd, bounds, bounds);
        true
    }

    // Include the release point even if no WM_MOUSEMOVE preceded it.
    // Editor::extend moves the draft into the document on commit.
    pub(in crate::surface) fn extend_stroke(&mut self, hwnd: HWND, p: Pt, done: bool) -> bool {
        let a = self.selection;
        let point = (
            p.0.clamp(a.x, a.x + (a.w - 1).max(0)),
            p.1.clamp(a.y, a.y + (a.h - 1).max(0)),
        );
        let e = &self.editor;
        if !done
            || e.draft.is_none()
            || e.reedit.is_some()
            || e.selected.is_some()
            || e.status.is_some()
        {
            return self.editor.extend(point, done);
        }
        let before = e.annotation_damage(a);
        let count = e.items.len();
        let undo = e.cursor == 0;
        let redo = !e.redo.is_empty();
        if !self.editor.extend(point, true) {
            return false;
        }
        let Some(item) = self.editor.items.get(count) else {
            return true;
        };
        let after = self.editor.item_damage(a, item, true);
        self.invalidate_changes(hwnd, before, after);
        if !self.editor.hide_tools {
            self.invalidate_hover(hwnd, Some(Action::SkipHistory));
            if undo {
                self.invalidate_hover(hwnd, Some(Action::Undo));
            }
            if redo {
                self.invalidate_hover(hwnd, Some(Action::Redo));
            }
        }
        false
    }

    pub(in crate::surface) fn invalidate_annotation(&self, hwnd: HWND, before: Option<Area>) {
        self.invalidate_changes(hwnd, before, self.editor.annotation_damage(self.selection));
    }

    fn invalidate_changes(&self, hwnd: HWND, before: Option<Area>, after: Option<Area>) {
        let invalidate = |a: Area| {
            let mut r = self.view_point(RECT {
                left: a.x,
                top: a.y,
                right: a.x + a.w,
                bottom: a.y + a.h,
            });
            unsafe {
                // Allow for rounding when re-editing a scaled pin or history image.
                InflateRect(&mut r, 2, 2);
                InvalidateRect(hwnd, &r, 0);
            }
        };
        match (before, after) {
            (Some(from), Some(to)) => {
                invalidate(from);
                if from != to {
                    invalidate(to);
                }
            }
            _ => invalidate(self.selection),
        }
    }
}
