//! Render one cropped bottom-up 32-bit DIB section. Only the clipboard
//! needs a separate packed block with its own header and opaque pixels.
use super::*;

const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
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

struct MemoryDc(HDC);
impl Drop for MemoryDc {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                DeleteDC(self.0);
            }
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
        if !self.handle.is_null() {
            unsafe {
                GlobalFree(self.handle);
            }
        }
    }
}

pub(crate) struct Snapshot {
    bmp: HBITMAP,
    bits: *const u8,
    header: BITMAPINFOHEADER,
    pub(super) alpha: bool,
}
// SAFETY: render returns only after deselection, GdiFlush and deletion of the
// private memory DC. No GDI operation or other owner retains this bitmap.
// The pixel slice borrows the sole owner, which can be moved but not shared.
unsafe impl Send for Snapshot {}
impl Drop for Snapshot {
    fn drop(&mut self) {
        if self.bmp.is_null() {
            return; // transferred to a pin
        }
        let deleted = unsafe { DeleteObject(self.bmp) } != 0;
        if !deleted {
            eprintln!("could not release cropped bitmap");
        }
        #[cfg(test)]
        assert!(deleted, "DeleteObject failed for a detached DIB");
    }
}

#[derive(Clone, Copy)]
enum Content {
    Render,
    Finished,
    Recognition,
    PinRegion(Area),
}

impl Snapshot {
    pub(super) fn render(canvas: &Canvas) -> Option<Self> {
        Self::build(canvas, Content::Render)
    }

    pub(super) fn finished(canvas: &Canvas) -> Option<Self> {
        Self::build(canvas, Content::Finished)
    }

    pub(super) fn marked(canvas: &Canvas) -> Option<Self> {
        if !canvas.pinned {
            return None;
        }
        let image = Self::render(canvas)?;
        unsafe {
            let dc = MemoryDc(CreateCompatibleDC(canvas.dc));
            if dc.0.is_null() {
                return None;
            }
            let old = SelectObject(dc.0, image.bmp);
            if old.is_null() {
                return None;
            }
            let drawn = ocr::paint_marked(dc.0, canvas);
            let detached = SelectObject(dc.0, old) == image.bmp;
            if !drawn || !detached || GdiFlush() == 0 {
                return None;
            }
        }
        Some(image)
    }

    pub(super) fn region(canvas: &Canvas, area: Area) -> Option<Self> {
        let r = canvas.selection;
        if !canvas.pinned
            || area.x < 0
            || area.y < 0
            || area.w < 1
            || area.h < 1
            || area.x + area.w > r.w
            || area.y + area.h > r.h
        {
            return None;
        }
        // Copy the pin's already flattened pixels straight into the job DIB.
        // A second full-size canvas is especially expensive on long captures.
        Self::build(
            canvas,
            Content::PinRegion(Area {
                x: area.x + r.x,
                y: area.y + r.y,
                ..area
            }),
        )
    }

    pub(super) fn recognition(canvas: &Canvas) -> Option<Self> {
        Self::build(canvas, Content::Recognition)
    }

