//! One local OCR request on the caller's worker thread. No resident engine
//! or extra thread is required to cancel a pending WinRT operation.
use super::{Image, Line, Result, image::CANCELLED};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::{OcrEngine, OcrLine},
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

const FAILED: &str = "识字失败，原图已保留";
const LIMIT: &str = "文字过多，请缩小识字范围";
const MAX_LINES: u32 = 2048;
const MAX_BYTES: usize = 96 * 1024;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

pub(super) fn recognize(image: &Image, cancel: &AtomicBool) -> Result<Vec<Line>> {
    check(cancel)?;
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| FAILED)?;
    }
    let _runtime = Apartment;
    if image.w.max(image.h) > OcrEngine::MaxImageDimension().map_err(|_| FAILED)? {
        return Err("超过本机识别尺寸限制");
    }
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "未找到可用的 Windows OCR 语言")?;
    check(cancel)?;
    let bitmap = {
        let data = DataWriter::new().map_err(|_| FAILED)?;
        data.WriteBytes(&image.pixels).map_err(|_| FAILED)?;
        SoftwareBitmap::CreateCopyFromBuffer(
            &data.DetachBuffer().map_err(|_| FAILED)?,
            BitmapPixelFormat::Gray8,
            image.w as i32,
            image.h as i32,
        )
        .map_err(|_| FAILED)?
    };
    check(cancel)?;
    let operation = engine.RecognizeAsync(&bitmap).map_err(|_| FAILED)?;
    // Completion may run inline. One buffered receipt lets it return even
    // before we start waiting, or after cancellation drops the receiver.
    let (send, receive) = mpsc::sync_channel(1);
    if operation
        .when(move |result| {
            let _ = send.try_send(result);
        })
        .is_err()
    {
        let _ = operation.Cancel();
        return Err(FAILED);
    }
    let start = Instant::now();
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = operation.Cancel();
            return Err(CANCELLED);
        }
        match receive.recv_timeout(Duration::from_millis(32)) {
            Ok(result) => break result.map_err(|_| FAILED)?,
            Err(RecvTimeoutError::Timeout) if start.elapsed() < Duration::from_secs(120) => {}
            Err(_) => {
                let _ = operation.Cancel();
                return Err(FAILED);
            }
        }
    };
    drop(operation);
    drop(bitmap);
    check(cancel)?;
    let lines = result.Lines().map_err(|_| FAILED)?;
    let count = lines.Size().map_err(|_| FAILED)?;
    if count > MAX_LINES {
        return Err(LIMIT);
    }
    let mut output = Vec::with_capacity(count as usize);
    let mut bytes = 0usize;
    for i in 0..count {
        check(cancel)?;
        let line = lines.GetAt(i).map_err(|_| FAILED)?;
        let text = line.Text().map_err(|_| FAILED)?;
        if text.len() > MAX_BYTES {
            return Err(LIMIT);
        }
        let text = text.to_string();
        if text.trim().is_empty() {
            continue;
        }
        if text.contains('\0') {
            return Err("文字过长或格式异常");
        }
        if !output.is_empty() {
            bytes += 2; // The pin's plain-text view joins lines with CRLF.
        }
        bytes += text.len();
        if bytes > MAX_BYTES {
            return Err(LIMIT);
        }
        let bounds = line_bounds(&line, image, cancel);
        output.push(Line { text, bounds });
    }
    check(cancel)?;
    Ok(output)
}

// Invalid geometry affects only this line's overlay. Keep the text and the
// row index intact for document editing, search and translation.
fn line_bounds(line: &OcrLine, image: &Image, cancel: &AtomicBool) -> Option<[u32; 4]> {
    let words = line.Words().ok()?;
    let count = words.Size().ok()?;
    if !(1..=4096).contains(&count) {
        return None;
    }
    let mut area = [u32::MAX, u32::MAX, 0, 0];
    for i in 0..count {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let word = words.GetAt(i).ok()?.BoundingRect().ok()?;
        let edges = [word.X, word.Y, word.X + word.Width, word.Y + word.Height];
        let [l, t, r, b] = image.map_edges(edges.map(f64::from))?;
        area[0] = area[0].min(l);
        area[1] = area[1].min(t);
        area[2] = area[2].max(r);
        area[3] = area[3].max(b);
    }
    Some(area)
}
