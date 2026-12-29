//! Compose all screenshot editor layers offscreen, including active strokes.
//! One reusable bitmap serves small updates and tiles of a large repaint.
use super::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

const TILE: i32 = 1024;
const LIMIT: i64 = TILE as i64 * TILE as i64;

struct Preview {
    dpi: u32,
    notice: Option<&'static str>,
}

fn rounded(width: i32, height: i32) -> (i32, i32) {
    ((width + 63) & !63, (height + 31) & !31)
}

pub(super) struct Buffer {
    bitmap: platform_win::MemoryBitmap,
    width: i32,
    height: i32,
    saved: i32,
    zoom: Option<Preview>,
}

impl Buffer {
    fn allocate(display: HDC, width: i32, height: i32) -> Option<Self> {
        let bitmap = unsafe { platform_win::MemoryBitmap::compatible(display, width, height) }?;
        Some(Self {
            bitmap,
            width,
            height,
            saved: 0,
            zoom: None,
        })
    }
}

impl Canvas {
    // Finish the expensive resample and overlay passes before changing the
    // window rectangle. Use at most 8 MiB for a single synchronous resize.
    // Larger windows and allocation failures keep the direct paint path.
    pub(in crate::surface) fn prepare_zoom_frame(&mut self, hwnd: HWND) {
        let Area { w, h, .. } = self.screen;
        if i64::from(w) * i64::from(h) > 2 * LIMIT {
            return;
        }
        let Some(mut buffer) = Buffer::allocate(self.dc, w, h) else {
            return;
        };
        let rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let forwarded = self.notices.forwarded;
        let _ = self.paint_layers(hwnd, buffer.bitmap.dc(), rect);
        // Notices become visible only if this frame is actually presented.
        buffer.zoom = Some(Preview {
            dpi: unsafe { GetDpiForWindow(hwnd) },
            notice: std::mem::replace(&mut self.notices.forwarded, forwarded),
        });
        // Finish any batched GDI work while the old frame is still visible.
        if unsafe { GdiFlush() } != 0 {
            self.editor.patch = Some(buffer);
        }
    }

    pub(in crate::surface) fn release_zoom_frame(&mut self) {
        self.editor.patch = None;
    }

    pub(in crate::surface) fn paint_region(
        &mut self,
        hwnd: HWND,
        display: HDC,
        dirty: RECT,
    ) -> Option<&'static str> {
        let width = dirty.right - dirty.left;
        let height = dirty.bottom - dirty.top;
        if display.is_null() || width <= 0 || height <= 0 {
            return None;
        }
        if self.pinned {
            if let Some(buffer) = &self.editor.patch
                && let Some(preview) = &buffer.zoom
                && (buffer.width, buffer.height) == (self.screen.w, self.screen.h)
                && preview.dpi == unsafe { GetDpiForWindow(hwnd) }
                && unsafe {
                    BitBlt(
                        display,
                        dirty.left,
                        dirty.top,
                        width,
                        height,
                        buffer.bitmap.dc(),
                        dirty.left,
                        dirty.top,
                        SRCCOPY,
                    )
                } != 0
            {
                let old = std::mem::replace(&mut self.notices.forwarded, preview.notice);
                return preview.notice.filter(|&text| old != Some(text));
            }
            // Compose the pin and its controls before revealing a hover change.
            // A full pin, the live video path and the zoom frame keep their own
            // presentation policies. Never allocate a full image for a button.
            if self.editor.recognition.occupies_pin()
                && let Some(notice) =
                    pin_strip(display, dirty, |dc| self.paint_layers(hwnd, dc, dirty))
            {
                return notice;
            }
            return self.paint_layers(hwnd, display, dirty);
        }
        // Before the selection is committed, the mask is also multi-pass:
        // a solid fill followed by AlphaBlend and the magnifier. Showing
        // any one of those passes directly makes the swept edge flash.
        // Keep narrow strips in one transfer. A large selection or a full
        // refresh must not fall back to drawing intermediate layers onscreen.
        let (w, h) = rounded(width, height);
        let (dx, dy) = if self.editor.sampling.is_some() && i64::from(w) * i64::from(h) > 512 * 512
        {
            // Sparse line and hover damage should not repaint an entire
            // selection between distant points.
            (384, 384)
        } else if i64::from(w) * i64::from(h) <= LIMIT {
            (width, height)
        } else {
            (TILE, TILE)
        };
        let mut notice = None;
        for top in (dirty.top..dirty.bottom).step_by(dy as usize) {
            for left in (dirty.left..dirty.right).step_by(dx as usize) {
                let tile = RECT {
                    left,
                    top,
                    right: (left + dx).min(dirty.right),
                    bottom: (top + dy).min(dirty.bottom),
                };
                // A pair of disjoint invalidations can have a very large
                // bounding box. Skip the empty space between them.
                if unsafe { RectVisible(display, &tile) } == 0 {
                    continue;
                }
                let Some(dc) = Buffer::target(&mut self.editor.patch, display, tile) else {
                    // No scratch bitmap. Preserve the previous direct path
                    // for an unmarked image, but never show raw redactions.
                    if !self.editor.marked() {
                        return self.paint_layers(hwnd, display, dirty);
                    }
                    unsafe {
                        FillRect(display, &tile, GetStockObject(BLACK_BRUSH));
                    }
                    self.editor.status = Some("标注缓冲区不可用，已隐藏画面");
                    continue;
                };
                notice = self.paint_layers(hwnd, dc, tile).or(notice);
                if !Buffer::present(&mut self.editor.patch, display, dc, tile) {
                    unsafe {
                        FillRect(display, &tile, GetStockObject(BLACK_BRUSH));
                    }
                }
            }
        }
        notice
    }
}

