//! A single per-pixel popup frame. Owned by the presentation, never attached
//! to a window as a borrowed pointer. No screen DC or desktop capture.
use crate::MemoryBitmap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

pub struct Layer {
    map: MemoryBitmap,
    size: SIZE,
    bits: *mut u32,
}

impl Layer {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > 8 * 1024 * 1024 {
            return None;
        }
        let (map, bits) = unsafe { MemoryBitmap::dib32(null_mut(), width, height) }?;
        Some(Self {
            map,
            bits,
            size: SIZE {
                cx: width,
                cy: height,
            },
        })
    }

    pub fn dc(&self) -> HDC {
        self.map.dc()
    }
    pub fn size(&self) -> SIZE {
        self.size
    }

    pub fn pixels(&mut self) -> Option<&mut [u32]> {
        // The mapping is top-down and remains selected throughout its
        // lifetime. Finish queued GDI access before changing pixels in place.
        unsafe {
            if GdiFlush() == 0 {
                return None;
            }
            Some(std::slice::from_raw_parts_mut(
                self.bits,
                (self.size.cx * self.size.cy) as usize,
            ))
        }
    }

    /// # Safety
    /// Pass an owned, per-pixel layered window on the current UI thread.
    /// The first update must supply a complete premultiplied frame.
    pub unsafe fn present(&self, hwnd: HWND, dirty: Option<RECT>) -> bool {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let origin = POINT::default();
        unsafe {
            if let Some(r) = dirty
                && r.left >= 0
                && r.top >= 0
                && r.right <= self.size.cx
                && r.bottom <= self.size.cy
                && r.left < r.right
                && r.top < r.bottom
            {
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as _,
                    psize: &self.size,
                    hdcSrc: self.dc(),
                    pptSrc: &origin,
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &r,
                    ..Default::default()
                };
                if UpdateLayeredWindowIndirect(hwnd, &info) != 0 {
                    return true;
                }
            }
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                null(),
                &self.size,
                self.dc(),
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

#[test]
fn isolated_layer_has_a_bounded_top_down_mapping() {
    assert!(Layer::new(0, 5).is_none());
    assert!(Layer::new(4096, 4096).is_none());
    let mut frame = Layer::new(18, 13).unwrap();
    let dc = frame.dc();
    unsafe {
        assert_ne!(SetPixel(dc, 5, 3, 0x214263), CLR_INVALID);
    }
    let pixels = frame.pixels().unwrap();
    assert_eq!(pixels.len(), 18 * 13);
    assert_eq!(pixels[18 * 3 + 5] & 0xffffff, 0x634221);
}
