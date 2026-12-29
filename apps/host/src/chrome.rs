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

#[derive(Clone, Copy, Eq, PartialEq)]
struct Key {
    diameter: i32,
    fill: u32,
    edge: u32,
    outside: bool,
}

impl Key {
    fn pixel(self, x: i32, y: i32) -> u32 {
        use platform_win::corners::Corner;
        let (fill, edge) = (colorref(self.fill), colorref(self.edge));
        if self.outside {
            Corner::at(self.diameter + 2, x + 1, y + 1).outside(fill, edge)
        } else {
            Corner::at(self.diameter, x, y).pixel(fill, edge)
        }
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

/// Finish a stretched color field or thumbnail without touching any interior
/// samples. r is the content rect immediately inside its one-pixel border.
pub(crate) fn finish_image(dc: HDC, r: RECT, matte: u32, edge: u32, diameter: i32) {
    let limit = (r.right - r.left).min(r.bottom - r.top);
    let diameter = diameter.min(limit / 2 * 2);
    if (2..=126).contains(&diameter) && unsafe { RectVisible(dc, &r) } != 0 {
        blend_corners(
            dc,
            r,
            Key {
                diameter,
                fill: matte,
                edge,
                outside: true,
            },
        );
    }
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
    if !blend_corners(
        dc,
        r,
        Key {
            diameter,
            fill,
            edge,
            outside: false,
        },
    ) {
        return false;
    }
    straight_edges(dc, r, side, fill, edge);
    true
}

fn blend_corners(dc: HDC, r: RECT, key: Key) -> bool {
    let side = (key.diameter + 1) / 2;
    let size = 2 * side as usize;
    CORNERS
        .with_borrow_mut(|cache| {
            if cache.as_ref().is_none_or(|atlas| atlas.stride < size) {
                *cache = Atlas::new(dc, size);
            }
            let atlas = cache.as_mut()?;
            let row = atlas.row(key, size)?;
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
        })
        .is_some()
}

fn straight_edges(dc: HDC, r: RECT, side: i32, fill: u32, edge: u32) {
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
}
