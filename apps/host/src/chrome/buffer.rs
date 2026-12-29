//! A small UI panel owns one backing store while open. Repaint only the
//! invalidated portion and always compose it completely before presenting.
//! Not for arbitrary screen, image or recording data.
use platform_win::MemoryBitmap;
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

struct Frame {
    size: (i32, i32),
    bitmap: MemoryBitmap,
}

#[derive(Default)]
pub(crate) struct PanelBuffer(RefCell<Option<Frame>>);

impl PanelBuffer {
    pub(crate) fn clear(&self) {
        if let Ok(mut frame) = self.0.try_borrow_mut() {
            *frame = None;
        }
    }

    pub(crate) fn paint(&self, target: HDC, area: RECT, dirty: RECT, draw: impl Fn(HDC)) {
        let (x, y) = (dirty.left.max(0), dirty.top.max(0));
        let (end, bottom) = (dirty.right.min(area.right), dirty.bottom.min(area.bottom));
        if x >= end || y >= bottom || target.is_null() {
            return;
        }
        let size = (area.right, area.bottom);
        if let Ok(mut frame) = self.0.try_borrow_mut() {
            if frame.as_ref().is_none_or(|f| f.size != size) {
                *frame = unsafe { MemoryBitmap::compatible(target, size.0, size.1) }
                    .map(|bitmap| Frame { size, bitmap });
            }
            if let Some(f) = frame.as_ref() {
                let dc = f.bitmap.dc();
                unsafe {
                    let saved = SaveDC(dc);
                    if saved != 0 {
                        let clipped = IntersectClipRect(dc, x, y, end, bottom) > 1;
                        if clipped {
                            draw(dc);
                        }
                        if RestoreDC(dc, saved) == 0 {
                            *frame = None;
                        } else if clipped
                            && BitBlt(target, x, y, end - x, bottom - y, dc, x, y, SRCCOPY) != 0
                        {
                            return;
                        }
                    }
                }
            }
        }
        // The paint DC already carries the update region, including holes
        // for native children and disjoint hover targets.
        unsafe {
            let saved = SaveDC(target);
            draw(target);
            if saved != 0 {
                RestoreDC(target, saved);
            }
        }
    }
}
