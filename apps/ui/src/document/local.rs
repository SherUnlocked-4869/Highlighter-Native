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

// Keep every line inside the confirmed region, matching the block bounds
// clipped by Document::insert_block even if a backend rounds outwards.
fn clip(bounds: [u32; 4], region: Rect) -> Option<[u32; 4]> {
    let out = [
        bounds[0].max(region[0]),
        bounds[1].max(region[1]),
        bounds[2].min(region[2]),
        bounds[3].min(region[3]),
    ];
    (out[0] < out[2] && out[1] < out[3]).then_some(out)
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
        if let Some(bounds) = line.bounds.and_then(|bounds| clip(bounds, rect)) {
            mapping.lines.push((bounds, start..mapping.original.len()));
        }
    }
    Ok(mapping)
}
