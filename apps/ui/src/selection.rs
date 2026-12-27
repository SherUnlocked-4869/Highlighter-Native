//! Shared word, paragraph and layout boundaries for answer, review and clipboard text.
use gpui::{Pixels, Point, TextLayout, px};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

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
