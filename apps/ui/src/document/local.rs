//! Offline document editing starts with a best-effort, per-region OCR pass.
use super::*;
use highlighter_host::local_ocr;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Mapping {
    pub(super) original: String,
    pub(super) lines: Vec<(Rect, Range<usize>)>,
}

fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

impl Mapping {
    pub(super) fn paragraph(self) -> (Vec<Block>, Option<Self>) {
        let rect = self.lines.iter().map(|line| line.0).reduce(union);
        let (text, locations) = if rect.is_some() {
            (self.original.clone(), Some(self))
        } else {
            (self.original, None)
        };
        (
            vec![Block {
                kind: Kind::Paragraph,
                level: 2,
                inline: false,
                text,
                rect,
            }],
            locations,
        )
    }
}

pub(super) fn read(
    width: u32,
    height: u32,
    pixels: &[u8],
    rect: Rect,
    cancel: &AtomicBool,
) -> local_ocr::Result<Mapping> {
    let lines = local_ocr::recognize_bgra(width, height, pixels, true, rect, cancel)?;
    let mut mapping = Mapping::default();
    for line in lines {
        if !mapping.original.is_empty() {
            mapping.original.push('\n');
        }
        let start = mapping.original.len();
        mapping.original.push_str(&line.text);
        if let Some(bounds) = line.bounds {
            mapping.lines.push((bounds, start..mapping.original.len()));
        }
    }
    Ok(mapping)
}
