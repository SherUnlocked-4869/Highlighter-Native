//! The dimmed desktop exists only in the window DC. Crops, the magnifier
//! and the color picker read the untouched capture.
use super::*;

pub(super) fn paint(c: &Canvas, dc: HDC, a: Area) -> bool {
    let (w, h) = (c.screen.w, c.screen.h);
    let mut clip = RECT::default();
    unsafe {
        if GetClipBox(dc, &mut clip) == 0 {
            return false;
        }
    }
    let band = |x: i32, y: i32, right: i32, bottom: i32, dim: bool| unsafe {
        let x = x.max(clip.left);
        let y = y.max(clip.top);
        let right = right.min(clip.right);
        let bottom = bottom.min(clip.bottom);
        let rect = RECT {
            left: x,
            top: y,
            right,
            bottom,
        };
        if x >= right || y >= bottom || RectVisible(dc, &rect) == 0 {
            return true;
        }
        let (w, h) = (right - x, bottom - y);
        if !dim {
            return BitBlt(dc, x, y, w, h, c.dc, x, y, SRCCOPY) != 0;
        }
        // 54% original over black matches the default 46% black overlay.
        // Blend only the dirty outside bands. No second display-sized DIB.
        FillRect(dc, &rect, GetStockObject(BLACK_BRUSH)) != 0
            && AlphaBlend(
                dc,
                x,
                y,
                w,
                h,
                c.dc,
                x,
                y,
                w,
                h,
                BLENDFUNCTION {
                    BlendOp: 0,
                    BlendFlags: 0,
                    SourceConstantAlpha: 138,
                    AlphaFormat: 0,
                },
            ) != 0
    };
    if a.w <= 0 || a.h <= 0 {
        return band(0, 0, w, h, true);
    }
    let (r, b) = (a.x + a.w, a.y + a.h);
    band(0, 0, w, a.y, true)
        && band(0, b, w, h, true)
        && band(0, a.y, a.x, b, true)
        && band(r, a.y, w, b, true)
        && band(a.x, a.y, r, b, false)
}

// During a drag only the swept edges and grips change on the desktop.
// Windows merges these invalidations if several moves precede a paint.
pub(super) fn moved(hwnd: HWND, from: Area, to: Area) {
    let dirty = |left, top, right, bottom| unsafe {
        InvalidateRect(
            hwnd,
            &RECT {
                left,
                top,
                right,
                bottom,
            },
            0,
        );
    };
    let (x, y) = (from.x.min(to.x), from.y.min(to.y));
    let (r, b) = (
        (from.x + from.w).max(to.x + to.w),
        (from.y + from.h).max(to.y + to.h),
    );
    let (ix, iy) = (from.x.max(to.x), from.y.max(to.y));
    let (ir, ib) = (
        (from.x + from.w).min(to.x + to.w),
        (from.y + from.h).min(to.y + to.h),
    );
    const PAD: i32 = 9;
    if ir - ix <= PAD * 2 || ib - iy <= PAD * 2 {
        dirty(x - PAD, y - PAD, r + PAD, b + PAD);
    } else {
        dirty(x - PAD, y - PAD, r + PAD, iy + PAD);
        dirty(x - PAD, ib - PAD, r + PAD, b + PAD);
        dirty(x - PAD, iy + PAD, ix + PAD, ib - PAD);
        dirty(ir - PAD, iy + PAD, r + PAD, ib - PAD);
    }
}
