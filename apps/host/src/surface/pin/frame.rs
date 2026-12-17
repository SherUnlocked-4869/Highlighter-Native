//! Display only. The client rectangle is the image rectangle, including at
//! 1:1 and across DPI changes. No padding, extra hit target or export pixels.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::*,
    UI::{Controls::MARGINS, HiDpi::GetDpiForWindow},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Composited,
    Region {
        width: i32,
        height: i32,
        dpi: u32,
        layered: bool,
    },
}

fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.clamp(96, 480)
}

fn attribute(hwnd: HWND, name: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            name as u32,
            (&value as *const i32).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    }
}

// On a regular popup DWM owns the rounded corners and the outside shadow.
// A layered (translucent or manually click-through) pin can lose DWM rounding.
// Its GDI region follows the current physical viewport instead.
pub(in crate::surface) fn shape(hwnd: HWND) {
    let dpi = dpi(hwnd);
    let layered = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 };
    let Some((next, previous, width, height)) = CANVASES.with(|all| {
        let mut all = all.try_borrow_mut().ok()?;
        let c = all.get_mut(&hwnd)?;
        if !c.pinned || c.editor.pin.id == 0 || c.screen.w <= 0 || c.screen.h <= 0 {
            return None;
        }
        // DWM tracks the physical client size automatically. Removing and
        // reinstalling the frame on each WM_SIZE flashes the shadow.
        if !layered && c.editor.pin.frame == Some(Shape::Composited) {
            return None;
        }
        let next = Shape::Region {
            width: c.screen.w,
            height: c.screen.h,
            dpi,
            layered,
        };
        if c.editor.pin.frame == Some(next) {
            return None;
        }
        // Region changes can synchronously send WM_SIZE.
        let previous = c.editor.pin.frame.replace(next);
        Some((next, previous, c.screen.w, c.screen.h))
    }) else {
        return;
    };
    unsafe {
        if previous.is_none() {
            attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
        }
        if !layered {
            // Also remove a previous fallback region if the compositor has
            // recovered between zoom operations.
            if previous.is_some() {
                SetWindowRgn(hwnd, null_mut(), 0);
            }
            let enabled = attribute(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_ENABLED);
            let corners = attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE as i32);
            // One physical pixel requests a compositor shadow without
            // adding a non-client border or changing the client origin.
            let margin = MARGINS {
                cyBottomHeight: 1,
                ..Default::default()
            };
            if enabled && corners && DwmExtendFrameIntoClientArea(hwnd, &margin) >= 0 {
                update(hwnd, |c| {
                    if c.editor.pin.frame == Some(next) {
                        c.editor.pin.frame = Some(Shape::Composited);
                    }
                });
                return;
            }
        }
        let diameter = ((16 * dpi as i32 + 48) / 96).min(width).min(height);
        let clip = if diameter < 3 {
            CreateRectRgn(0, 0, width, height)
        } else {
            CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter)
        };
        if clip.is_null() || SetWindowRgn(hwnd, clip, 0) == 0 {
            if !clip.is_null() {
                DeleteObject(clip);
            }
            // Never leave the old, smaller region on an enlarged pin.
            SetWindowRgn(hwnd, null_mut(), 0);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Tile {
    w: i32,
    h: i32,
    dpi: u32,
}

impl Tile {
    fn new(a: Area, dpi: u32) -> Self {
        // Four fixed corners and one stretchable column/row. Cap the tile
        // at the client dimensions so tiny pins never get overlapping edges.
        let edge = (9 * dpi as i32 + 95) / 96 + 1;
        Self {
            w: a.w.min(2 * edge + 1),
            h: a.h.min(2 * edge + 1),
            dpi,
        }
    }
    fn pixels(self, out: &mut [u32]) {
        let scale = self.dpi as f32 / 96.;
        let half_x = self.w as f32 * 0.5;
        let half_y = self.h as f32 * 0.5;
        let radius = (8. * scale).min(half_x).min(half_y);
        // Positive distance inside the rounded rectangle, sampled at pixel
        // centers. A one-pixel ramp keeps fractional DIP offsets antialiased.
        let inside = |x: f32, y: f32| {
            let x = x.abs() - half_x + radius;
            let y = y.abs() - half_y + radius;
            radius - x.max(y).min(0.) - x.max(0.).hypot(y.max(0.))
        };
        for y in 0..self.h {
            for x in 0..self.w {
                let px = x as f32 + 0.5 - half_x;
                let py = y as f32 + 0.5 - half_y;
                let d = inside(px, py);
                if d < -0.5 {
                    out[(y * self.w + x) as usize] = 0;
                    continue;
                }
                let inset = |dx: f32, dy: f32| {
                    (0.5 - inside(px - dx * scale, py - dy * scale)).clamp(0., 1.)
                };
                // pin.css body::after, composited back to front. Approximate
                // the 5 DIP Gaussian inset at 16% opacity by its edge falloff.
                let t = d.max(0.) / (5. * scale);
                let shade = 0.08 * (-1.6 * t - 1.6 * t * t).exp();
                let dark =
                    1. - (1. - shade) * (1. - 0.32 * inset(-1., 0.)) * (1. - 0.42 * inset(0., -1.));
                let white = 1. - (1. - 0.18 * inset(1., 0.)) * (1. - 0.26 * inset(0., 1.));
                let alpha = white + dark * (1. - white);
                let component = (white * 255.).round() as u32;
                out[(y * self.w + x) as usize] =
                    ((alpha * 255.).round() as u32) << 24 | component * 0x010101;
            }
        }
    }
}

struct Frame {
    tile: Tile,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

impl Frame {
    fn new(dc: HDC, tile: Tile) -> Option<Self> {
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: tile.w,
            biHeight: -tile.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        unsafe {
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() {
                return None;
            }
            let source = CreateCompatibleDC(dc);
            if source.is_null() || pixels.is_null() {
                DeleteObject(bitmap);
                if !source.is_null() {
                    DeleteDC(source);
                }
                return None;
            }
            let previous = SelectObject(source, bitmap);
            if previous.is_null() {
                DeleteObject(bitmap);
                DeleteDC(source);
                return None;
            }
            let frame = Self {
                tile,
                dc: source,
                bitmap,
                previous,
            };
            tile.pixels(std::slice::from_raw_parts_mut(
                pixels.cast(),
                (tile.w * tile.h) as usize,
            ));
            Some(frame)
        }
    }
    fn paint(&self, target: HDC, a: Area) {
        let axis = |size: i32, length: i32| {
            let first = length / 2;
            let last = length - first - 1;
            [
                (0, first, 0, first),
                (first, size - first - last, first, 1),
                (size - last, last, length - last, last),
            ]
        };
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        for (y, h, sy, sh) in axis(a.h, self.tile.h) {
            for (x, w, sx, sw) in axis(a.w, self.tile.w) {
                if w == 0 || h == 0 || (w > 1 && h > 1 && sw == 1 && sh == 1) {
                    continue;
                }
                unsafe {
                    AlphaBlend(target, x, y, w, h, self.dc, sx, sy, sw, sh, blend);
                }
            }
        }
    }
}

// At most three tiny decoration masks on the message thread, shared by all
// live and static pins. No captured content, per-frame allocations or timer.
thread_local! {
    static FRAMES:RefCell<Vec<Frame>>=const{RefCell::new(Vec::new())};
}
pub(in crate::surface) fn paint_frame(hwnd: HWND, dc: HDC, area: Area) {
    if area.w < 3 || area.h < 3 || dc.is_null() {
        return;
    }
    let tile = Tile::new(area, dpi(hwnd));
    FRAMES.with_borrow_mut(|frames| {
        if let Some(frame) = frames.iter().find(|f| f.tile == tile) {
            frame.paint(dc, area);
        } else if let Some(frame) = Frame::new(dc, tile) {
            if frames.len() == 3 {
                frames.remove(0);
            }
            frame.paint(dc, area);
            frames.push(frame);
        }
    });
}
