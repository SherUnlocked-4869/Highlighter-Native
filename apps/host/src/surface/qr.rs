//! Decode only the cropped, occlusion-preserving DIB received by the result
//! process. Keep one grayscale candidate at a time, never upload a frame.
use super::*;

pub(super) fn start(hwnd: HWND) {
    if !crate::settings::enabled(crate::settings::OCR) {
        crate::tools::surface_notice("请在「通用 → 功能模块」启用文本识别");
        return;
    }
    split::qr(hwnd);
}

pub fn decode_qr(width: u32, height: u32, bgra: &[u8]) -> Option<(String, Option<String>)> {
    let (w, h) = (width as usize, height as usize);
    if w.min(h) < 7 || w.checked_mul(h)?.checked_mul(4)? != bgra.len() {
        return None;
    }
    let max = w.max(h) as f64;
    let base = (2400.0 / max).min(1.);
    let enlarged = (900.0 / w.min(h) as f64).min(3.).min(2400.0 / max);
    for scale in [Some(base), (enlarged > 1.15).then_some(enlarged)]
        .into_iter()
        .flatten()
    {
        let sw = ((w as f64 * scale).round() as usize).max(1);
        let sh = ((h as f64 * scale).round() as usize).max(1);
        if sw.min(sh) < 20 {
            continue;
        }
        for (contrast, invert) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(sw, sh, |x, y| {
                let offset = ((h - 1 - y * h / sh) * w + x * w / sw) * 4;
                let p = &bgra[offset..offset + 3];
                let gray = (29 * p[0] as i32 + 150 * p[1] as i32 + 77 * p[2] as i32 + 128) >> 8;
                let value = if contrast {
                    ((gray - 128) * 165 / 100 + 128).clamp(0, 255)
                } else {
                    gray
                } as u8;
                if invert { 255 - value } else { value }
            });
            for grid in prepared.detect_grids() {
                if let Ok((_, text)) = grid.decode()
                    && !text.is_empty()
                    && !text.contains('\0')
                {
                    let link = url::Url::parse(text.trim())
                        .ok()
                        .filter(|u| {
                            matches!(u.scheme(), "https" | "http")
                                && u.has_host()
                                && u.username().is_empty()
                                && u.password().is_none()
                                && !text.trim().contains(char::is_control)
                        })
                        .map(String::from);
                    return Some((text, link));
                }
            }
        }
    }
    None
}
