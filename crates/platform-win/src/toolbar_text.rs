//! Grayscale glyph coverage for the selection and screenshot toolbars.
//! Only the label is supersampled. Layout and hit testing use physical pixels.
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

pub fn scale(font_height: i32) -> i32 {
    match font_height {
        ..=26 => 4,
        27..=52 => 2,
        _ => 1,
    }
}

// All channels in a black-and-white glyph mask have the same intensity.
// Use just one, ignoring the unused high byte written by GDI.
#[inline]
pub fn coverage(pixels: &[u32], stride: usize, scale: usize, x: usize, y: usize) -> f32 {
    let start = (y * stride + x) * scale;
    let mut sum = 0;
    for dy in 0..scale {
        let offset = start + dy * stride;
        sum += pixels[offset..offset + scale]
            .iter()
            .map(|p| p & 255)
            .sum::<u32>();
    }
    sum as f32 / (255 * scale * scale) as f32
}

/// A reusable white-on-black mask. It owns a separate DC so drawing a
/// label cannot disturb an editor tile's viewport, clip or selected bitmap.
pub struct Mask {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

/// A flushed mask can be read for software compositing or consumed by
/// AlphaBlend once. Drawing the next label invalidates the previous pixels.
pub struct Glyphs<'a> {
    mask: &'a mut Mask,
    width: i32,
    height: i32,
}

impl Drop for Mask {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

impl Mask {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > 8 * 1024 * 1024 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            let mask = Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            };
            if bits.is_null()
                || SetBkMode(dc, TRANSPARENT as _) == 0
                || SetTextColor(dc, 0xffffff) == CLR_INVALID
            {
                return None;
            }
            Some(mask)
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    /// # Safety
    /// The font must be valid for this call and sized for the supersampled rect.
    pub unsafe fn draw(
        &mut self,
        font: HFONT,
        text: &[u16],
        flags: DRAW_TEXT_FORMAT,
        width: i32,
        height: i32,
    ) -> Option<Glyphs<'_>> {
        if width <= 0 || height <= 0 || width > self.width || height > self.height {
            return None;
        }
        let mut rect = RECT {
            right: width,
            bottom: height,
            ..Default::default()
        };
        let text = text.strip_suffix(&[0]).unwrap_or(text);
        let count = i32::try_from(text.len()).ok()?;
        let flags = (flags | DT_NOPREFIX) & !(DT_MODIFYSTRING | DT_NOCLIP | DT_CALCRECT);
        unsafe {
            let old = SelectObject(self.dc, font);
            if old.is_null() {
                return None;
            }
            let ok = PatBlt(self.dc, 0, 0, width, height, BLACKNESS) != 0
                && DrawTextW(self.dc, text.as_ptr(), count, &mut rect, flags) != 0;
            SelectObject(self.dc, old);
            if GdiFlush() == 0 || !ok {
                return None;
            }
            Some(Glyphs {
                mask: self,
                width,
                height,
            })
        }
    }
}

impl Glyphs<'_> {
    pub fn pixels(&self) -> &[u32] {
        unsafe {
            std::slice::from_raw_parts(self.mask.bits, (self.mask.width * self.height) as usize)
        }
    }

    /// Composite the last drawn mask as premultiplied BGRA. The source and
    /// destination are the same physical size. GDI applies the target clip.
    ///
    /// # Safety
    /// The target must be a valid DC on this thread.
    pub unsafe fn blend(self, target: HDC, rect: RECT, rgb: u32, scale: i32) -> bool {
        let (w, h) = (
            rect.right.saturating_sub(rect.left),
            rect.bottom.saturating_sub(rect.top),
        );
        if !(1..=4).contains(&scale)
            || w <= 0
            || h <= 0
            || w.checked_mul(scale) != Some(self.width)
            || h.checked_mul(scale) != Some(self.height)
        {
            return false;
        }
        let stride = self.mask.width as usize;
        unsafe {
            let pixels =
                std::slice::from_raw_parts_mut(self.mask.bits, stride * self.height as usize);
            // Compact into the top left in scan order. Each write is at or
            // behind the first sample of the block we just finished reading.
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let a = (coverage(pixels, stride, scale as usize, x, y) * 255. + 0.5) as u32;
                    let channel = |shift: u32| ((((rgb >> shift) & 255) * a + 127) / 255) << shift;
                    pixels[y * stride + x] = (a << 24) | channel(16) | channel(8) | channel(0);
                }
            }
            AlphaBlend(
                target,
                rect.left,
                rect.top,
                w,
                h,
                self.mask.dc,
                0,
                0,
                w,
                h,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            ) != 0
        }
    }
}
