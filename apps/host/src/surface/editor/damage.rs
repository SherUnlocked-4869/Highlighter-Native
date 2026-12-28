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
            Tool::Pen | Tool::Highlight | Tool::Mosaic if drawing => {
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
            // Moving or resizing transforms the whole stroke.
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
        let mut damage = if matches!(item.tool, Tool::Text | Tool::Serial) {
            // DT_NOCLIP permits a fallback font, or a long serial, to extend
            // beyond both sides of a resized box. Redraw the full line, but
            // never use this estimate to skip text when rendering a tile.
            let row = padded(item.rect, item.label_height() + 6);
            Area {
                x: crop.x,
                w: crop.w,
                ..row
            }
        } else {
            item.paint_bounds(crop, drawing)?
        };
        if matches!(item.tool, Tool::Mask | Tool::Mosaic) {
            // A redaction covering even part of a lens source switches the
            // entire remote image to black, independently of drawing order.
            // The lens checks the stroke's full bounding box, including
            // empty space between distant turns, even on a tip-only repaint.
            let mask = item.paint_bounds(crop, false)?;
            if item.tool == Tool::Mask {
                // A touching mosaic block also stops sampling this mask.
                let block = self
                    .items
                    .iter()
                    .filter(|s| s.tool == Tool::Mosaic)
                    .map(|s| mosaic::block(s.style))
                    .max()
                    .unwrap_or(0);
                damage = padded(damage, block);
            }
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
    fn invalidate_guide(&self, hwnd: HWND) {
        self.invalidate_handles(hwnd);
        if !self.editor.whiteboard {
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
    }

    fn invalidate_caret(&self, hwnd: HWND) {
        if self.editor.tool == Tool::Text
            && !self.editor.hide_tools
            && let Some(mut r) = self.text_caret()
        {
            unsafe {
                InflateRect(&mut r, 2, 2);
                InvalidateRect(hwnd, &r, 0);
            }
        }
    }

    // One selected object before and after the edit. Text may be inserted,
    // removed, or moved by the final keystroke. A serial commits on press
    // without becoming selected. Neither leaves a draft for extend_stroke.
    fn edit_item(&mut self, hwnd: HWND, change: impl FnOnce(&mut Self)) {
        let crop = self.selection;
        let e = &self.editor;
        let count = e.items.len();
        let undo = e.cursor == 0;
        let redo = e.redo.is_empty();
        let previous = e.selected.map(|i| e.visible(i));
        let layout = previous.map_or(e.tool, |s| s.tool);
        let style = previous.map(|s| s.style);
        let before = previous.and_then(|s| e.item_damage(crop, s, false));
        let status = e.status;
        let adjustable = self.adjustable();
        let placing = e.placing.is_some() || e.drag.is_some();
        let strip = e.direct_toolbar().then(|| self.strip_bounds()).flatten();
        self.invalidate_caret(hwnd);
        change(self);
        let e = &self.editor;
        let current = e.selected.map(|i| e.visible(i));
        if e.status != status || layout != current.map_or(e.tool, |s| s.tool) {
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
            return;
        }
        let after = current
            .or_else(|| e.items.get(count))
            .and_then(|s| e.item_damage(crop, s, false));
        if before.is_some() || after.is_some() {
            self.invalidate_changes(hwnd, before.or(after), after.or(before));
        }
        self.invalidate_caret(hwnd);
        if e.hide_tools {
            return;
        }
        if adjustable != self.adjustable() {
            self.invalidate_guide(hwnd);
        }
        if placing && e.placing.is_none() && e.drag.is_none() {
            self.invalidate_hover(hwnd, Some(Action::SkipHistory));
        }
        if let Some(old) = strip
            && self.strip_bounds() != Some(old)
        {
            // A first edit in Select can reveal Undo. Invalidate both rows
            // even when the selected object and its style did not change.
            Self::invalidate_bar_area(hwnd, old);
            self.invalidate_strip(hwnd);
        } else if style != current.map(|s| s.style)
            || (strip.is_some() && redo != e.redo.is_empty())
        {
            self.invalidate_strip(hwnd);
        } else {
            if undo != (e.cursor == 0) {
                self.invalidate_hover(hwnd, Some(Action::Undo));
            }
            if redo != e.redo.is_empty() {
                self.invalidate_hover(hwnd, Some(Action::Redo));
            }
        }
    }

    pub(in crate::surface) fn input_label(&mut self, hwnd: HWND, key: usize) {
        if self.editor.tool == Tool::Text {
            self.edit_item(hwnd, |c| c.type_label(key));
        } else {
            // Auto-entering text mode changes the strip layout. Watermark
            // input changes the entire selection.
            self.type_label(key);
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
    }

    pub(in crate::surface) fn press_label(&mut self, hwnd: HWND, p: Pt, another: bool) {
        self.invalidate_hover(hwnd, Some(Action::SkipHistory));
        self.edit_item(hwnd, |c| c.editor.begin_text(c.selection, p, another));
    }

    pub(in crate::surface) fn release_label(&mut self, hwnd: HWND, p: Pt, done: bool) -> bool {
        if self.editor.placing.is_none() {
            return false;
        }
        if done {
            self.edit_item(hwnd, |c| {
                c.editor.place_text(c.selection, p, true, &mut c.caption);
            });
        }
        true
    }

    pub(in crate::surface) fn finish_drag(&mut self, hwnd: HWND, p: Pt) {
        self.edit_item(hwnd, |c| {
            c.editor.track(p, c.selection, true);
        });
    }

    pub(in crate::surface) fn nudge_item(&mut self, hwnd: HWND, key: u16, shift: bool) -> bool {
        if !matches!(key, VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN)
            || self.editor.tool != Tool::Select
            || self.editor.selected.is_none()
            || self.editor.busy()
        {
            return false;
        }
        self.edit_item(hwnd, |c| {
            c.editor.nudge(key, shift, c.selection);
        });
        true
    }

    pub(in crate::surface) fn edit_command(&mut self, hwnd: HWND, action: Action) {
        if action == Action::SkipHistory {
            self.invalidate_hover(hwnd, Some(action));
            self.editor.skip_history = !self.editor.skip_history;
            self.invalidate_hover(hwnd, Some(action));
            return;
        }
        let redo = action == Action::Redo;
        let edit = match action {
            Action::Undo => self.editor.undo.last(),
            Action::Redo => self.editor.redo.last(),
            _ => None,
        };
        let full = self.output_panel.is_some()
            || self.editor.tool == Tool::Watermark
            || matches!(
                edit,
                Some(Edit::Finish(_) | Edit::Append(_) | Edit::Truncate(_))
            );
        // A revision can replace or remove an object other than the current
        // selection. Repaint its original position too, including any lens
        // whose source the old redaction used to cover.
        if !full
            && let Some(Edit::Remove(i) | Edit::Replace(i, _)) = edit
            && self.editor.selected != Some(*i)
            && let Some(old) = self.editor.items.get(*i)
        {
            let area = self.editor.item_damage(self.selection, old, false);
            self.invalidate_changes(hwnd, area, area);
        }
        let change = |c: &mut Self| {
            if matches!(action, Action::Undo | Action::Redo) {
                c.editor.revise(redo, &mut c.caption);
            } else {
                c.modify_annotation(action);
            }
        };
        if full {
            change(self);
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        } else {
            let style = self.editor.style;
            self.edit_item(hwnd, change);
            if self.editor.style != style && !self.editor.hide_tools {
                self.invalidate_strip(hwnd);
            }
        }
    }

    // Return true when the partial update replaces the full-window redraw.
    pub(in crate::surface) fn begin_stroke(&mut self, hwnd: HWND, point: Pt) -> bool {
        if self.editor.tool == Tool::Serial && self.editor.selected.is_none() {
            self.edit_item(hwnd, |c| c.editor.begin(point));
            return true;
        }
        let first = self.adjustable();
        let local = self.editor.selected.is_none();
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
            self.invalidate_guide(hwnd);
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
        if !done || e.draft.is_none() || e.selected.is_some() || e.status.is_some() {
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
            if redo && self.editor.direct_toolbar() {
                self.invalidate_strip(hwnd);
            } else if redo {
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
