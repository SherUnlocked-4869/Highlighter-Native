//! Selection across message bodies. Keep offsets in filtered list order and UTF-8 bytes.
//! The only retained layouts are the GPUI text elements painted in this frame.
use super::{TOPICS, Workspace, selected_text};
use gpui::{
    HighlightStyle, Pixels, Point, StyledText, TextLayout, canvas, div, prelude::*, px, rgb,
};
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

struct Painted {
    row: usize,
    text: &'static str,
    layout: TextLayout,
}
impl Painted {
    fn closest(&self, p: Point<Pixels>) -> Cursor {
        let mut relative = p - self.layout.bounds().origin;
        let height = self.layout.line_height();
        let mut base = 0;
        if relative.y < px(0.) {
            return Cursor {
                row: self.row,
                byte: 0,
            };
        }
        for line in self.layout.line_layouts() {
            let h = line.size(height).height;
            if relative.y < h {
                let index = line
                    .closest_index_for_position(relative, height)
                    .unwrap_or_else(|i| i);
                return Cursor {
                    row: self.row,
                    byte: boundary(self.text, base + index),
                };
            }
            base += line.len() + 1;
            relative.y -= h;
        }
        Cursor {
            row: self.row,
            byte: self.text.len(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Frame(Rc<RefCell<Vec<Painted>>>);
impl Frame {
    fn hit(&self, p: Point<Pixels>, clamp: bool) -> Option<Cursor> {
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
}

#[derive(Default)]
pub(super) struct Selection {
    pub(super) frame: Frame,
    anchor: Option<Cursor>,
    span: Option<Span>,
}
impl Selection {
    pub(super) fn clear(&mut self) {
        self.anchor = None;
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
            self.anchor = None;
        }
        previous != self.span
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
