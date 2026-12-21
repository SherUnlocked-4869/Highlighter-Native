//! One local OCR request on the caller's worker thread. No resident engine
//! or extra thread is required to cancel a pending WinRT operation.
use super::{
    Line, Result,
    image::{CANCELLED, Frame},
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::Rect,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::{OcrEngine, OcrLine, OcrResult},
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

const FAILED: &str = "识字失败，原图已保留";
const LIMIT: &str = "文字过多，请缩小识字范围";
const MAX_LINES: u32 = 2048;
const MAX_BYTES: usize = 96 * 1024;
const TABLE_FAILED: &str = "表格识别失败，原图已保留";
const TABLE_LIMIT: &str = "表格过大，请缩小识别范围";
pub(super) const MAX_WORDS: usize = 12_000;
pub(super) const MAX_WORD_BYTES: usize = 262_144;

#[derive(Clone, Copy)]
pub(super) enum Output {
    Lines,
    Words,
    Privacy,
}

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

pub(super) fn request(image: &Frame<'_>, cancel: &AtomicBool, output: Output) -> Result<Vec<Line>> {
    let (failed, too_large) = match output {
        Output::Lines | Output::Privacy => (FAILED, "超过本机识别尺寸限制"),
        Output::Words => (TABLE_FAILED, TABLE_LIMIT),
    };
    check(cancel)?;
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| failed)?;
    }
    let _runtime = Apartment;
    if image.w.max(image.h) > OcrEngine::MaxImageDimension().map_err(|_| failed)? {
        return Err(too_large);
    }
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "未找到可用的 Windows OCR 语言")?;
    check(cancel)?;
    let bitmap = {
        let data = DataWriter::new().map_err(|_| failed)?;
        if image.channels == 1 {
            data.WriteBytes(image.pixels).map_err(|_| failed)?;
        } else {
            // Convert only on fallback, without an extra full-frame copy.
            let mut gray = Vec::with_capacity(32 * 1024);
            for chunk in image.pixels.chunks(3 * 32 * 1024) {
                check(cancel)?;
                gray.clear();
                gray.extend(
                    chunk
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .copied()
                        .map(super::image::luma),
                );
                data.WriteBytes(&gray).map_err(|_| failed)?;
            }
        }
        SoftwareBitmap::CreateCopyFromBuffer(
            &data.DetachBuffer().map_err(|_| failed)?,
            BitmapPixelFormat::Gray8,
            image.w as i32,
            image.h as i32,
        )
        .map_err(|_| failed)?
    };
    check(cancel)?;
    let operation = engine.RecognizeAsync(&bitmap).map_err(|_| failed)?;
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
        return Err(failed);
    }
    let start = Instant::now();
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = operation.Cancel();
            return Err(CANCELLED);
        }
        match receive.recv_timeout(Duration::from_millis(32)) {
            Ok(result) => break result.map_err(|_| failed)?,
            Err(RecvTimeoutError::Timeout) if start.elapsed() < Duration::from_secs(120) => {}
            Err(_) => {
                let _ = operation.Cancel();
                return Err(failed);
            }
        }
    };
    drop(operation);
    drop(bitmap);
    check(cancel)?;
    // Consume all WinRT objects before the worker leaves its apartment.
    let lines = match output {
        Output::Lines => collect_lines(&result, image, cancel)?,
        Output::Words | Output::Privacy => collect_words(&result, image, cancel, output)?,
    };
    check(cancel)?;
    Ok(lines)
}

fn collect_lines(result: &OcrResult, image: &Frame<'_>, cancel: &AtomicBool) -> Result<Vec<Line>> {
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
    Ok(output)
}

// Both table columns and split points rely on gaps within a single OCR line.
fn collect_words(
    result: &OcrResult,
    image: &Frame<'_>,
    cancel: &AtomicBool,
    mode: Output,
) -> Result<Vec<Line>> {
    let privacy = matches!(mode, Output::Privacy);
    let (failed, limit) = if privacy {
        (FAILED, LIMIT)
    } else {
        (TABLE_FAILED, TABLE_LIMIT)
    };
    let lines = result.Lines().map_err(|_| failed)?;
    let mut output = Vec::new();
    let mut bytes = 0usize;
    for i in 0..lines.Size().map_err(|_| failed)? {
        check(cancel)?;
        let words = lines
            .GetAt(i)
            .and_then(|line| line.Words())
            .map_err(|_| failed)?;
        for j in 0..words.Size().map_err(|_| failed)? {
            check(cancel)?;
            let word = words.GetAt(j).map_err(|_| failed)?;
            let rect = word.BoundingRect().map_err(|_| failed)?;
            let bounds = word_bounds(rect, image);
            if bounds.is_none() && !privacy {
                continue;
            }
            let text = word.Text().map_err(|_| failed)?;
            if text.len() > MAX_WORD_BYTES {
                return Err(limit);
            }
            let text = text.to_string();
            if text.trim().is_empty() {
                continue;
            }
            bytes += text.len();
            if bytes > MAX_WORD_BYTES || output.len() >= MAX_WORDS {
                return Err(limit);
            }
            output.push(Line { text, bounds });
        }
    }
    Ok(output)
}

fn word_bounds(rect: Rect, image: &Frame<'_>) -> Option<[u32; 4]> {
    let edges = [rect.X, rect.Y, rect.X + rect.Width, rect.Y + rect.Height];
    image.map_edges(edges.map(f64::from))
}

// Invalid geometry affects only this line's overlay. Keep the text and the
// row index intact for document editing, search and translation.
fn line_bounds(line: &OcrLine, image: &Frame<'_>, cancel: &AtomicBool) -> Option<[u32; 4]> {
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
        let rect = words.GetAt(i).ok()?.BoundingRect().ok()?;
        let [l, t, r, b] = word_bounds(rect, image)?;
        area[0] = area[0].min(l);
        area[1] = area[1].min(t);
        area[2] = area[2].max(r);
        area[3] = area[3].max(b);
    }
    Some(area)
}
