//! A single top-down grayscale crop for the local recognition engines.
//! All bounds use physical pixels with an exclusive right and bottom edge.
use super::Result;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_SIDE: u32 = 3000;
const MAX_PIXELS: u64 = 80_000_000;
const INVALID: &str = "超过本机识别尺寸限制";
pub(super) const CANCELLED: &str = "识别已取消";

pub struct Image {
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) pixels: Vec<u8>,
    source: [u32; 4],
}

fn dimensions(w: u32, h: u32) -> Result<(u32, u32)> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(INVALID);
    }
    let long = w.max(h).max(MAX_SIDE);
    let scale = |n: u32| (u64::from(n) * u64::from(MAX_SIDE) / u64::from(long)).max(1) as u32;
    Ok((scale(w), scale(h)))
}

impl Image {
    pub fn bgra(
        w: u32,
        h: u32,
        pixels: &[u8],
        bottom_up: bool,
        rect: [u32; 4],
        cancel: &AtomicBool,
    ) -> Result<Self> {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED);
        }
        let [left, top, right, bottom] = rect;
        if left >= right
            || top >= bottom
            || right > w
            || bottom > h
            || u64::from(w) * u64::from(h) > MAX_PIXELS
            || pixels.len() != w as usize * h as usize * 4
        {
            return Err(INVALID);
        }
        let (width, height) = dimensions(right - left, bottom - top)?;
        let row = move |y: u32| {
            let y = if bottom_up { h - 1 - y } else { y };
            let start = y as usize * w as usize;
            let bytes = &pixels[4 * (start + left as usize)..4 * (start + right as usize)];
            bytes.as_chunks::<4>().0.iter().map(|&[b, g, r, _]| {
                ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
            })
        };
        Self::from_rows(rect, width, height, row, cancel)
    }

    pub fn gray(w: u32, h: u32, pixels: Vec<u8>) -> Result<Self> {
        let (width, height) = dimensions(w, h)?;
        if pixels.len() != w as usize * h as usize {
            return Err(INVALID);
        }
        let source = [0, 0, w, h];
        if (w, h) == (width, height) {
            return Ok(Self {
                w,
                h,
                pixels,
                source,
            });
        }
        let pixels = pixels.as_slice();
        let row = move |y: u32| {
            let start = y as usize * w as usize;
            pixels[start..start + w as usize].iter().copied()
        };
        Self::from_rows(source, width, height, row, &AtomicBool::new(false))
    }

    fn from_rows<I: Iterator<Item = u8>>(
        source: [u32; 4],
        w: u32,
        h: u32,
        row: impl Fn(u32) -> I,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let [left, top, right, bottom] = source;
        let (sw, sh) = (right - left, bottom - top);
        let mut pixels = Vec::with_capacity((w * h) as usize);
        if (sw, sh) == (w, h) {
            for y in top..bottom {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CANCELLED);
                }
                pixels.extend(row(y));
            }
        } else {
            // Integer area filtering. An input pixel spans w × h units and
            // each output pixel spans sw × sh units. Carry any fractional
            // coverage into the next column/row, rounding only once. One
            // accumulator row suffices even for a very tall screenshot.
            let area = u64::from(sw) * u64::from(sh);
            let mut sums = vec![0u64; w as usize];
            let mut remaining_y = sh;
            for y in top..bottom {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CANCELLED);
                }
                let weight = h.min(remaining_y);
                let mut remaining_x = sw;
                let mut sum = 0u64;
                let mut column = 0;
                for (x, gray) in row(y).enumerate() {
                    if x & 0x3fff == 0 && cancel.load(Ordering::Relaxed) {
                        return Err(CANCELLED);
                    }
                    let gray = u64::from(gray);
                    if remaining_x > w {
                        sum += gray * u64::from(w);
                        remaining_x -= w;
                        continue;
                    }
                    sum += gray * u64::from(remaining_x);
                    sums[column] += sum * u64::from(weight);
                    if remaining_y <= h {
                        pixels.push(((sums[column] + area / 2) / area) as u8);
                        sums[column] = sum * u64::from(h - weight);
                    }
                    let carry = w - remaining_x;
                    sum = gray * u64::from(carry);
                    remaining_x = sw - carry;
                    column += 1;
                }
                remaining_y = if remaining_y <= h {
                    sh - (h - weight)
                } else {
                    remaining_y - h
                };
            }
        }
        Ok(Self {
            w,
            h,
            pixels,
            source,
        })
    }

    pub fn map(&self, rect: [u32; 4]) -> Option<[u32; 4]> {
        self.map_edges(rect.map(f64::from))
    }

    // WinRT supplies fractional word edges. Round outwards only after
    // undoing the crop scale to avoid adding entire rows in a long image.
    pub(super) fn map_edges(&self, rect: [f64; 4]) -> Option<[u32; 4]> {
        let [x0, y0, x1, y1] = rect;
        if !rect.into_iter().all(f64::is_finite) || x1 <= x0 || y1 <= y0 {
            return None;
        }
        let [left, top, right, bottom] = self.source;
        let x =
            |v: f64| v.clamp(0., f64::from(self.w)) * f64::from(right - left) / f64::from(self.w);
        let y =
            |v: f64| v.clamp(0., f64::from(self.h)) * f64::from(bottom - top) / f64::from(self.h);
        let l = left + x(x0).floor() as u32;
        let t = top + y(y0).floor() as u32;
        let r = left + x(x1).ceil() as u32;
        let b = top + y(y1).ceil() as u32;
        (l < r && t < b).then_some([l, t, r, b])
    }
}
