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
pub(crate) struct Packed {
    handle: HGLOBAL,
    bytes: usize,
}
// An owned, unlocked GlobalAlloc block with no retained DC or pixel
// pointers. Moving it transfers exclusive ownership to the PNG worker.
unsafe impl Send for Packed {}
impl Drop for Packed {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                GlobalFree(self.handle);
            }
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
    pub(crate) fn inspect<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
        unsafe {
            let ptr = GlobalLock(self.handle);
            if ptr.is_null() {
                return None;
            }
            let _guard = Locked(self.handle);
            Some(read(std::slice::from_raw_parts(ptr.cast(), self.bytes)))
        }
    }
    pub(super) fn publish(
        mut self,
        hwnd: HWND,
        prior: (u32, HWND),
        private: bool,
    ) -> Result<(), &'static str> {
        unsafe {
            if hwnd.is_null() || !session::foreground(hwnd) {
                return Err("窗口已切换，未复制");
            }
            let policy = platform_win::ClipboardPolicy::prepare(private)?;
            if OpenClipboard(hwnd) == 0 {
                return Err("无法打开剪贴板，未复制");
            }
            publish_locked(
                &mut self.handle,
                GetOpenClipboardWindow() == hwnd
                    && prior == (GetClipboardSequenceNumber(), GetClipboardOwner())
                    && session::foreground(hwnd),
                || EmptyClipboard() != 0,
                |handle| {
                    policy.publish(hwnd, || {
                        session::foreground(hwnd) && !SetClipboardData(CF_DIB, handle).is_null()
                    })
                },
                || CloseClipboard() != 0,
            )
        }
    }
}

fn publish_locked(
    handle: &mut HGLOBAL,
    unchanged: bool,
    clear: impl FnOnce() -> bool,
    write: impl FnOnce(HGLOBAL) -> Result<(), &'static str>,
    close: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    let cleared = unchanged && clear();
    let result = if !unchanged {
        Err("窗口或剪贴板已变，未复制")
    } else if !cleared {
        Err("无法清空剪贴板，未复制")
    } else {
        write(*handle)
    };
    if result.is_ok() {
        // SetClipboardData already transferred the allocation to Windows,
        // even when CloseClipboard subsequently fails.
        *handle = null_mut();
    }
    if close() {
        result
    } else if result.is_ok() {
        Err("图片已写入，剪贴板关闭失败")
    } else if cleared {
        Err("未复制，写入和关闭失败")
    } else {
        Err("未复制，剪贴板关闭失败")
    }
}

#[test]
fn editor_dib_transfer() {
    const DENIED: &str = "剪贴板已清空，排除标记失败，未复制";
    for (unchanged, clear, write, close, expected) in [
        (false, true, true, true, Err("窗口或剪贴板已变，未复制")),
        (true, false, true, true, Err("无法清空剪贴板，未复制")),
        (true, false, true, false, Err("未复制，剪贴板关闭失败")),
        (true, true, false, true, Err(DENIED)),
        (true, true, false, false, Err("未复制，写入和关闭失败")),
        (true, true, true, false, Err("图片已写入，剪贴板关闭失败")),
        (true, true, true, true, Ok(())),
    ] {
        let mut marker = 0u8;
        let mut handle = (&raw mut marker).cast();
        let (mut tried_clear, mut tried_write, mut tried_close) = (false, false, false);
        let result = publish_locked(
            &mut handle,
            unchanged,
            || {
                tried_clear = true;
                clear
            },
            |_| {
                tried_write = true;
                write.then_some(()).ok_or(DENIED)
            },
            || {
                tried_close = true;
                close
            },
        );
        assert_eq!(result, expected);
        assert_eq!(
            (tried_clear, tried_write, tried_close),
            (unchanged, unchanged && clear, true)
        );
        assert_eq!(handle.is_null(), unchanged && clear && write);
    }
}
