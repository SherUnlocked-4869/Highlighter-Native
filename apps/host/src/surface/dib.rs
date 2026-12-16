//! A single cropped, bottom-up 32-bit clipboard DIB. Keep packing and
//! publication separate so the lab can check the exact bytes without publishing.
use super::*;

const CF_DIB: u32 = 8;
const MOVEABLE_ZEROED: u32 = 0x42;
const HEADER: usize = size_of::<BITMAPINFOHEADER>();
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    fn GlobalLock(h: HGLOBAL) -> *mut std::ffi::c_void;
    fn GlobalUnlock(h: HGLOBAL) -> i32;
}

struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}
// Source pixels, independent of monitor scale. No font allocation until the
// first annotation, and no per-paint font creation.
thread_local! {
    static FONT:Font=Font(unsafe{CreateFontW(-18,0,0,0,400,0,0,0,DEFAULT_CHARSET.into(),0,0,ANTIALIASED_QUALITY.into(),0,w!("Microsoft YaHei UI"))});
}
pub(super) fn select_caption_font(dc: HDC) {
    FONT.with(|font| unsafe {
        if !font.0.is_null() {
            SelectObject(dc, font.0);
        }
    });
}

struct Raster {
    dc: HDC,
    bmp: HBITMAP,
}
impl Drop for Raster {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bmp);
        }
    }
}
struct Locked(HGLOBAL);
impl Drop for Locked {
    fn drop(&mut self) {
        unsafe {
            GlobalUnlock(self.0);
        }
    }
}
pub(super) struct Packed {
    handle: HGLOBAL,
    bytes: usize,
}
impl Drop for Packed {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.handle);
        }
    }
}
impl Packed {
    pub(super) fn render(canvas: &Canvas) -> Option<Self> {
        let Area { w, h, .. } = canvas.selection;
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 33_554_432 {
            return None;
        }
        let count = (w * h) as usize;
        let size = HEADER + count * 4;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: HEADER as _,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 32,
                biSizeImage: (count * 4) as _,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = null_mut();
            let raster = Raster {
                dc: CreateCompatibleDC(canvas.dc),
                bmp: CreateDIBSection(canvas.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0),
            };
            if raster.dc.is_null() || raster.bmp.is_null() || bits.is_null() {
                return None;
            }
            let old = SelectObject(raster.dc, raster.bmp);
            if old.is_null() {
                return None;
            }
            let ok = canvas.draw(raster.dc, true);
            SelectObject(raster.dc, old);
            if !ok || GdiFlush() == 0 {
                return None;
            }
            let handle = GlobalAlloc(MOVEABLE_ZEROED, size);
            if handle.is_null() {
                return None;
            }
            let packed = Self {
                handle,
                bytes: size,
            };
            let ptr = GlobalLock(handle).cast::<u8>();
            if ptr.is_null() {
                return None;
            }
            let _guard = Locked(handle);
            ptr.cast::<BITMAPINFOHEADER>().write(info.bmiHeader);
            let pixels = ptr.add(HEADER).cast::<u32>();
            // GDI may clear the high byte when drawing text or lines.
            for i in 0..count {
                pixels
                    .add(i)
                    .write(bits.cast::<u32>().add(i).read() | 0xff000000);
            }
            Some(packed)
        }
    }
    pub(super) fn inspect<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
        unsafe {
            let ptr = GlobalLock(self.handle);
            if ptr.is_null() {
                return None;
            }
            let _guard = Locked(self.handle);
            Some(read(std::slice::from_raw_parts(ptr.cast(), self.bytes)))
        }
    }
    pub(super) fn publish(self, hwnd: HWND, prior: (u32, HWND)) {
        unsafe {
            if GetForegroundWindow() != hwnd || OpenClipboard(hwnd) == 0 {
                return;
            }
            let ok = prior == (GetClipboardSequenceNumber(), GetClipboardOwner())
                && GetForegroundWindow() == hwnd
                && EmptyClipboard() != 0
                && !SetClipboardData(CF_DIB, self.handle).is_null();
            CloseClipboard();
            if ok {
                std::mem::forget(self);
            }
        }
    }
}
