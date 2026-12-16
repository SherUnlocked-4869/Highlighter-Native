use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TextLayout};
use std::{ops::Range, time::Instant};
use unicode_segmentation::UnicodeSegmentation;

type Position = Point<Pixels>;

#[derive(Clone, Copy)]
enum Unit {
    Character,
    Word,
    Line,
}

impl Unit {
    fn span(self, text: &str, at: usize) -> Range<usize> {
        if matches!(self, Self::Character) {
            return at..at;
        }
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        if matches!(self, Self::Line) || start == end {
            return start..end;
        }
        let offset = at.min(end - 1) - start;
        text[start..end]
            .split_word_bound_indices()
            .find(|(index, word)| index + word.len() > offset)
            .map_or(at..at, |(index, word)| {
                start + index..start + index + word.len()
            })
    }
}

pub(super) struct Drag {
    pub(super) layout: Cell<Option<TextLayout>>,
    pointer: Position,
    origin: Range<usize>,
    unit: Unit,
    edge: Option<Instant>,
}

fn hit(layout: &TextLayout, text: &str, pos: Position) -> usize {
    let mut local = pos - layout.bounds().origin;
    if local.y < px(0.) {
        return 0;
    }
    let height = layout.line_height();
    let mut base = 0;
    for line in layout.line_layouts() {
        let h = line.size(height).height;
        if local.y < h {
            let index = line
                .closest_index_for_position(local, height)
                .unwrap_or_else(|i| i);
            return text.floor_char_boundary((base + index).min(text.len()));
        }
        base += line.len() + 1;
        local.y -= h;
    }
    text.len()
}

impl Sheet {
    pub(super) fn start_drag(&mut self, e: &MouseDownEvent, layout: TextLayout) {
        let unit = match e.click_count {
            2 => Unit::Word,
            3.. => Unit::Line,
            _ => Unit::Character,
        };
        let at = hit(&layout, &self.text, e.position);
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
        let index = hit(&layout, &self.text, position);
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
