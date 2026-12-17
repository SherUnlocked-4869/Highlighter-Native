//! Offline simplified Chinese and English recognition, isolated from GPUI
//! and the tray. The parent owns this process via a kill-on-close job.
mod protocol;

use image::{RgbImage, imageops};
use ort::execution_providers::CPUExecutionProvider;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};
use paddle_ocr_rs::{ocr_lite::OcrLite, ocr_result::Point};
use protocol::*;
use std::io::{self, Read, Write};

const DETECTOR_EDGE: u32 = 2048;

fn session(builder: SessionBuilder) -> Result<SessionBuilder, ort::Error> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    // Do not retain a detector-sized CPU arena in the idle process.
    builder
        .with_execution_providers([CPUExecutionProvider::default()
            .with_arena_allocator(false)
            .build()])?
        .with_optimization_level(GraphOptimizationLevel::Level3)?
        .with_intra_threads(threads)?
        .with_inter_threads(1)?
        .with_memory_pattern(false)
}

fn engine() -> Option<OcrLite> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?;
    // Never pick a DLL via PATH, ORT_DYLIB_PATH or the caller's workdir.
    ort::init_from(root.join("hl-onnxruntime.dll").to_str()?)
        .with_telemetry(false)
        .commit()
        .ok()?;
    let mut engine = OcrLite::new();
    engine
        .init_models_custom(
            root.join("hl-ocr-det.onnx").to_str()?,
            root.join("hl-ocr-cls.onnx").to_str()?,
            root.join("hl-ocr-rec.onnx").to_str()?,
            session,
        )
        .ok()?;
    Some(engine)
}

// Match the original small-image boost. Bound the enlarged canvas, then
// undo the exact rounded X/Y scales separately when placing the text.
fn prepare(pixels: Vec<u8>, w: u32, h: u32, channels: u8) -> Option<RgbImage> {
    let scale = 1.5_f64
        .min(f64::from(DETECTOR_EDGE) / f64::from(w.max(h)))
        .min((2_000_000. / f64::from(w * h)).sqrt());
    let image = match channels {
        1 => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, pixels)?),
        3 => image::DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, pixels)?),
        _ => return None,
    };
    let image = if scale > 1.001 {
        let grow = |n| (f64::from(n) * scale).round() as u32;
        image.resize_exact(grow(w), grow(h), imageops::FilterType::CatmullRom)
    } else {
        image
    };
    Some(image.into_rgb8())
}

fn bounds(points: &[Point], w: u32, h: u32, image: &RgbImage) -> Option<[u32; 4]> {
    if points.len() != 4 {
        return None;
    }
    let (iw, ih) = image.dimensions();
    let (mut left, mut top, mut right, mut bottom) = (iw, ih, 0, 0);
    for point in points {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x.min(iw));
        bottom = bottom.max(point.y.min(ih));
    }
    (left < right && top < bottom).then(|| {
        [
            left * w / iw,
            top * h / ih,
            (right * w).div_ceil(iw),
            (bottom * h).div_ceil(ih),
        ]
    })
}

fn recognize(engine: &mut OcrLite, input: &mut impl Read) -> Option<Reply> {
    let mut header = [0; 11];
    input.read_exact(&mut header).ok()?;
    let w = u32::from_le_bytes(header[..4].try_into().ok()?);
    let h = u32::from_le_bytes(header[4..8].try_into().ok()?);
    if !(3..=MAX_SIDE).contains(&w)
        || !(3..=MAX_SIDE).contains(&h)
        || header[8] > 1
        || header[9] > 100
        || !matches!(header[10], 1 | 3)
        || w * h * u32::from(header[10]) > MAX_INPUT
    {
        return None;
    }
    let mut pixels = vec![0; (w * h * u32::from(header[10])) as usize];
    input.read_exact(&mut pixels).ok()?;
    let image = prepare(pixels, w, h, header[10])?;
    let result = engine
        .detect_angle_rollback(
            &image,
            50,
            DETECTOR_EDGE,
            0.5,
            0.3,
            1.6,
            header[8] == 1,
            false,
            0.9,
        )
        .ok()?;
    let min = f32::from(header[9]) / 100.;
    let mut rows = Vec::new();
    let mut bytes = 0;
    for block in result.text_blocks {
        let text = block.text.trim();
        if text.is_empty() || !block.text_score.is_finite() || block.text_score < min {
            continue;
        }
        bytes += text.len() + if rows.is_empty() { 0 } else { 2 };
        if rows.len() == MAX_LINES || bytes > MAX_BYTES {
            return Some(Reply::TooLong);
        }
        rows.push(Row {
            text: text.to_owned(),
            bounds: bounds(&block.box_points, w, h, &image),
        });
    }
    Some(Reply::Text(rows))
}

fn serve() -> Option<()> {
    if std::env::args_os().nth(1)? != ARG {
        return None;
    }
    let mut engine = engine()?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    output.write_all(READY).ok()?;
    output.flush().ok()?;
    while let Some(reply) = recognize(&mut engine, &mut input) {
        let data = serde_json::to_vec(&reply).ok()?;
        if data.len() > MAX_REPLY {
            return None;
        }
        output.write_all(&(data.len() as u32).to_le_bytes()).ok()?;
        output.write_all(&data).ok()?;
        output.flush().ok()?;
    }
    Some(())
}

fn main() {
    // Closing the pipe is the only error signal. No image or text in logs.
    std::panic::set_hook(Box::new(|_| {}));
    let _ = serve();
}
