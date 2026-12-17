//! Local OCR has no network or clipboard access. All boxes use physical pixels
//! in the original image, with exclusive right and bottom edges.
mod image;
mod options;
mod paddle;
#[path = "../../ocr/src/protocol.rs"]
mod protocol;
mod resources;
mod windows_ocr;

pub use image::Image;
pub(crate) use options::KEY;
pub use options::Options;
pub(crate) use paddle::{refresh, status};
pub use resources::{Backend, backend};
use std::sync::atomic::{AtomicBool, Ordering};

pub type Result<T> = std::result::Result<T, &'static str>;

pub struct Line {
    pub text: String,
    pub bounds: Option<[u32; 4]>,
}

fn allowed(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("识别已取消")
    } else if !crate::settings::enabled(crate::settings::OCR) {
        Err("请在「通用 → 功能模块」启用文本识别")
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
    Image::bgra(w, h, pixels, bottom_up, [0, 0, w, h], cancel)?.read(cancel, windows_ocr::words)
}

impl Image {
    pub fn recognize(&self, cancel: &AtomicBool) -> Result<Vec<Line>> {
        self.read(cancel, windows_ocr::recognize)
    }

    fn read(
        &self,
        cancel: &AtomicBool,
        fallback: fn(&Image, &AtomicBool) -> Result<Vec<Line>>,
    ) -> Result<Vec<Line>> {
        allowed(cancel)?;
        let lines = match paddle::recognize(self, cancel) {
            Some(result) => result?,
            None => {
                allowed(cancel)?;
                fallback(self, cancel)?
            }
        };
        allowed(cancel)?;
        Ok(lines)
    }
}
