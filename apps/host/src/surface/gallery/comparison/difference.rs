//! Compare only the two locked, flattened revisions. Stream native PNG
//! scanlines together. A downsampled overview cannot prove equality.
use super::*;
use thumbnail::png_bgr;
#[cfg(test)]
mod tests;

const EDGE: usize = 16;
// Under comparison_size, ceil(w/16) * ceil(h/16) is below 70,000.
// Two bytes per block plus a bounded four-byte flood stack, not two DIBs.
const MAX_BLOCKS: usize = 70_000;
const MAX_REGIONS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Difference {
    /// Origin and size of a connected set of changed 16 × 16 blocks.
    pub rect: [u32; 4],
    /// An actual differing pixel to reveal, including for hollow shapes.
    pub first: [u32; 2],
}

pub struct Differences {
    pub regions: Vec<Difference>,
    /// Count all components but bound the number of navigation targets.
    pub total: usize,
}

impl ComparisonImage {
    pub fn differences(&self, other: &Self, cancelled: impl Fn() -> bool) -> Option<Differences> {
        let (w, h) = (self.item.width, self.item.height);
        if !comparison_size(w, h) || (w, h) != (other.item.width, other.item.height) || cancelled()
        {
            return None;
        }
        let open = |image: &Self| {
            let item = &image.item;
            if Identity::read(&image._lock, false).ok()? != (item.bytes, item.file) || cancelled() {
                return None;
            }
            // Open independent readers. File::try_clone would share offsets
            // with the lock and a cancelled comparison still winding down.
            item.expanded()
        };
        let mut a = open(self)?;
        let mut b = open(other)?;
        let channels = [a.channels, b.channels];
        let mut blocks = Blocks::new(w, h)?;
        for y in 0..h as usize {
            if cancelled() {
                return None;
            }
            let left = a.next()?;
            let right = b.next()?;
            blocks.scan(y, left, right, channels);
        }
        // A truncated PNG or a changed library must never be reported as equal.
        if cancelled() {
            return None;
        }
        a.finish(&self.item, true)?;
        if cancelled() {
            return None;
        }
        b.finish(&other.item, true)?;
        blocks.merge(cancelled)
    }
}

struct Blocks {
    w: usize,
    h: usize,
    stride: usize,
    first: Vec<u16>,
}

impl Blocks {
    fn new(width: u32, height: u32) -> Option<Self> {
        if !comparison_size(width, height) {
            return None;
        }
        let (w, h) = (width as usize, height as usize);
        let stride = w.div_ceil(EDGE);
        let cells = stride.checked_mul(h.div_ceil(EDGE))?;
        if cells > MAX_BLOCKS {
            return None;
        }
        let mut first = Vec::new();
        first.try_reserve_exact(cells).ok()?;
        first.resize(cells, 0);
        Some(Self {
            w,
            h,
            stride,
            first,
        })
    }

    fn scan(&mut self, y: usize, a: &[u8], b: &[u8], [ac, bc]: [usize; 2]) {
        if ac == bc && a == b {
            return;
        }
        let start = y / EDGE * self.stride;
        let chunks = a.chunks(EDGE * ac).zip(b.chunks(EDGE * bc));
        for (slot, (left, right)) in self.first[start..].iter_mut().zip(chunks) {
            if *slot != 0 || (ac == bc && left == right) {
                continue;
            }
            if let Some(x) = left
                .chunks_exact(ac)
                .zip(right.chunks_exact(bc))
                .position(|(p, q)| png_bgr(p) != png_bgr(q))
            {
                *slot = (1 + (y % EDGE) * EDGE + x) as u16;
            }
        }
    }

    fn merge(mut self, cancelled: impl Fn() -> bool) -> Option<Differences> {
        let mut result = Differences {
            regions: Vec::new(),
            total: 0,
        };
        let count = self.first.len();
        let mut stack = Vec::new();
        stack.try_reserve_exact(count).ok()?;
        for seed in 0..count {
            if seed % 256 == 0 && cancelled() {
                return None;
            }
            let value = std::mem::take(&mut self.first[seed]);
            if value == 0 {
                continue;
            }
            let offset = value as usize - 1;
            let (x, y) = (seed % self.stride * EDGE, seed / self.stride * EDGE);
            let first = [(x + offset % EDGE) as u32, (y + offset / EDGE) as u32];
            let (mut left, mut right, mut bottom) = (x, x + EDGE, y + EDGE);
            stack.push(seed as u32);
            let mut visited = 0;
            while let Some(i) = stack.pop() {
                visited += 1;
                if visited % 256 == 0 && cancelled() {
                    return None;
                }
                let i = i as usize;
                let (column, row) = (i % self.stride, i / self.stride);
                left = left.min(column * EDGE);
                right = right.max((column + 1) * EDGE);
                bottom = bottom.max((row + 1) * EDGE);
                // Join shared edges, not diagonal corners or a wrapped row.
                let mut visit = |j: usize| {
                    if std::mem::take(&mut self.first[j]) != 0 {
                        stack.push(j as u32);
                    }
                };
                if column > 0 {
                    visit(i - 1);
                }
                if column + 1 < self.stride {
                    visit(i + 1);
                }
                if row > 0 {
                    visit(i - self.stride);
                }
                if i + self.stride < count {
                    visit(i + self.stride);
                }
            }
            result.total += 1;
            if result.regions.len() < MAX_REGIONS {
                result.regions.push(Difference {
                    first,
                    rect: [
                        left as u32,
                        y as u32,
                        (right.min(self.w) - left) as u32,
                        (bottom.min(self.h) - y) as u32,
                    ],
                });
            }
        }
        (!cancelled()).then_some(result)
    }
}
