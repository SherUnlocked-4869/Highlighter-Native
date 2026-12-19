//! Selection across message bodies. Keep offsets in filtered list order and UTF-8 bytes.
//! The only retained layouts are the GPUI text elements painted in this frame.
use super::{TOPICS, Workspace, selected_text};
use gpui::{
    Bounds, Context, DispatchPhase, HighlightStyle, ListOffset, MouseMoveEvent, Pixels, Point,
    StyledText, TextLayout, Window, canvas, div, prelude::*, px, rgb,
};
use std::{cell::Cell, time::Instant};
use std::{cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Cursor {
    row: usize,
    byte: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Span {
    start: Cursor,
    end: Cursor,
}
impl Span {
    fn new(a: Cursor, b: Cursor) -> Option<Self> {
        (a != b).then_some(Self {
            start: a.min(b),
            end: a.max(b),
        })
    }
    fn range(self, row: usize, len: usize) -> Option<Range<usize>> {
        if row < self.start.row || row > self.end.row {
            return None;
        }
        let start = if row == self.start.row {
            self.start.byte
        } else {
            0
        };
        let end = if row == self.end.row {
            self.end.byte
        } else {
            len
        };
        (start <= end && end <= len).then_some(start..end)
    }
    fn copy(self, rows: &[usize]) -> Option<String> {
        let selected = rows.get(self.start.row..=self.end.row)?;
        let mut output = String::new();
        for (offset, &id) in selected.iter().enumerate() {
            if offset != 0 {
                output.push_str("\r\n\r\n");
            }
            let body = TOPICS[id % TOPICS.len()].1;
            let part = body.get(self.range(self.start.row + offset, body.len())?)?;
            output.push_str(&part.replace('\n', "\r\n"));
        }
        Some(output)
    }
}

fn boundary(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i <= byte)
        .last()
        .unwrap_or(0)
}

// Answer text and clipboard details both expand double-clicks by Unicode
// word boundaries and triple-clicks to the enclosing logical line.
#[derive(Clone, Copy)]
pub(crate) enum Unit {
    Character,
    Word,
    Paragraph,
}

impl Unit {
    pub(crate) fn from_click_count(count: usize) -> Self {
        match count {
            2 => Self::Word,
            3.. => Self::Paragraph,
            _ => Self::Character,
        }
    }

    pub(crate) fn span(self, text: &str, at: usize) -> Range<usize> {
        if matches!(self, Self::Character) {
            return at..at;
        }
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        if matches!(self, Self::Paragraph) || start == end {
            return start..end;
        }
        let offset = (at - start).min(end - start - 1);
        text[start..end]
            .split_word_bound_indices()
            .find(|(i, word)| i + word.len() > offset)
            .map_or(at..at, |(i, word)| start + i..start + i + word.len())
    }
}

// GPUI's per-line byte indices exclude each separating newline.
pub(crate) fn text_offset(layout: &TextLayout, text: &str, pos: Point<Pixels>) -> usize {
    let mut relative = pos - layout.bounds().origin;
    if relative.y < px(0.) {
        return 0;
    }
    let height = layout.line_height();
    let mut base = 0;
    for line in layout.line_layouts() {
        let h = line.size(height).height;
        if relative.y < h {
            let byte = line
                .closest_index_for_position(relative, height)
                .unwrap_or_else(|i| i);
            return text.floor_char_boundary((base + byte).min(text.len()));
        }
        base += line.len() + 1;
        relative.y -= h;
    }
    text.len()
}

struct Painted {
    row: usize,
    text: &'static str,
    layout: TextLayout,
}
impl Painted {
    fn closest(&self, p: Point<Pixels>) -> Cursor {
        Cursor {
            row: self.row,
            byte: boundary(self.text, text_offset(&self.layout, self.text, p)),
        }
    }
}
#[derive(Clone, Default)]
pub(super) struct Frame(Rc<RefCell<Vec<Painted>>>, Rc<Cell<Option<Bounds<Pixels>>>>);
impl Frame {
    pub(super) fn viewport(&self) -> Option<Bounds<Pixels>> {
        self.1.get()
    }
    fn hit(&self, mut p: Point<Pixels>, clamp: bool) -> Option<Cursor> {
        if clamp && let Some(viewport) = self.viewport() {
            p.y =
                p.y.clamp(viewport.top(), viewport.bottom().max(viewport.top()));
        }
        let items = self.0.borrow();
        let nearest = items.iter().min_by_key(|item| {
            let bounds = item.layout.bounds();
            (bounds.top() - p.y).max(p.y - bounds.bottom()).max(px(0.))
        })?;
        if !clamp && !nearest.layout.bounds().contains(&p) {
            return None;
        }
        Some(nearest.closest(p))
    }
    #[cfg(feature = "input-probe")]
    pub(super) fn point(&self, row: usize, byte: usize) -> Option<Point<Pixels>> {
        let painted = self.0.borrow();
        let item = painted.iter().find(|p| p.row == row)?;
        let mut point = item.layout.position_for_index(byte)?;
        point.y += item.layout.line_height() / 2.;
        point.x += px(0.25);
        Some(point)
    }
    #[cfg(feature = "input-probe")]
    pub(super) fn count(&self) -> usize {
        self.0.borrow().len()
    }
    #[cfg(feature = "input-probe")]
    pub(super) fn center(&self) -> Option<Point<Pixels>> {
        let bounds = self.viewport()?;
        let layouts = self.0.borrow();
        let item = layouts
            .iter()
            .min_by_key(|item| (item.layout.bounds().center().y - bounds.center().y).abs())?;
        Some(item.layout.bounds().center())
    }
}

struct Scroll {
    target: Point<Pixels>,
    previous: Option<ListOffset>,
    time: Instant,
}

fn speed(bounds: Bounds<Pixels>, position: Point<Pixels>) -> f32 {
    let delta = position.y
        - position
            .y
            .clamp(bounds.top(), bounds.bottom().max(bounds.top()));
    if delta == px(0.) {
        return 0.;
    }
    let distance = f32::from(delta);
    distance.signum() * (160. + distance.abs() * 20.).min(1500.)
}

#[derive(Default)]
pub(super) struct Selection {
    pub(super) frame: Frame,
    anchor: Option<Cursor>,
    span: Option<Span>,
    scroll: Option<Scroll>,
    pending: bool,
}
impl Selection {
    pub(super) fn dragging(&self) -> bool {
        self.anchor.is_some()
    }
    pub(super) fn cancel(&mut self) {
        self.anchor = None;
        self.scroll = None;
    }
    pub(super) fn clear(&mut self) {
        self.cancel();
        self.span = None;
    }
    pub(super) fn active(&self) -> bool {
        self.span.is_some()
    }
    pub(super) fn begin(&mut self, p: Point<Pixels>, shift: bool) -> bool {
        self.clear();
        if !shift {
            self.anchor = self.frame.hit(p, false);
        }
        self.anchor.is_some()
    }
    pub(super) fn extend(&mut self, p: Point<Pixels>, finish: bool) -> bool {
        let Some(anchor) = self.anchor else {
            return false;
        };
        let previous = self.span;
        if let Some(end) = self.frame.hit(p, true) {
            self.span = Span::new(anchor, end);
        }
        if finish {
            self.cancel();
        }
        previous != self.span
    }
    pub(super) fn description(&self, rows: Option<(usize, usize)>) -> String {
        if let Some(span) = self.span {
            if span.start.row == span.end.row {
                return format!(
                    "已选择第 {} 条消息中的正文，按 Ctrl+C 复制选区",
                    span.start.row + 1
                );
            }
            format!(
                "已选择第 {} 至 {} 条消息中的正文，按 Ctrl+C 复制选区",
                span.start.row + 1,
                span.end.row + 1
            )
        } else if let Some((a, b)) = rows {
            if a == b {
                return format!("已选择第 {} 条完整消息，按 Ctrl+C 复制", a + 1);
            }
            format!(
                "已选择第 {} 至 {} 条完整消息，按 Ctrl+C 复制",
                a.min(b) + 1,
                a.max(b) + 1
            )
        } else {
            "可拖选正文，按 Shift 加方向键连续选择消息，按 Ctrl+C 复制".into()
        }
    }
    pub(super) fn row_description(&self) -> impl Fn(usize, &str) -> Option<String> + use<> {
        let span = self.span;
        move |row, text| {
            let range = span?.range(row, text.len())?;
            if range.is_empty() {
                return None;
            }
            let first = text.get(..range.start)?.graphemes(true).count() + 1;
            let last = first + text.get(range)?.graphemes(true).count() - 1;
            Some(if first == last {
                format!("正文已选第 {first} 个字符")
            } else {
                format!("正文已选第 {first} 至 {last} 个字符")
            })
        }
    }
    pub(super) fn new_frame(&mut self) -> impl Fn(usize, &'static str) -> gpui::Div + use<> {
        let frame = Frame::default();
        self.frame = frame.clone();
        let span = self.span;
        move |row, text| {
            let mut styled = StyledText::new(text);
            if let Some(range) = span.and_then(|s| s.range(row, text.len()))
                && !range.is_empty()
            {
                styled = styled.with_highlights([(
                    range,
                    HighlightStyle {
                        background_color: Some(rgb(0xb4d6ff).into()),
                        ..Default::default()
                    },
                )]);
            }
            let layout = styled.layout().clone();
            let visible = frame.clone();
            div().relative().cursor_text().child(styled).child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        visible.0.borrow_mut().push(Painted { row, text, layout });
                    },
                )
                .absolute()
                .size_full(),
            )
        }
    }
}

