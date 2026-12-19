use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TextLayout};
use std::{ops::Range, time::Instant};
use crate::selection::{Unit, text_offset};

type Position = Point<Pixels>;
pub(super) struct Drag {
    pub(super) layout: Cell<Option<TextLayout>>,
    pointer: Position,
    origin: Range<usize>,
    unit: Unit,
    edge: Option<Instant>,
}

impl Sheet {
    pub(super) fn start_drag(&mut self, e: &MouseDownEvent, layout: TextLayout) {
        let unit = Unit::from_click_count(e.click_count);
        let at = text_offset(&layout, &self.text, e.position);
        let origin = if e.modifiers.shift && e.click_count == 1 {
            self.caret = at;
            self.anchor..self.anchor
        } else {
            let span = unit.span(&self.text, at);
            self.anchor = span.start;
            self.caret = span.end;
            span
        };
        self.drag = Some(Drag {
            layout: Cell::new(Some(layout)),
            pointer: e.position,
            origin,
            unit,
            edge: None,
        });
    }

    fn extend(
        &mut self,
        mut position: Position,
        scroll: &gpui::ScrollHandle,
        release: bool,
    ) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let Some(layout) = drag.layout.take() else {
            return false;
        };
        drag.pointer = position;
        let bounds = scroll.bounds();
        let y = position.y;
        if bounds.size.height > px(1.) {
            position.y = y.clamp(bounds.top(), bounds.bottom() - px(1.));
        }
        let index = text_offset(&layout, &self.text, position);
        drag.layout.set(Some(layout));
        let target = drag.unit.span(&self.text, index);
        let old = (self.anchor, self.caret);
        (self.anchor, self.caret) = if index < drag.origin.start {
            (drag.origin.end, target.start)
        } else {
            (drag.origin.start, target.end)
        };
        let changed = old != (self.anchor, self.caret);
        let prior = drag.edge.take();
        if release || bounds.size.height <= px(1.) {
            return changed;
        }
        let margin = px(14.).min(bounds.size.height * 0.25);
        let direction = if y < bounds.top() + margin {
            1.
        } else if y > bounds.bottom() - margin {
            -1.
        } else {
            return changed;
        };
        let now = Instant::now();
        let seconds = prior.map_or(0.016, |t| now.duration_since(t).as_secs_f32().min(0.05));
        let mut offset = scroll.offset();
        let next = (offset.y + px(direction * 520. * seconds))
            .clamp(-scroll.max_offset().y.max(px(0.)), px(0.));
        if next == offset.y {
            return changed;
        }
        offset.y = next;
        scroll.set_offset(offset);
        drag.edge = Some(now);
        true
    }
}

impl Panel {
    pub(in crate::clipboard) fn move_sheet_drag(
        &mut self,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.pressed_button != Some(MouseButton::Left) {
            self.sheet.drag = None;
        } else if self.sheet.extend(e.position, &self.nav.scroll, false) {
            cx.notify();
        }
    }

    pub(super) fn finish_sheet_drag(
        &mut self,
        e: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sheet.extend(e.position, &self.nav.scroll, true) {
            cx.notify();
        }
        self.sheet.drag = None;
    }

    // Re-hit the newly painted text as each scroll step changes its origin.
    // No frame is requested after release, loss of focus or the scroll limit.
    pub(in crate::clipboard) fn prepare_sheet_drag(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.drag.as_ref().is_some_and(|d| d.edge.is_some()) {
            cx.on_next_frame(w, |this, w, cx| {
                if !w.is_window_active() {
                    this.sheet.drag = None;
                } else if let Some(pointer) = this
                    .sheet
                    .drag
                    .as_ref()
                    .filter(|d| d.edge.is_some())
                    .map(|d| d.pointer)
                    && this.sheet.extend(pointer, &this.nav.scroll, false)
                {
                    cx.notify();
                }
            });
        }
    }
}
