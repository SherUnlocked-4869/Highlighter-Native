//! Local OCR has no network or clipboard access. All boxes use physical pixels
//! in the original image, with exclusive right and bottom edges.
mod image;
mod options;
mod order;
mod paddle;
pub(crate) mod privacy;
#[path = "../../ocr/src/protocol.rs"]
mod protocol;
mod resources;
mod windows_ocr;

pub use image::Image;
#[cfg(test)]
pub(crate) fn ordered_sample(lines: Vec<Line>) -> Vec<Line> {
    order::finalize(lines)
}
pub(crate) use options::KEY;
pub use options::Options;
pub(crate) use paddle::{refresh, status};
pub use resources::{Backend, backend};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_ocr::Output;

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone)]
pub struct Line {
    pub text: String,
    pub bounds: Option<[u32; 4]>,
}

fn allowed(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("识别已取消")
    } else if !crate::settings::enabled(crate::settings::OCR) {
        Err("请在「设置 → 文字识别」启用文字识别")
    } else {
        Ok(())
    }
}

pub fn recognize_bgra(
    w: u32,
    h: u32,
    pixels: &[u8],
    bottom_up: bool,
    region: [u32; 4],
    cancel: &AtomicBool,
) -> Result<Vec<Line>> {
    allowed(cancel)?;
    Image::bgra(w, h, pixels, bottom_up, region, cancel)?.recognize(cancel)
}

// Paddle's localized text blocks are used directly. On Windows, preserve
// individual words so the space between table cells remains available.
pub fn regions_bgra(
    w: u32,
    h: u32,
    pixels: &[u8],
    bottom_up: bool,
    cancel: &AtomicBool,
) -> Result<Vec<Line>> {
    allowed(cancel)?;
    Image::bgra(w, h, pixels, bottom_up, [0, 0, w, h], cancel)?.read(cancel, Output::Words)
}

impl Image {
    // Exercise the Windows fallback on a synthetic single-frame sample
    // without loading preferences or launching the optional Paddle worker.
    #[cfg(test)]
    pub(crate) fn windows_privacy_sample(&self) -> Result<Vec<Line>> {
        windows_ocr::request(
            &self.frames([0; 2])[0],
            &AtomicBool::new(false),
            Output::Privacy,
        )
    }

    pub(crate) fn privacy_regions(
        &self,
        cancel: &AtomicBool,
        rules: crate::settings::PrivacyRules,
    ) -> Result<Vec<[u32; 4]>> {
        use zeroize::Zeroize;
        let mut lines = self.read(cancel, Output::Privacy)?;
        let result = if lines.is_empty() {
            Err("没有识别到文字，原图已保留")
        } else {
            privacy::detect(&lines, rules)
        };
        for line in &mut lines {
            line.text.zeroize();
        }
        allowed(cancel)?;
        result
    }

    pub fn recognize(&self, cancel: &AtomicBool) -> Result<Vec<Line>> {
        self.read(cancel, Output::Lines)
    }

    fn read(&self, cancel: &AtomicBool, output: Output) -> Result<Vec<Line>> {
        allowed(cancel)?;
        let frames = self.frames(Options::load().recognition_key());
        // Keep the engine, options and output budget consistent across the
        // whole crop. Never append a Windows suffix to partial Paddle output.
        'engine: for windows in [false, true] {
            let (count, limit, error) = match output {
                Output::Words | Output::Privacy if windows => (
                    windows_ocr::MAX_WORDS,
                    windows_ocr::MAX_WORD_BYTES,
                    if matches!(output, Output::Privacy) {
                        "文字过多，请缩小识字范围"
                    } else {
                        "表格过大，请缩小识别范围"
                    },
                ),
                _ => (
                    protocol::MAX_LINES,
                    protocol::MAX_BYTES,
                    "文字过多，请缩小识字范围",
                ),
            };
            let mut bytes = 0;
            let mut lines = Vec::new();
            for frame in &frames {
                allowed(cancel)?;
                let batch = if windows {
                    windows_ocr::request(frame, cancel, output)?
                } else if let Some(result) = paddle::recognize(frame, cancel) {
                    result?
                } else {
                    continue 'engine;
                };
                for line in batch {
                    if !frame.owns(line.bounds) {
                        continue;
                    }
                    bytes += line.text.len();
                    if !lines.is_empty() && (!windows || matches!(output, Output::Lines)) {
                        bytes += 2;
                    }
                    if lines.len() >= count || bytes > limit {
                        return Err(error);
                    }
                    lines.push(line);
                }
            }
            allowed(cancel)?;
            let lines = if matches!(output, Output::Lines) {
                order::finalize(lines)
            } else {
                lines
            };
            return Ok(lines);
        }
        Err("识字失败，原图已保留")
    }
}
