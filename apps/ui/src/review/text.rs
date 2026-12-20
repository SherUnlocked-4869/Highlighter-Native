//! Selection spans translation paragraphs. Keep layouts only for painted
//! text in this frame; the virtual list may never measure intervening rows.
use super::*;
use crate::selection::{Unit, text_offset};
use gpui::{
    HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point, StyledText, TextLayout, canvas,
};
use std::{borrow::Cow, cell::RefCell, ops::Range};

type Cursor = (usize, usize);
type Frame = Rc<RefCell<Vec<(usize, TextLayout)>>>;

#[derive(Default)]
pub(super) struct Selection {
    span: Option<(Cursor, Cursor)>,
    drag: Option<(usize, Range<usize>, Unit)>,
    frame: Frame,
}

fn content(row: &Row) -> Cow<'_, str> {
    let value = if row.skipped {
        &row.source
    } else {
        &row.translation
    };
    if row.missing() {
        format!("[{}]", tr("待翻译")).into()
    } else if value.contains('\r') {
        value.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        value.as_str().into()
    }
}

impl Selection {
    pub(super) fn new_frame(&mut self) {
        self.frame = Frame::default();
    }
    pub(super) fn release(&mut self) {
        self.drag = None;
    }
    pub(super) fn clear(&mut self) -> bool {
        self.release();
        self.span.take().is_some()
    }
    pub(super) fn all(&mut self, items: &[Row]) {
        self.release();
        self.span = items
            .last()
            .map(|row| ((0, 0), (items.len() - 1, content(row).len())));
    }
    fn range(&self, i: usize, len: usize) -> Option<Range<usize>> {
        let ((a, from), (b, to)) = self.span?;
        if !(a..=b).contains(&i) {
            return None;
        }
        let start = if i == a { from } else { 0 };
        let end = if i == b { to } else { len };
        (start <= end && end <= len).then_some(start..end)
    }
    pub(super) fn copy(&self, items: &[Row]) -> Option<String> {
        let ((a, _), (b, _)) = self.span?;
        let mut text = String::new();
        for (n, row) in items.get(a..=b)?.iter().enumerate() {
            if n > 0 {
                text.push_str("\r\n\r\n");
            }
            let value = content(row);
            text.push_str(
                &value
                    .get(self.range(a + n, value.len())?)?
                    .replace('\n', "\r\n"),
            );
        }
        Some(text)
    }

    fn start(&mut self, i: usize, origin: Range<usize>, unit: Unit) {
        self.span = (!origin.is_empty()).then_some(((i, origin.start), (i, origin.end)));
        self.drag = Some((i, origin, unit));
    }
    fn extend(&mut self, i: usize, next: Range<usize>) -> bool {
        let Some((row, initial, _)) = &self.drag else {
            return false;
        };
        let first = (*row, initial.start).min((i, next.start));
        let last = (*row, initial.end).max((i, next.end));
        let previous = self.span;
        self.span = (first != last).then_some((first, last));
        self.span != previous
    }
    fn hit(&self, p: Point<Pixels>, items: &[Row]) -> Option<(usize, Range<usize>)> {
        let unit = self.drag.as_ref()?.2;
        let frame = self.frame.borrow();
        let (i, layout) = frame.iter().min_by_key(|(_, l)| {
            let b = l.bounds();
            (b.top() - p.y).max(p.y - b.bottom()).max(px(0.))
        })?;
        let value = content(items.get(*i)?);
        Some((*i, unit.span(&value, text_offset(layout, &value, p))))
    }

    pub(super) fn body(&self, i: usize, row: &Row, owner: &WeakEntity<Review>) -> gpui::Div {
        let value = content(row);
        let highlight = self
            .range(i, value.len())
            .filter(|r| !r.is_empty() && value.get(r.clone()).is_some());
        let mut styled = StyledText::new(value.into_owned());
        if let Some(range) = highlight {
            styled = styled.with_highlights([(
                range,
                HighlightStyle {
                    background_color: Some(home::text_selection().into()),
                    ..Default::default()
                },
            )]);
        }
        let layout = styled.layout().clone();
        let visible = layout.clone();
        let frame = self.frame.clone();
        let weak = owner.clone();
        let id = row.id;
        div()
            .relative()
            .w_full()
            .cursor_text()
            .child(styled)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        frame.borrow_mut().push((i, visible));
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.edit.is_some() || this.items.get(i).is_none_or(|r| r.id != id) {
                        return;
                    }
                    let value = content(&this.items[i]);
                    let unit = Unit::from_click_count(ev.click_count);
                    let at = text_offset(&layout, &value, ev.position);
                    this.selection.start(i, unit.span(&value, at), unit);
                    this.focus_row(id, w, cx);
                    cx.stop_propagation();
                });
            })
    }
}

impl Review {
    pub(super) fn focus_row(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            return;
        }
        self.pending_scroll = false;
        self.status.clear();
        self.point_to_image(id);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn drag(
        &mut self,
        ev: &gpui::MouseMoveEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !ev.dragging() || !w.is_window_active() {
            self.selection.release();
        } else if let Some((i, to)) = self.selection.hit(ev.position, &self.items)
            && self.selection.extend(i, to)
        {
            cx.notify();
        }
    }

    pub(super) fn release(
        &mut self,
        ev: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((i, to)) = self.selection.hit(ev.position, &self.items)
            && self.selection.extend(i, to)
        {
            cx.notify();
        }
        self.selection.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::sample;

    #[test]
    fn selection_on_skipped_rows_uses_only_the_original() {
        let mut items = vec![
            sample(7, "one", "一"),
            sample(2, "two", ""),
            sample(1, "three", "三"),
        ];
        items[0].skipped = true;
        items[1].skipped = true;
        let mut selected = Selection::default();
        selected.all(&items);
        assert_eq!(selected.copy(&items).unwrap(), "one\r\n\r\ntwo\r\n\r\n三");
        selected.start(0, 1..1, Unit::Character);
        selected.extend(1, 2..2);
        assert_eq!(selected.copy(&items).unwrap(), "ne\r\n\r\ntw");
    }

    #[test]
    fn reverse_selection_crosses_a_missing_translation() {
        let items = vec![
            sample(13, "a", "甲乙"),
            sample(1, "b", ""),
            sample(6, "c", "末尾"),
        ];
        let mut selected = Selection::default();
        selected.start(2, 3..3, Unit::Character);
        selected.extend(0, 3..3);
        assert_eq!(
            selected.copy(&items).unwrap(),
            format!("乙\r\n\r\n[{}]\r\n\r\n末", tr("待翻译"))
        );
        selected.all(&items);
        assert_eq!(
            selected.copy(&items).unwrap(),
            copy_document(&items, CopyMode::Translation)
        );
    }
}
