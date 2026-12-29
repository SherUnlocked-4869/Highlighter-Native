//! Shared screen-only GDI chrome. Blend the four antialiased corners into
//! the actual clipped destination. Long straight spans stay opaque.
mod buffer;
pub(crate) use buffer::PanelBuffer;
pub(crate) mod frame;
pub(crate) mod menu;
use platform_win::appearance::colorref;
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

/// Physical, right/bottom-exclusive bounds and COLORREF colors. Like the
/// toolbar painter, leave DC_PEN and DC_BRUSH selected with edge and fill.
/// The caller owns the surrounding SaveDC/RestoreDC pair.
pub(crate) fn round(dc: HDC, r: RECT, fill: u32, edge: u32, diameter: i32) {
    if r.left >= r.right || r.top >= r.bottom {
        return;
    }
    unsafe {
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        if diameter <= 1 {
            Rectangle(dc, r.left, r.top, r.right, r.bottom);
        } else if !paint(dc, r, fill, edge, diameter) {
            RoundRect(dc, r.left, r.top, r.right, r.bottom, diameter, diameter);
        }
    }
}

const SLOTS: usize = 16;
const SAMPLES: i32 = 16;
const COUNT: u32 = (SAMPLES * SAMPLES) as u32;

#[derive(Clone, Copy, Eq, PartialEq)]
struct Key {
    diameter: i32,
    fill: u32,
    edge: u32,
}

impl Key {
    // Distances in half subpixels preserve half-pixel radii at fractional DPI.
    fn pixel(self, x: i32, y: i32) -> u32 {
        let radius = self.diameter * SAMPLES;
        let inner = (radius - 2 * SAMPLES).pow(2);
        let outer = radius.pow(2);
        let x = radius - 2 * x * SAMPLES;
        let y = radius - 2 * y * SAMPLES;
        if x * x + y * y <= inner {
            return 0xff000000 | colorref(self.fill);
        }
        if (x - 2 * SAMPLES).max(0).pow(2) + (y - 2 * SAMPLES).max(0).pow(2) >= outer {
            return 0;
        }
        let mut body = 0;
        let mut covered = 0;
        for j in 0..SAMPLES {
            let dy = y - j * 2 - 1;
            for i in 0..SAMPLES {
                let dx = x - i * 2 - 1;
                let d = dx * dx + dy * dy;
                body += u32::from(d <= inner);
                covered += u32::from(d <= outer);
            }
        }
        // COLORREF in, premultiplied BGRA for AlphaBlend out. The one-pixel
        // outline and the fill partition coverage without overpainting.
        let channel = |shift: u32| {
            let fill = (self.fill >> shift) & 255;
            let edge = (self.edge >> shift) & 255;
            (fill * body + edge * (covered - body) + COUNT / 2) / COUNT
        };
        let alpha = (255 * covered + COUNT / 2) / COUNT;
        (alpha << 24) | (channel(0) << 16) | (channel(8) << 8) | channel(16)
    }
}

struct Atlas {
    bitmap: platform_win::MemoryBitmap,
    bits: *mut u32,
    stride: usize,
    keys: [Option<Key>; SLOTS],
    next: usize,
}

impl Atlas {
    fn new(dc: HDC, size: usize) -> Option<Self> {
        let stride = size.max(32).next_power_of_two();
        let (bitmap, bits) = unsafe {
            platform_win::MemoryBitmap::dib32(dc, stride as i32, (stride * SLOTS) as i32)
        }?;
        Some(Self {
            bitmap,
            bits,
            stride,
            keys: [None; SLOTS],
            next: 0,
        })
    }

    fn row(&mut self, key: Key, size: usize) -> Option<i32> {
        if let Some(slot) = self.keys.iter().position(|v| *v == Some(key)) {
            return Some((slot * self.stride) as i32);
        }
        let slot = self.next;
        let row = slot * self.stride;
        // Each slot occupies a distinct stride x stride tile in a top-down
        // DIB. Finish queued reads before reusing it for a new theme/state.
        let pixels = unsafe {
            if self.keys[slot].is_some() && GdiFlush() == 0 {
                return None;
            }
            std::slice::from_raw_parts_mut(
                self.bits.add(row * self.stride),
                self.stride * self.stride,
            )
        };
        for y in 0..size / 2 {
            for x in 0..size / 2 {
                let pixel = key.pixel(x as i32, y as i32);
                for j in [y, size - y - 1] {
                    pixels[j * self.stride + x] = pixel;
                    pixels[j * self.stride + size - x - 1] = pixel;
                }
            }
        }
        self.keys[slot] = Some(key);
        self.next = (slot + 1) % SLOTS;
        Some(row as i32)
    }
}

thread_local! {
    static CORNERS: RefCell<Option<Atlas>> = const { RefCell::new(None) };
}

fn paint(dc: HDC, r: RECT, fill: u32, edge: u32, diameter: i32) -> bool {
    let limit = (r.right - r.left).min(r.bottom - r.top);
    let diameter = diameter.min(limit / 2 * 2);
    if !(2..=128).contains(&diameter) {
        return false;
    }
    if unsafe { RectVisible(dc, &r) } == 0 {
        return true;
    }
    let side = (diameter + 1) / 2;
    let size = 2 * side as usize;
    let blit = CORNERS.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|atlas| atlas.stride < size) {
            *cache = Atlas::new(dc, size);
        }
        let atlas = cache.as_mut()?;
        let row = atlas.row(
            Key {
                diameter,
                fill,
                edge,
            },
            size,
        )?;
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        for (x, u) in [(r.left, 0), (r.right - side, side)] {
            for (y, v) in [(r.top, 0), (r.bottom - side, side)] {
                let corner = RECT {
                    left: x,
                    top: y,
                    right: x + side,
                    bottom: y + side,
                };
                if unsafe { RectVisible(dc, &corner) } == 0 {
                    continue;
                }
                if unsafe {
                    AlphaBlend(
                        dc,
                        x,
                        y,
                        side,
                        side,
                        atlas.bitmap.dc(),
                        u,
                        row + v,
                        side,
                        side,
                        blend,
                    )
                } == 0
                {
                    return None;
                }
            }
        }
        Some(())
    });
    if blit.is_none() {
        return false;
    }
    let span = |left, top, right, bottom| {
        if left < right && top < bottom {
            unsafe {
                FillRect(
                    dc,
                    &RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    GetStockObject(DC_BRUSH),
                );
            }
        }
    };
    let (x, x1) = (r.left + side, r.right - side);
    let (y, y1) = (r.top + side, r.bottom - side);
    let border = i32::from(fill != edge);
    span(x, r.top + border, x1, r.bottom - border);
    span(r.left + border, y, x, y1);
    span(x1, y, r.right - border, y1);
    if border != 0 {
        unsafe {
            SetDCBrushColor(dc, edge);
        }
        span(x, r.top, x1, r.top + 1);
        span(x, r.bottom - 1, x1, r.bottom);
        span(r.left, y, r.left + 1, y1);
        span(r.right - 1, y, r.right, y1);
        unsafe {
            SetDCBrushColor(dc, fill);
        }
    }
    true
}
