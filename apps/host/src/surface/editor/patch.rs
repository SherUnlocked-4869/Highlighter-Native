//! Compose the dirty strip and its tooltip offscreen. Screen-sized repaints
//! keep their existing path and never allocate a second desktop bitmap.
use super::*;

const LIMIT: i64 = 1024 * 1024;

pub(super) struct Buffer {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    width: i32,
    height: i32,
    saved: i32,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

impl Buffer {
    fn allocate(display: HDC, width: i32, height: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(display);
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateCompatibleBitmap(display, width, height);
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
            Some(Self {
                dc,
                bitmap,
                previous,
                width,
                height,
                saved: 0,
            })
        }
    }
}

impl Canvas {
    pub(in crate::surface) fn paint_target(&mut self, display: HDC, dirty: RECT) -> HDC {
        if display.is_null()
            || self.pinned
            || !self.editing
            || self.editor.hide_tools
            || self.editor.adjusting.is_some()
            || self.editor.busy()
        {
            return display;
        }
        let width = dirty.right - dirty.left;
        let height = dirty.bottom - dirty.top;
        if width <= 0 || height <= 0 || (width >= self.screen.w && height >= self.screen.h) {
            return display;
        }
        // Grow in small steps. A change in tooltip length usually costs no
        // new bitmap, and closing this editor releases all backing storage.
        let (mut width, mut height) = ((width + 63) & !63, (height + 31) & !31);
        if i64::from(width) * i64::from(height) > LIMIT {
            return display;
        }
        let slot = &mut self.editor.patch;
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
        let Some(buffer) = slot.as_mut() else {
            return display;
        };
        unsafe {
            let dc = buffer.dc;
            let saved = SaveDC(dc);
            if saved == 0 {
                return display;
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
                return display;
            }
            buffer.saved = saved;
            dc
        }
    }

    pub(in crate::surface) fn present(&mut self, display: HDC, dc: HDC, dirty: RECT) {
        if display == dc {
            return;
        }
        let Some(buffer) = self.editor.patch.as_ref() else {
            return;
        };
        unsafe {
            // BeginPaint's update region clips this single transfer to the
            // two buttons and tooltip even if their bounding box is wider.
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
                self.editor.patch = None;
                FillRect(display, &dirty, GetStockObject(BLACK_BRUSH));
            }
        }
    }
}
