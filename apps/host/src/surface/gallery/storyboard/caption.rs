//! Render only a narrow opaque caption strip. No screen DC or source bitmap.
use super::LABEL;
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*};

const FAILED: &str = "无法绘制编号或说明，请重试";
const TOO_LONG: &str = "说明须为单行且不超过 40 字，当前宽度不足时请缩短";

pub(super) fn paint(
    dst: &mut [u8],
    stride: usize,
    width: usize,
    number: Option<usize>,
    text: &str,
) -> Result<(), &'static str> {
    if text.chars().take(41).count() > 40
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(TOO_LONG);
    }
    let text = text.trim();
    if number.is_none() && text.is_empty() {
        return Ok(());
    }
    let label = match number {
        Some(n) => format!("{n:02}   {text}"),
        None => text.to_string(),
    };
    let chars: Vec<_> = label.encode_utf16().collect();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as _,
            biWidth: width as i32,
            biHeight: -(LABEL as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // All three handles are owned here. Destroy the private DC first so both
    // selected objects can be released on early exit as well as on success.
    struct Strip(HDC, HBITMAP, HFONT);
    impl Drop for Strip {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    DeleteDC(self.0);
                }
                if !self.1.is_null() {
                    DeleteObject(self.1);
                }
                if !self.2.is_null() {
                    DeleteObject(self.2);
                }
            }
        }
    }
    unsafe {
        let mut bits = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        let mut strip = Strip(dc, null_mut(), null_mut());
        if dc.is_null() {
            return Err(FAILED);
        }
        strip.1 = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        strip.2 = CreateFontW(
            -24,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            windows_sys::core::w!("Microsoft YaHei UI"),
        );
        if strip.1.is_null()
            || bits.is_null()
            || strip.2.is_null()
            || SelectObject(dc, strip.1).is_null()
            || SelectObject(dc, strip.2).is_null()
        {
            return Err(FAILED);
        }
        let mut extent = SIZE::default();
        if GetTextExtentPoint32W(dc, chars.as_ptr(), chars.len() as i32, &mut extent) == 0 {
            return Err(FAILED);
        }
        if extent.cx > width as i32 - 12 || extent.cy > LABEL as i32 {
            return Err(TOO_LONG);
        }
        let count = width * LABEL * 4;
        bits.cast::<u8>().write_bytes(255, count);
        if SetBkMode(dc, TRANSPARENT as i32) == 0
            || SetTextColor(dc, 0x0046321d) == CLR_INVALID
            || TextOutW(
                dc,
                4,
                (LABEL as i32 - extent.cy) / 2,
                chars.as_ptr(),
                chars.len() as i32,
            ) == 0
            || GdiFlush() == 0
        {
            return Err(FAILED);
        }
        // BI_RGB's fourth byte is unspecified after GDI text drawing.
        let src = std::slice::from_raw_parts(bits.cast::<u8>(), count);
        for (y, row) in src.chunks_exact(width * 4).enumerate() {
            let start = y * stride * 4;
            let target = &mut dst[start..start + row.len()];
            target.copy_from_slice(row);
            for channel in target.iter_mut().skip(3).step_by(4) {
                *channel = 255;
            }
        }
    }
    Ok(())
}
