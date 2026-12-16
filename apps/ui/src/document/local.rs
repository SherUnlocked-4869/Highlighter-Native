//! Offline document editing starts with a best-effort, per-region OCR pass.
use super::*;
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

pub(super) fn read(
    width: u32,
    height: u32,
    pixels: &[u8],
    rect: Rect,
    cancel: &AtomicBool,
) -> Option<String> {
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
    let mut text = String::new();
    for n in 0..lines.Size().ok()? {
        if n > 0 {
            text.push('\n');
        }
        text.push_str(&lines.GetAt(n).ok()?.Text().ok()?.to_string());
    }
    Some(text)
}