    fn build(canvas: &Canvas, content: Content) -> Option<Self> {
        let finished = matches!(content, Content::Finished);
        let crop = match content {
            Content::PinRegion(area) => area,
            _ => canvas.selection,
        };
        let decorate = finished && canvas.editor.output.enabled && !canvas.pinned;
        let plan = if decorate {
            canvas.editor.output
        } else {
            output_style::Style::default()
        }
        .plan(crop);
        let (w, h) = (plan.w, plan.h);
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 33_554_432 {
            return None;
        }
        let count = (w * h) as usize;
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
            let bmp = CreateDIBSection(canvas.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() {
                return None;
            }
            let image = Self {
                bmp,
                bits: bits.cast::<u8>(),
                header: info.bmiHeader,
                alpha: finished && (canvas.premultiplied || (decorate && !plan.overflow)),
            };
            if bits.is_null() {
                return None;
            }
            // BI_RGB does not guarantee that every GDI primitive sets the X
            // byte. Initialize all bytes before exposing the frame to the pipe.
            bits.cast::<u8>().write_bytes(0, count * 4);
            // Declared after image so failure paths drop the DC first.
            let mut dc = MemoryDc(CreateCompatibleDC(canvas.dc));
            if dc.0.is_null() {
                return None;
            }
            let old = SelectObject(dc.0, bmp);
            if old.is_null() {
                return None;
            }
            // Annotation painting sets the viewport relative to the crop.
            // Offset the window origin so both the base and edits land in
            // the same content rectangle, without a second full-size image.
            let drawn = (!decorate
                || SetWindowOrgEx(dc.0, -plan.content.x, -plan.content.y, null_mut()) != 0)
                && match content {
                    Content::PinRegion(_) | Content::Recognition => {
                        BitBlt(dc.0, 0, 0, w, h, canvas.dc, crop.x, crop.y, SRCCOPY) != 0
                            && (matches!(content, Content::PinRegion(_))
                                || canvas.editor.mask_source(dc.0, canvas.dc, crop))
                    }
                    Content::Render | Content::Finished => canvas.draw(dc.0, true),
                };
            if drawn && finished && !canvas.pinned {
                canvas.stamp_pointer(dc.0);
            }
            let detached = SelectObject(dc.0, old) == bmp;
            let flushed = GdiFlush() != 0;
            if !drawn || !detached || !flushed || DeleteDC(dc.0) == 0 {
                return None;
            }
            dc.0 = null_mut();
            let data = std::slice::from_raw_parts_mut(bits.cast::<u8>(), count * 4);
            if decorate && !plan.overflow {
                plan.decorate(data);
            } else if canvas.premultiplied {
                for p in data.as_chunks_mut::<4>().0 {
                    let a = p[3] as u32;
                    if a == 255 {
                        continue;
                    }
                    for v in &mut p[..3] {
                        *v = if !finished {
                            (u32::from(*v) + 255 - a).min(255) as u8
                        } else if a > 0 {
                            ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8
                        } else {
                            0
                        };
                    }
                    if !finished {
                        p[3] = 255;
                    }
                }
            }
            Some(image)
        }
    }

    pub(super) fn into_pin(mut self, source: &Canvas) -> Option<Canvas> {
        let plan = source.editor.output.plan(source.selection);
        let a = source.selection;
        let screen = Area {
            x: source.screen.x + a.x - plan.content.x,
            y: source.screen.y + a.y - plan.content.y,
            w: self.header.biWidth,
            h: self.header.biHeight,
        };
        unsafe {
            if self.alpha {
                let bytes = std::slice::from_raw_parts_mut(
                    self.bits.cast_mut(),
                    self.header.biSizeImage as usize,
                );
                for pixel in bytes.as_chunks_mut::<4>().0 {
                    let a = pixel[3] as u32;
                    if a != 255 {
                        for v in &mut pixel[..3] {
                            *v = ((u32::from(*v) * a + 127) / 255) as u8;
                        }
                    }
                }
            }
            let dc = CreateCompatibleDC(source.dc);
            if dc.is_null() {
                return None;
            }
            let old = SelectObject(dc, self.bmp);
            if old.is_null() {
                DeleteDC(dc);
                return None;
            }
            let bmp = std::mem::replace(&mut self.bmp, null_mut());
            Some(Canvas {
                dc,
                bmp,
                old,
                screen,
                selection: Area {
                    x: 0,
                    y: 0,
                    ..screen
                },
                zoom: zoom::Zoom::default(),
                notices: Notices::default(),
                anchor: None,
                smart: None,
                editor: Editor::default(),
                output_panel: None,
                premultiplied: self.alpha,
                editing: true,
                pinned: true,
                pass: pin::Mode::default(),
                caption: vec![],
                paints: 0,
            })
        }
    }

    pub(super) fn opaque(mut self) -> Self {
        if self.alpha {
            let data = unsafe {
                std::slice::from_raw_parts_mut(
                    self.bits.cast_mut(),
                    self.header.biSizeImage as usize,
                )
            };
            for pixel in data.as_chunks_mut::<4>().0 {
                if pixel[3] != 255 {
                    *pixel = output_style::matte(*pixel);
                }
            }
            self.alpha = false;
        }
        self
    }

    /// Bottom-up BGRX, four bytes per pixel with no row padding or header.
    pub(crate) fn frame(&self) -> (u32, u32, &[u8]) {
        let h = &self.header;
        // SAFETY: the validated image size is the complete DIB allocation.
        // Its pointer remains live until the exclusive HBITMAP is deleted.
        let bytes = unsafe { std::slice::from_raw_parts(self.bits, h.biSizeImage as usize) };
        (h.biWidth as u32, h.biHeight as u32, bytes)
    }
}

