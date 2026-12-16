//! Snapshot the cursor before our selection window changes it. The original
//! desktop bitmap, color sampling, OCR, QR and table inputs stay untouched.
use super::*;

pub(super) struct Pointer {
    icon: HICON,
    point: Pt,
    hotspot: Pt,
}

impl Drop for Pointer {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.icon);
        }
    }
}

impl Pointer {
    pub(super) fn capture(screen: Area) -> Option<Self> {
        if !crate::settings::enabled(crate::settings::CAPTURE_CURSOR) {
            return None;
        }
        unsafe {
            let mut current = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut current) == 0
                || current.flags != CURSOR_SHOWING
                || current.hCursor.is_null()
            {
                return None;
            }
            // Both values are physical pixels in this per-monitor-aware process.
            // Keep the point and hotspot separate until the final crop is known.
            let p = current.ptScreenPos;
            let point = (p.x - screen.x, p.y - screen.y);
            if !(0..screen.w).contains(&point.0) || !(0..screen.h).contains(&point.1) {
                return None;
            }
            let icon = CopyIcon(current.hCursor);
            if icon.is_null() {
                return None;
            }
            let mut info = ICONINFO::default();
            if GetIconInfo(icon, &mut info) == 0 {
                DestroyIcon(icon);
                return None;
            }
            for bitmap in [info.hbmMask, info.hbmColor] {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
            }
            Some(Self {
                icon,
                point,
                hotspot: (info.xHotspot as i32, info.yHotspot as i32),
            })
        }
    }
}

impl Canvas {
    // Only the hotspot must be inside. Clip the icon itself to the selection,
    // including when output-style padding makes the destination DIB larger.
    pub(super) fn stamp_pointer(&self, dc: HDC) {
        let Some(pointer) = &self.editor.pointer else {
            return;
        };
        let a = self.selection;
        let x = pointer.point.0 - a.x;
        let y = pointer.point.1 - a.y;
        if !(0..a.w).contains(&x) || !(0..a.h).contains(&y) {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            if IntersectClipRect(dc, 0, 0, a.w, a.h) > 1 {
                // Zero dimensions without DI_DEFAULTSIZE preserve native size.
                DrawIconEx(
                    dc,
                    x - pointer.hotspot.0,
                    y - pointer.hotspot.1,
                    pointer.icon,
                    0,
                    0,
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}
