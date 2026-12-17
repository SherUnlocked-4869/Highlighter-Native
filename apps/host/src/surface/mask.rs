//! The dimmed desktop exists only in the window DC. Crops, the magnifier
//! and the color picker read the untouched capture.
use super::*;

// The update region of a newly shown popup need not be its entire client.
// Draw the initial, unselected desktop once, directly into the redirected
// window DC. A subsequent drag still uses the bounded dirty-tile buffer.
fn first_frame(hwnd: HWND, screen: Area) -> bool {
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return false;
        }
        let mut clip = RECT::default();
        let painted = GetClipBox(dc, &mut clip) == SIMPLEREGION
            && (clip.left, clip.top, clip.right, clip.bottom) == (0, 0, screen.w, screen.h)
            && CANVASES.with_borrow_mut(|all| {
                let Some(c) = all.get_mut(&hwnd) else {
                    return false;
                };
                c.paints += 1;
                c.draw(dc, false)
            })
            && GdiFlush() != 0;
        ReleaseDC(hwnd, dc);
        painted && ValidateRect(hwnd, null_mut()) != 0
    }
}

pub(super) fn reveal(hwnd: HWND, screen: Area) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND, DwmFlush, DwmSetWindowAttribute,
    };
    let attribute = |key: i32, value: i32| unsafe {
        DwmSetWindowAttribute(hwnd, key as u32, (&raw const value).cast(), 4) >= 0
    };
    // Keep the popup out of composition while the fill, AlphaBlend and
    // guide are being drawn. No extra full-resolution bitmap is needed.
    attribute(DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    attribute(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    let cloaked = attribute(DWMWA_CLOAK, 1);
    unsafe {
        if SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            screen.x,
            screen.y,
            screen.w,
            screen.h,
            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOCOPYBITS | SWP_NOREDRAW,
        ) == 0
            || !placement::covers_display(hwnd, screen)
        {
            return false;
        }
    }
    let ready = first_frame(hwnd, screen);
    if cloaked && !attribute(DWMWA_CLOAK, 0) {
        return false;
    }
    // A cloaked DC may be empty. Other topmost windows can also make its
    // visible region non-rectangular. Invalidate the whole client and let
    // BeginPaint clip the synchronous repaint to the visible parts. Windows
    // will invalidate any newly exposed area when the obstruction moves.
    if !ready {
        unsafe {
            if cloaked {
                DwmFlush();
            }
            if RedrawWindow(
                hwnd,
                null_mut(),
                null_mut(),
                RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE | RDW_NOCHILDREN,
            ) == 0
                || GdiFlush() == 0
            {
                return false;
            }
        }
    }
    placement::covers_display(hwnd, screen)
}

pub(super) fn paint(c: &Canvas, dc: HDC, a: Area) -> bool {
    let (w, h) = (c.screen.w, c.screen.h);
    let mut clip = RECT::default();
    let region = unsafe { GetClipBox(dc, &mut clip) };
    if region == 0 {
        return false;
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
        if x >= right || y >= bottom || (region == COMPLEXREGION && RectVisible(dc, &rect) == 0) {
            return true;
        }
        let (w, h) = (right - x, bottom - y);
        let overlay = &c.editor.overlay;
        if !dim || overlay.original == 255 {
            return BitBlt(dc, x, y, w, h, c.dc, x, y, SRCCOPY) != 0;
        }
        // Blend only dirty outside bands. Preserve the brush shared with
        // the editor's other passes, including the local hover buffer.
        let previous = SetDCBrushColor(dc, overlay.color);
        let filled = FillRect(dc, &rect, GetStockObject(DC_BRUSH)) != 0;
        SetDCBrushColor(dc, previous);
        if !filled || overlay.original == 0 {
            return filled;
        }
        AlphaBlend(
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
                SourceConstantAlpha: overlay.original,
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
