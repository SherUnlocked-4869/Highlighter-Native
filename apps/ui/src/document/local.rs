//! Offline document editing starts with a best-effort, per-region OCR pass.
use super::*;
use std::ops::Range;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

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
                text,
                rect,
            }],
            locations,
        )
    }
}

// Windows OCR returns word positions on the scaled crop. Map edges back
// independently to avoid losing the last column or row after rounding.
fn line_bounds(line: &windows::Media::Ocr::OcrLine, region: Rect, w: u32, h: u32) -> Option<Rect> {
    let words = line.Words().ok()?;
    let count = words.Size().ok()?;
    if count == 0 || count > 4096 {
        return None;
    }
    let (rw, rh) = dimensions(region);
    let x = |n: f32| n.clamp(0., w as f32) as f64 * f64::from(rw) / f64::from(w);
    let y = |n: f32| n.clamp(0., h as f32) as f64 * f64::from(rh) / f64::from(h);
    let mut area = None;
    for i in 0..count {
        let b = words.GetAt(i).ok()?.BoundingRect().ok()?;
        let right = b.X + b.Width;
        let bottom = b.Y + b.Height;
        if ![b.X, b.Y, right, bottom].iter().all(|n| n.is_finite())
            || b.Width <= 0.
            || b.Height <= 0.
        {
            return None;
        }
        let r = [
            region[0] + x(b.X).floor() as u32,
            region[1] + y(b.Y).floor() as u32,
            region[0] + x(right).ceil() as u32,
            region[1] + y(bottom).ceil() as u32,
        ];
        if r[2] <= r[0] || r[3] <= r[1] {
            return None;
        }
        area = Some(area.map_or(r, |a| union(a, r)));
    }
    area
}

pub(super) fn read(
    width: u32,
    height: u32,
    pixels: &[u8],
    rect: Rect,
    cancel: &AtomicBool,
) -> Option<Mapping> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    let _runtime = Runtime;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
    let edge = OcrEngine::MaxImageDimension().ok()?.min(3000);
    let (w, h) = dimensions(rect);
    let scale =
        |n: u32| (u64::from(n) * u64::from(edge) / u64::from(w.max(h).max(edge))).max(1) as u32;
    let (out_w, out_h) = (scale(w), scale(h));
    let writer = DataWriter::new().ok()?;
    let mut row = vec![0u8; out_w as usize];
    for y in 0..out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let top = rect[1] + y * h / out_h;
        let start = ((height - top - 1) * width + rect[0]) as usize;
        for x in 0..out_w {
            let i = 4 * (start + (x * w / out_w) as usize);
            row[x as usize] = ((77 * u32::from(pixels[i + 2])
                + 150 * u32::from(pixels[i + 1])
                + 29 * u32::from(pixels[i])
                + 128)
                >> 8) as u8;
        }
        writer.WriteBytes(&row).ok()?;
    }
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer().ok()?,
        BitmapPixelFormat::Gray8,
        out_w as i32,
        out_h as i32,
    )
    .ok()?;
    let lines = engine
        .RecognizeAsync(&bitmap)
        .ok()?
        .join()
        .ok()?
        .Lines()
        .ok()?;
    let mut mapping = Mapping::default();
    let count = lines.Size().ok()?;
    for n in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let line = lines.GetAt(n).ok()?;
        if n > 0 {
            mapping.original.push('\n');
        }
        let start = mapping.original.len();
        mapping.original.push_str(&line.Text().ok()?.to_string());
        let end = mapping.original.len();
        if n < 2048
            && end <= 98_304
            && start < end
            && let Some(bounds) = line_bounds(&line, rect, out_w, out_h)
        {
            mapping.lines.push((bounds, start..end));
        }
    }
    // Always retain the complete editable paragraph on dense pages.
    if mapping.original.len() > 98_304 || count > 2048 {
        mapping.lines.clear();
    }
    Some(mapping)
}