impl Workspace {
    // Register on the window for this frame only. A hover-only move handler
    // stops receiving events the moment the pointer leaves the list.
    pub(super) fn drag_surface(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let viewport = self.body.frame.1.clone();
        let workspace = cx.entity().downgrade();
        let dragging = self.body.dragging();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                viewport.set(Some(bounds));
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture || (!dragging && !event.dragging()) {
                        return;
                    }
                    let _ = workspace.update(cx, |view, cx| {
                        if !view.body.dragging() {
                            return;
                        }
                        if !event.dragging() || !view.messages.is_focused(w) {
                            view.body.cancel();
                            return;
                        }
                        if view.body.extend(event.position, false) {
                            view.selection = None;
                            cx.notify();
                        }
                        if speed(bounds, event.position) == 0. {
                            view.body.scroll = None;
                        } else {
                            let active = view.body.scroll.get_or_insert_with(|| Scroll {
                                target: event.position,
                                previous: None,
                                time: Instant::now(),
                            });
                            active.target = event.position;
                            view.request_scroll(w, cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_full()
    }

    fn request_scroll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.body.pending {
            return;
        }
        self.body.pending = true;
        cx.on_next_frame(w, Self::scroll_frame);
        w.refresh();
    }

    fn scroll_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.body.pending = false;
        let Some(mut scroll) = self.body.scroll.take() else {
            return;
        };
        if !self.messages.is_focused(w) || !self.body.dragging() {
            self.body.cancel();
            return;
        }
        let Some(bounds) = self.body.frame.viewport() else {
            return;
        };
        let rate = speed(bounds, scroll.target);
        let top = self.list.logical_scroll_top();
        if self.body.extend(scroll.target, false) {
            self.selection = None;
            cx.notify();
        }
        // At either end the list clamps the requested offset during layout.
        // Do not request another frame if the viewport has stopped moving.
        if rate == 0. || scroll.previous == Some(top) {
            return;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(scroll.time).as_secs_f32().min(0.05);
        self.list.scroll_by(px(rate * elapsed));
        scroll.time = now;
        scroll.previous = Some(top);
        self.body.scroll = Some(scroll);
        cx.notify();
        self.request_scroll(w, cx);
    }
    #[cfg(feature = "input-probe")]
    pub(super) fn scrolling(&self) -> bool {
        self.body.scroll.is_some() || self.body.pending
    }
    #[cfg(feature = "input-probe")]
    pub(super) fn body_rows(&self) -> usize {
        self.body
            .span
            .map_or(0, |span| span.end.row - span.start.row + 1)
    }
    pub(super) fn copied_messages(&self) -> Option<String> {
        let text = if let Some(span) = self.body.span {
            span.copy(&self.rows)?
        } else {
            selected_text(&self.rows, self.selection?)?
        };
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speed_stops_inside_the_list_and_is_bounded() {
        let bounds = Bounds::new(
            gpui::point(px(3.), px(100.)),
            gpui::size(px(240.), px(300.)),
        );
        let rate = |y| speed(bounds, gpui::point(px(15.), px(y)));
        assert_eq!(rate(100.), 0.);
        assert_eq!(rate(400.), 0.);
        assert!(rate(80.) < rate(95.));
        assert_eq!(rate(-1000.), -1500.);
        assert_eq!(rate(900.), 1500.);
    }
    #[test]
    fn description_counts_graphemes_and_keeps_row_state_separate() {
        let text = "甲🧑‍🚀乙";
        let selection = Selection {
            span: Span::new(
                Cursor {
                    row: 0,
                    byte: "甲".len(),
                },
                Cursor {
                    row: 0,
                    byte: "甲🧑‍🚀".len(),
                },
            ),
            ..Default::default()
        };
        assert_eq!(
            selection.row_description()(0, text).as_deref(),
            Some("正文已选第 2 个字符")
        );
        assert!(selection.row_description()(1, text).is_none());
        assert!(selection.description(None).contains("正文"));
        assert!(
            Selection::default()
                .description(Some((2, 2)))
                .contains("完整消息")
        );
    }
    #[test]
    fn boundaries_do_not_split_grapheme_clusters() {
        let text = "甲🧑‍🚀e\u{301}字";
        for byte in "甲".len().."甲🧑‍🚀".len() {
            assert_eq!(boundary(text, byte), "甲".len());
        }
        assert_eq!(boundary(text, "甲🧑‍🚀e".len()), "甲🧑‍🚀".len());
        assert_eq!(boundary(text, text.len()), text.len());
    }
    #[test]
    fn partial_reverse_selection_uses_filtered_body_order() {
        let first = Cursor {
            row: 0,
            byte: "返回".len(),
        };
        let last = Cursor {
            row: 2,
            byte: "在副屏".len(),
        };
        let rows = [2, 1, 0];
        let expected = format!(
            "{}\r\n\r\n{}\r\n\r\n在副屏",
            &TOPICS[2].1[first.byte..],
            TOPICS[1].1.replace('\n', "\r\n")
        );
        for (a, b) in [(last, first), (first, last)] {
            let span = Span::new(a, b).unwrap();
            assert_eq!(span.copy(&rows), Some(expected.clone()));
            assert_eq!(span.copy(&rows[..2]), None);
        }
        assert!(Span::new(first, first).is_none());
    }
}