impl Packed {
    pub(super) fn from_top_down(width: usize, height: usize, pixels: &[u8]) -> Option<Self> {
        if width == 0
            || height == 0
            || width.max(height) > 65535
            || width * height > 80_000_000
            || pixels.len() != width * height * 4
        {
            return None;
        }
        let bytes = HEADER + pixels.len();
        unsafe {
            let handle = GlobalAlloc(MOVEABLE_ZEROED, bytes);
            if handle.is_null() {
                return None;
            }
            let packed = Self { handle, bytes };
            let dst = GlobalLock(handle).cast::<u8>();
            if dst.is_null() {
                return None;
            }
            let _guard = Locked(handle);
            dst.cast::<BITMAPINFOHEADER>().write(BITMAPINFOHEADER {
                biSize: HEADER as u32,
                biWidth: width as i32,
                biHeight: height as i32,
                biPlanes: 1,
                biBitCount: 32,
                biSizeImage: pixels.len() as u32,
                ..Default::default()
            });
            for (i, row) in pixels.chunks_exact(width * 4).rev().enumerate() {
                std::ptr::copy_nonoverlapping(
                    row.as_ptr(),
                    dst.add(HEADER + i * width * 4),
                    row.len(),
                );
            }
            Some(packed)
        }
    }

    pub(super) fn render(canvas: &Canvas) -> Option<Self> {
        Self::pack(Snapshot::finished(canvas)?)
    }

    pub(super) fn pack(image: Snapshot) -> Option<Self> {
        Self::pack_ref(&image)
    }
    pub(super) fn pack_ref(image: &Snapshot) -> Option<Self> {
        let (_, _, bytes) = image.frame();
        let header_bytes = if image.alpha {
            size_of::<BITMAPV5HEADER>()
        } else {
            HEADER
        };
        let size = header_bytes + bytes.len();
        unsafe {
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
            ptr.cast::<BITMAPINFOHEADER>().write(image.header);
            if image.alpha {
                let h = &mut *ptr.cast::<BITMAPV5HEADER>();
                h.bV5Size = header_bytes as u32;
                h.bV5Compression = BI_BITFIELDS;
                h.bV5RedMask = 0xff0000;
                h.bV5GreenMask = 0xff00;
                h.bV5BlueMask = 0xff;
                h.bV5AlphaMask = 0xff000000;
                h.bV5CSType = 0x73524742; // LCS_sRGB
                h.bV5Intent = 4; // LCS_GM_IMAGES
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.add(header_bytes), bytes.len());
                return Some(packed);
            }
            let pixels = ptr.add(HEADER).cast::<u32>();
            // GDI may clear the high byte when drawing text or lines.
            for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
                pixels.add(i).write(u32::from_le_bytes(*pixel) | 0xff000000);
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
    fn clipboard_format(&self) -> Result<u32, &'static str> {
        self.inspect(|data| {
            if data.starts_with(&(size_of::<BITMAPV5HEADER>() as u32).to_le_bytes()) {
                CF_DIBV5
            } else {
                CF_DIB
            }
        })
        .ok_or("无法读取剪贴板图片")
    }

