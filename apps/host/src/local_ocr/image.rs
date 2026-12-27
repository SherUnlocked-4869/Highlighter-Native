//! A single top-down crop for the local recognition engines.
//! All bounds use physical pixels with an exclusive right and bottom edge.
use super::{Result, protocol::MAX_INPUT};
use std::sync::atomic::{AtomicBool, Ordering};
mod projection;

const MAX_SIDE: u32 = super::protocol::MAX_SIDE;
const BAND: u32 = 1800;
const OVERLAP: u32 = 96;
const MAX_BANDS: u32 = 6;
const MAX_PIXELS: u64 = 80_000_000;
const INVALID: &str = "超过本机识别尺寸限制";
pub(super) const CANCELLED: &str = "识别已取消";

pub struct Image {
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    channels: u8,
    source: [u32; 4],
}

// Views borrow contiguous rows. Keep one original scale across all bands so
// rounding cannot drift as subsequent text is mapped back onto a long pin.
pub(super) struct Frame<'a> {
    pub w: u32,
    pub h: u32,
    pub pixels: &'a [u8],
    pub channels: u8,
    pub options: [u8; 2],
    image: &'a Image,
    offset: u32,
    start: u32,
    end: u32,
}

pub(super) fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
}

fn dimensions(w: u32, h: u32) -> Result<(u32, u32)> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(INVALID);
    }
    // Long scrolling captures are processed sequentially. Give them the same
    // total Gray8 budget as a square still without crushing every line of text.
    if h > MAX_SIDE && h >= w * 2 {
        let limit = (u64::from(MAX_INPUT) * u64::from(h) / u64::from(w)).isqrt();
        let height = h.min(BAND * MAX_BANDS).min(limit as u32);
        let width = (u64::from(w) * u64::from(height) / u64::from(h)).max(1);
        return Ok((width as u32, height));
    }
    let long = w.max(h).max(MAX_SIDE);
    let scale = |n: u32| (u64::from(n) * u64::from(MAX_SIDE) / u64::from(long)).max(1) as u32;
    Ok((scale(w), scale(h)))
}

impl Image {
    /// Use the same budget as the recognizer when streaming history PNG rows.
    pub(crate) fn target_size(w: u32, h: u32) -> Result<(u32, u32)> {
        dimensions(w, h)
    }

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
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&[b, g, r, _]| [r, g, b])
        };
        // Keep colour when it fits the same per-crop memory budget. In
        // particular, text and background can have nearly identical luma.
        if (width, height) == (right - left, bottom - top) && width * height <= MAX_INPUT / 3 {
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            for y in top..bottom {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CANCELLED);
                }
                rgb.extend(row(y).flatten());
            }
            return Ok(Self {
                w: width,
                h: height,
                pixels: rgb,
                channels: 3,
                source: rect,
            });
        }
        Self::from_rows(rect, width, height, |y| row(y).map(luma), cancel)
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
                channels: 1,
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
            channels: 1,
            source,
        })
    }

    // Prefer a quiet gap between lines. The overlap provides context on
    // both sides even when the image contains no blank separator.
    fn seam(&self, target: u32) -> u32 {
        let channels = self.channels as usize;
        let w = self.w as usize * channels;
        (target - 48..=target + 48)
            .min_by_key(|&y| {
                let at = y as usize * w;
                let row = &self.pixels[at..at + w];
                let previous = &self.pixels[at - w..at];
                let ink: u32 = row
                    .iter()
                    .zip(&row[channels..])
                    .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                    .sum();
                let change: u32 = row
                    .iter()
                    .zip(previous)
                    .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                    .sum();
                (ink + change, y.abs_diff(target))
            })
            .unwrap_or(target)
    }

    pub(super) fn frames(&self, options: [u8; 2]) -> Vec<Frame<'_>> {
        let count = if self.h > MAX_SIDE {
            self.h.div_ceil(BAND)
        } else {
            1
        };
        let mut start = 0u32;
        let stride = self.w * u32::from(self.channels);
        let mut frames = Vec::with_capacity(count as usize);
        for i in 1..=count {
            let end = if i == count {
                self.h
            } else {
                self.seam(i * self.h / count)
            };
            let offset = start.saturating_sub(OVERLAP);
            let bottom = (end + OVERLAP).min(self.h);
            let y = |n: u32| {
                self.source[1]
                    + ((u64::from(n) * u64::from(self.source[3] - self.source[1]))
                        .div_ceil(u64::from(self.h))) as u32
            };
            frames.push(Frame {
                image: self,
                w: self.w,
                h: bottom - offset,
                pixels: &self.pixels[(offset * stride) as usize..(bottom * stride) as usize],
                channels: self.channels,
                options,
                offset,
                start: y(start),
                end: y(end),
            });
            start = end;
        }
        frames
    }
}

impl Frame<'_> {
    pub(super) fn owns(&self, bounds: Option<[u32; 4]>) -> bool {
        bounds.is_none_or(|[_, top, _, bottom]| {
            (self.start..self.end).contains(&((top + bottom) / 2))
        })
    }

    pub(super) fn map(&self, rect: [u32; 4]) -> Option<[u32; 4]> {
        self.map_edges(rect.map(f64::from))
    }

    // WinRT supplies fractional word edges. Round outwards only after
    // undoing the crop scale to avoid adding entire rows in a long image.
    pub(super) fn map_edges(&self, rect: [f64; 4]) -> Option<[u32; 4]> {
        let [x0, y0, x1, y1] = rect;
        if !rect.into_iter().all(f64::is_finite) || x1 <= x0 || y1 <= y0 {
            return None;
        }
        let [left, top, right, bottom] = self.image.source;
        let x =
            |v: f64| v.clamp(0., f64::from(self.w)) * f64::from(right - left) / f64::from(self.w);
        let y = |v: f64| {
            (f64::from(self.offset) + v.clamp(0., f64::from(self.h))) * f64::from(bottom - top)
                / f64::from(self.image.h)
        };
        let l = left + x(x0).floor() as u32;
        let t = top + y(y0).floor() as u32;
        let r = left + x(x1).ceil() as u32;
        let b = top + y(y1).ceil() as u32;
        (l < r && t < b).then_some([l, t, r, b])
    }
}
