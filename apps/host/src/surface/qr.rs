//! Decode only the cropped, occlusion-preserving DIB received by the result
//! process. Keep one grayscale candidate at a time, never upload a frame.
use super::*;

pub(super) fn start(hwnd: HWND) {
    if !crate::settings::enabled(crate::settings::OCR) {
        crate::tools::surface_notice("请在「设置 → 文字识别」启用文字识别");
        return;
    }
    split::qr(hwnd);
}

mod scan;
pub use scan::{QrCode, QrScan};

/// Legacy single-result API. A poster with multiple choices must go through
/// the position picker rather than silently acting on the first grid.
pub fn decode_qr(width: u32, height: u32, bgra: &[u8]) -> Option<(String, Option<String>)> {
    let scan = QrScan::read(
        width,
        height,
        bgra,
        &std::sync::atomic::AtomicBool::new(false),
    )?;
    if let [code] = scan.codes.as_slice()
        && !code.conflict
    {
        return Some((code.text.clone(), code.link.clone()));
    }
    None
}