// One reusable strip per UI thread (at most 512 KiB at 32 bpp), not per
// open pin. Take it out during composition to avoid a borrow over GDI calls.
pub(in crate::surface) fn pin_strip<T>(
    display: HDC,
    dirty: RECT,
    paint: impl FnOnce(HDC) -> T,
) -> Option<T> {
    if !(1..=1024).contains(&(dirty.right - dirty.left))
        || !(1..=128).contains(&(dirty.bottom - dirty.top))
    {
        return None;
    }
    thread_local! {
        static STRIP: std::cell::Cell<Option<Buffer>> = const { std::cell::Cell::new(None) };
    }
    let mut slot = STRIP.take();
    let dc = Buffer::target(&mut slot, display, dirty)?;
    let result = paint(dc);
    let presented = Buffer::present(&mut slot, display, dc, dirty);
    if let Some(buffer) = &slot {
        // The cached strip outlives the pin. Leave no image contents behind.
        if unsafe {
            PatBlt(
                buffer.bitmap.dc(),
                0,
                0,
                dirty.right - dirty.left,
                dirty.bottom - dirty.top,
                BLACKNESS,
            )
        } == 0
        {
            slot = None;
        }
    }
    STRIP.set(slot);
    presented.then_some(result)
}

impl Buffer {
    fn target(slot: &mut Option<Self>, display: HDC, dirty: RECT) -> Option<HDC> {
        let (mut width, mut height) = rounded(dirty.right - dirty.left, dirty.bottom - dirty.top);
        if let Some(old) = slot.as_ref() {
            let w = old.width.max(width);
            let h = old.height.max(height);
            if i64::from(w) * i64::from(h) <= LIMIT {
                width = w;
                height = h;
            }
        }
        if slot
            .as_ref()
            .is_none_or(|buf| buf.width < width || buf.height < height)
        {
            *slot = Buffer::allocate(display, width, height);
        }
        let buffer = slot.as_mut()?;
        unsafe {
            let dc = buffer.bitmap.dc();
            let saved = SaveDC(dc);
            if saved == 0 {
                return None;
            }
            // The painter, selection, glyphs and tooltip all keep their
            // normal client coordinates, including GetClipBox in the mask.
            if SetViewportOrgEx(dc, -dirty.left, -dirty.top, null_mut()) == 0
                || IntersectClipRect(dc, dirty.left, dirty.top, dirty.right, dirty.bottom) <= 1
                || FillRect(dc, &dirty, GetStockObject(BLACK_BRUSH)) == 0
            {
                if RestoreDC(dc, saved) == 0 {
                    *slot = None;
                }
                return None;
            }
            buffer.saved = saved;
            Some(dc)
        }
    }

    fn present(slot: &mut Option<Self>, display: HDC, dc: HDC, dirty: RECT) -> bool {
        let Some(buffer) = slot.as_ref() else {
            return false;
        };
        unsafe {
            // BeginPaint clips the finished tile to the exact update region.
            if RestoreDC(dc, buffer.saved) == 0
                || BitBlt(
                    display,
                    dirty.left,
                    dirty.top,
                    dirty.right - dirty.left,
                    dirty.bottom - dirty.top,
                    dc,
                    0,
                    0,
                    SRCCOPY,
                ) == 0
            {
                *slot = None;
                return false;
            }
        }
        true
    }
}
