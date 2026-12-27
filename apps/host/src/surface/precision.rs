//! All coordinates here are relative to the captured bitmap in physical pixels.
use super::*;

const SIDE: i32 = 17;
const ZOOM: i32 = 7;
const IMAGE: i32 = SIDE * ZOOM;
const HEIGHT: i32 = IMAGE + 28;

fn axis(start: i32, origin: i32, length: i32, limit: i32, extent: i32) -> (i32, i32) {
    let pixel = if start <= origin {
        origin + (length - 1).max(0)
    } else {
        origin
    };
    let pixel = pixel.clamp(0, limit - 1);
    let position = if pixel + 20 + extent <= limit {
        pixel + 20
    } else {
        pixel - 20 - extent
    };
    (pixel, position.clamp(0, limit - extent))
}

fn nudge(mut a: Area, screen: Area, key: u16, resize: bool) -> Area {
    let (dx, dy) = match key {
        VK_LEFT => (-1, 0),
        VK_RIGHT => (1, 0),
        VK_UP => (0, -1),
        VK_DOWN => (0, 1),
        _ => return a,
    };
    if resize {
        a.w = (a.w + dx).clamp(8, screen.w - a.x);
        a.h = (a.h + dy).clamp(8, screen.h - a.y);
    } else {
        a.x = (a.x + dx).clamp(0, screen.w - a.w);
        a.y = (a.y + dy).clamp(0, screen.h - a.h);
    }
    a
}
impl Canvas {
    pub(super) fn reselect(&mut self, hwnd: HWND) {
        if self.editor.sampling.take().is_some() {
            self.editor.hide_tools = false;
        }
        self.reframe(VK_F6, false);
        if !self.editing
            && self.anchor.is_none()
            && let Some(s) = &mut self.smart
        {
            s.reset(hwnd);
        }
    }

    pub(super) fn reframe(&mut self, key: u16, resize: bool) {
        if self.pinned
            || self.editor.busy()
            || self.editor.composing
            || self.anchor.is_some()
            || !self.pass.interactive()
        {
            return;
        }
        if key == VK_F7 && self.editing {
            self.editor.hide_tools = !self.editor.hide_tools;
            self.editor.status = None;
            return;
        }
        if self.editor.reedit.is_some() {
            return;
        }
        if self.editor.marked() {
            self.editor.status = Some("先撤销标注再调整选区，避免遮挡错位");
            return;
        }
        let next = match key {
            VK_A if self.screen.w >= 8 && self.screen.h >= 8 => Area {
                x: 0,
                y: 0,
                ..self.screen
            },
            VK_F6 => Area::default(),
            _ if self.editing => nudge(self.selection, self.screen, key, resize),
            _ => return,
        };
        self.replace_selection(next);
    }

    pub(super) fn replace_selection(&mut self, next: Area) {
        if next != self.selection {
            // Never replay a previous crop's redo history on a new target.
            self.editor.new_selection();
            self.selection = next;
            self.editing = next.w != 0;
        }
    }

    fn lens(&self, start: Pt, a: Area) -> Option<(Pt, RECT)> {
        if self.screen.w < 2 * IMAGE + 40 || self.screen.h < HEIGHT + 20 {
            return None;
        }
        let (x, left) = axis(start.0, a.x, a.w, self.screen.w, IMAGE);
        let (y, top) = axis(start.1, a.y, a.h, self.screen.h, HEIGHT);
        Some((
            (x, y),
            RECT {
                left,
                top,
                right: left + IMAGE,
                bottom: top + HEIGHT,
            },
        ))
    }

    pub(super) fn invalidate_lens(&self, hwnd: HWND, start: Pt, a: Area) {
        if let Some((_, rect)) = self.lens(start, a) {
            unsafe {
                InvalidateRect(hwnd, &rect, 0);
            }
        }
    }

    pub(super) fn magnify(&self, dc: HDC, start: Pt) {
        let a = self.selection;
        let Some((point, rect)) = self.lens(start, a) else {
            return;
        };
        self.paint_lens(dc, point, rect, &format!("{} × {}", a.w, a.h));
    }

    pub(super) fn measurement_lens(&self, point: Pt) -> Option<RECT> {
        // Never magnify pixels hidden behind annotations.
        if self.editor.marked() {
            return None;
        }
        let a = Area {
            x: point.0,
            y: point.1,
            w: 1,
            h: 1,
        };
        self.lens(point, a).map(|(_, r)| r)
    }

    pub(super) fn paint_lens(&self, dc: HDC, (x, y): Pt, rect: RECT, caption: &str) {
        let (left, top) = (rect.left, rect.top);
        // Clip source explicitly so the centre marker never shifts at an edge.
        let sx = (x - SIDE / 2).max(0);
        let sy = (y - SIDE / 2).max(0);
        let width = (x + SIDE / 2 + 1).min(self.screen.w) - sx;
        let height = (y + SIDE / 2 + 1).min(self.screen.h) - sy;
        let ix = left + SIDE / 2 * ZOOM;
        let iy = top + SIDE / 2 * ZOOM;
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            SelectObject(dc, GetStockObject(DC_PEN));
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as _);
            SetDCBrushColor(dc, 0x302118);
            FillRect(dc, &rect, GetStockObject(DC_BRUSH));
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchBlt(
                dc,
                ix + (sx - x) * ZOOM,
                iy + (sy - y) * ZOOM,
                width * ZOOM,
                height * ZOOM,
                self.dc,
                sx,
                sy,
                width,
                height,
                SRCCOPY,
            );
            SetDCPenColor(dc, 0x0000ff);
            Rectangle(dc, ix - 1, iy - 1, ix + ZOOM + 1, iy + ZOOM + 1);
            SetDCPenColor(dc, 0x47c8ff);
            Rectangle(dc, left, top, rect.right, rect.bottom);
            let mut label = wide(caption);
            let mut line = RECT {
                top: top + IMAGE,
                ..rect
            };
            DrawTextW(
                dc,
                label.as_mut_ptr(),
                -1,
                &mut line,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            RestoreDC(dc, saved);
        }
    }
}