    pub(super) fn publish(
        self,
        hwnd: HWND,
        prior: (u32, HWND),
        private: bool,
    ) -> Result<(), &'static str> {
        let format = self.clipboard_format()?;
        // A successful copy can destroy the editor immediately. Use its
        // longer-lived owner on the same UI thread for the clipboard, while
        // still requiring the editor itself to remain in the foreground.
        let owner = unsafe {
            let parent = GetWindow(hwnd, GW_OWNER);
            let thread = GetWindowThreadProcessId(hwnd, null_mut());
            if !parent.is_null() && thread != 0 && GetWindowThreadProcessId(parent, null_mut()) == thread {
                parent
            } else {
                hwnd
            }
        };
        self.guarded(owner, prior, private, format, || session::foreground(hwnd))
    }

    // A review owns only the flattened frame. The long-lived host receives
    // it under the same sequence and foreground checks as an ordinary copy.
    pub(super) fn publish_review(
        self,
        host: HWND,
        prior: (u32, HWND),
        valid: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        let format = self.clipboard_format()?;
        self.guarded(host, prior, true, format, valid)
    }

    pub(super) fn color(hwnd: HWND, color: u32) -> Result<(), &'static str> {
        Self::text(hwnd, &editor::hex(color))
    }

    pub(super) fn text(hwnd: HWND, value: &str) -> Result<(), &'static str> {
        let prior = unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) };
        Self::text_if_current(hwnd, value, prior, false, || session::foreground(hwnd))
    }

    pub(super) fn text_if_current(
        hwnd: HWND,
        value: &str,
        prior: (u32, HWND),
        private: bool,
        valid: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        if value.is_empty() || value.contains('\0') {
            return Err("没有可复制的文字");
        }
        let text = wide(value);
        unsafe {
            let bytes = text.len() * 2;
            let handle = GlobalAlloc(MOVEABLE_ZEROED, bytes);
            if handle.is_null() {
                return Err("无法分配剪贴板内存");
            }
            let block = Self { handle, bytes };
            let ptr = GlobalLock(handle).cast::<u16>();
            if ptr.is_null() {
                return Err("无法准备剪贴板内容");
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
            GlobalUnlock(handle);
            block
                .guarded(hwnd, prior, private, 13, valid)
                .map_err(|reason| match reason {
                    "图片已写入，剪贴板关闭失败" => "文字已写入，剪贴板关闭失败",
                    _ => reason,
                })
        }
    }

    pub(super) fn copy_capture(
        self,
        host: HWND,
        prior: (u32, HWND),
        valid: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        let format = self.clipboard_format()?;
        self.guarded(host, prior, false, format, valid)
    }

    fn guarded(
        mut self,
        hwnd: HWND,
        prior: (u32, HWND),
        private: bool,
        format: u32,
        valid: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        unsafe {
            if hwnd.is_null() || !valid() {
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
                    && valid(),
                || EmptyClipboard() != 0,
                |handle| {
                    policy.publish(hwnd, || {
                        valid() && !SetClipboardData(format, handle).is_null()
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
fn session_pixels_snapshot_handoff() {
    // A top-down synthetic DIB, with distinct colors at each coordinate.
    // No desktop DC, capture or window is involved.
    let canvas = unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: HEADER as _,
                biWidth: 4,
                biHeight: -4,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let canvas = Canvas {
            dc,
            bmp,
            old: SelectObject(dc, bmp),
            screen: Area {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            selection: Area {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
            },
            zoom: zoom::Zoom::default(),
            notices: Notices::default(),
            anchor: None,
            smart: None,
            editor: Editor::default(),
            output_panel: None,
            premultiplied: false,
            editing: true,
            pinned: false,
            pass: pin::Mode::default(),
            caption: vec![],
            paints: 0,
        };
        assert!(!bits.is_null() && !canvas.old.is_null());
        for i in 0..16 {
            let v = i as u8;
            bits.cast::<[u8; 4]>()
                .add(i)
                .write([v + 1, v + 21, v + 41, 0]);
        }
        canvas
    };
    let image = Snapshot::render(&canvas).unwrap();
    drop(canvas);
    std::thread::spawn(move || {
        let (width, height, bytes) = image.frame();
        assert_eq!((width, height, bytes.len()), (2, 2, 16));
        for (pixel, v) in bytes.as_chunks::<4>().0.iter().zip([9u8, 10, 5, 6]) {
            assert_eq!(pixel[..3], [v + 1, v + 21, v + 41]);
        }
        let bitmap = image.bmp;
        unsafe {
            use windows_sys::Win32::System::Threading::{
                GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources,
            };
            let process = GetCurrentProcess();
            let mut dib = DIBSECTION::default();
            let size = size_of_val(&dib) as i32;
            assert_eq!(GetObjectW(bitmap, size, (&raw mut dib).cast()), size);
            assert_eq!(dib.dsBm.bmBits.cast_const().cast::<u8>(), bytes.as_ptr());
            let before = GetGuiResources(process, GR_GDIOBJECTS);
            drop(image);
            assert_ne!(GdiFlush(), 0);
            // A type code alone does not verify that the DIB is still
            // accessible. Query the actual section and observe its lifetime.
            let after = GetGuiResources(process, GR_GDIOBJECTS);
            let kind = GetObjectType(bitmap);
            let info = GetObjectW(bitmap, size, (&raw mut dib).cast());
            println!("delete=ok GDI={before}->{after} old_type={kind} section_bytes={info}");
            assert_eq!(info, 0, "released DIB section is still accessible");
        }
    })
    .join()
    .unwrap();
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
