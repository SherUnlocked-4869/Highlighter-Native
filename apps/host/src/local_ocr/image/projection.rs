//! Localize a substring of a horizontal Paddle line in the same raster the
//! engine saw. No second recognition pass, desktop read or retained image.
use super::super::privacy::Mask;
use super::*;
use std::ops::Range;

impl Image {
    pub(in crate::local_ocr) fn inline_bounds(
        &self,
        bounds: [u32; 4],
        widths: &[u32],
        hit: Range<usize>,
        budget: &mut u32,
    ) -> Option<Mask> {
        let [l, t, r, b] = bounds;
        let [sx, sy, ex, ey] = self.source;
        if l < sx || t < sy || r > ex || b > ey || l >= r || t >= b {
            return None;
        }
        let sw = ex - sx;
        let sh = ey - sy;
        // A frame may have been downscaled or be one band of a long image.
        // Input rectangles are already in full, uncropped source coordinates.
        let x0 = floor(l - sx, self.w, sw);
        let y0 = floor(t - sy, self.h, sh);
        let x1 = ceil(r - sx, self.w, sw);
        let y1 = ceil(b - sy, self.h, sh);
        let (w, h) = (x1 - x0, y1 - y0);
        if !(7..=256).contains(&h) || w < h * 2 {
            return None;
        }
        *budget = budget.checked_sub(w * h)?;
        let stride = self.w as usize * self.channels as usize;
        let rows = self
            .pixels
            .chunks_exact(stride)
            .skip(y0 as usize)
            .take(h as usize);
        let channels = self.channels as usize;
        let region = rows
            .map(|row| row[x0 as usize * channels..x1 as usize * channels].chunks_exact(channels));

        // Find the dominant background, irrespective of light/dark mode.
        // Keep only a column profile, not a per-pixel mask.
        let mut histogram = [[0u32; 16]; 3];
        for pixel in region.clone().flatten() {
            for (bins, value) in histogram.iter_mut().zip(pixel) {
                bins[(value >> 4) as usize] += 1;
            }
        }
        let mut bg = [0; 3];
        for (v, bins) in bg.iter_mut().zip(&histogram[..channels]) {
            let (bin, &count) = bins.iter().enumerate().max_by_key(|(_, n)| **n)?;
            if count * 2 < w * h {
                return None;
            }
            *v = bin as u8 * 16 + 8;
        }
        let mut ink = vec![false; w as usize];
        let (mut top, mut bottom) = (h, 0);
        for (y, row) in region.enumerate() {
            for (x, pixel) in row.enumerate() {
                if pixel
                    .iter()
                    .zip(bg)
                    .any(|(&value, base)| value.abs_diff(base) >= 34)
                {
                    ink[x] = true;
                    top = top.min(y as u32);
                    bottom = y as u32 + 1;
                }
            }
        }
        let first = ink.iter().position(|&v| v)?;
        let end = ink.iter().rposition(|&v| v)? + 1;
        // A small visible fragment is a poor anchor for the whole line,
        // e.g. a bright label followed by low-contrast text.
        if (end - first) * 4 < w as usize * 3 {
            return None;
        }
        let total = (*widths.last()? - widths[0]) as f32;
        let em = (end - first) as f32 * 100. / total;
        let height = (bottom - top) as f32;
        if height < 5. || !(0.68 * height..=1.7 * height).contains(&em) {
            return None;
        }
        let edge = |index: usize, left: bool| {
            let ratio = (widths[index] - widths[0]) as f32 / total;
            let expected = first as f32 + (end - first) as f32 * ratio;
            gap(&ink[first..end], expected - first as f32, em, left)
                .map(|(x, width)| (x0 + first as u32 + x, floor(width, sw, self.w)))
        };
        // Preserve the original extent on either side that has no safe cut.
        let mut mask = Mask::from(bounds);
        if hit.start > 0
            && let Some((x, pad)) = edge(hit.start, true)
        {
            mask.bounds[0] = (sx + floor(x, sw, self.w)).max(l);
            mask.max_pad[0] = pad;
        }
        if hit.end + 1 < widths.len()
            && let Some((x, pad)) = edge(hit.end, false)
        {
            mask.bounds[2] = (sx + ceil(x, sw, self.w)).min(r);
            mask.max_pad[1] = pad;
        }
        let [left, _, right, _] = mask.bounds;
        let expected = (widths[hit.end] - widths[hit.start]) as f32 / total * (r - l) as f32;
        if right <= left || ((right - left) as f32) < expected * 0.78 {
            return None;
        }
        // Paddle's vertical padding can touch a neighbouring line. Trim
        // only when the full row of ink spans at least a typical glyph.
        // Keep an extra raster pixel before the editor's safety padding.
        if height < 0.85 * em || (left == l && right == r) {
            return Some(mask);
        }
        mask.bounds[1] = t.max(sy + floor(y0 + top.saturating_sub(1), sh, self.h));
        mask.bounds[3] = b.min(sy + ceil(y0 + (bottom + 1).min(h), sh, self.h));
        Some(mask)
    }
}

fn floor(n: u32, a: u32, b: u32) -> u32 {
    (u64::from(n) * u64::from(a) / u64::from(b)) as u32
}
fn ceil(n: u32, a: u32, b: u32) -> u32 {
    (u64::from(n) * u64::from(a)).div_ceil(u64::from(b)) as u32
}

// Prefer a wider blank (field separator) over a narrow inter-letter gap.
// A boundary must be supported by actual pixels on both sides.
fn gap(ink: &[bool], expected: f32, em: f32, left: bool) -> Option<(u32, u32)> {
    let mut best = None;
    let mut score = f32::INFINITY;
    let mut x = 0;
    while x < ink.len() {
        if ink[x] {
            x += 1;
            continue;
        }
        let start = x;
        while x < ink.len() && !ink[x] {
            x += 1;
        }
        let width = (x - start) as f32;
        if width > 1.5 * em && (start as f32..=x as f32).contains(&expected) {
            // This may be an undetected run of faint characters.
            return None;
        }
        let delta = expected.clamp(start as f32, x as f32) - expected;
        let distance = delta.abs();
        let inward = if left { delta } else { -delta };
        // Prefer field separators over narrow inter-letter gaps. Only
        // accept narrow cuts inside the estimate within rounding tolerance.
        let uncertain = width < em * 0.25;
        let penalty = if uncertain { em * 0.35 } else { 0. };
        let cost = distance + inward.max(0.) * 0.8 - width.min(em * 0.85) + penalty;
        let limit = if uncertain { 0.08 } else { 0.3 };
        if distance <= em && inward <= limit * em && cost < score {
            best = Some((if left { x } else { start } as u32, (x - start) as u32));
            score = cost;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faint_value_and_missing_contrast_never_cut_into_the_estimated_value() {
        let mut pixels = vec![245; 120 * 20];
        for row in pixels.chunks_exact_mut(120).skip(2).take(16).step_by(3) {
            row[32..88].fill(228);
        }
        let project = |pixels: &[u8]| {
            let image = Image::gray(120, 20, pixels.to_vec()).unwrap();
            let mut budget = 2400;
            image.inline_bounds(image.source, &[0, 200, 600, 800], 1..2, &mut budget)
        };
        assert!(project(&pixels).is_none());
        for row in pixels.chunks_exact_mut(120).skip(2).take(16).step_by(3) {
            row[2..26].fill(50);
            row[94..118].fill(50);
        }
        assert_eq!(project(&pixels).unwrap(), Mask::from([0, 0, 120, 20]));
    }

    #[test]
    fn map_both_edges_back_to_an_offset_downsampled_source_and_bound_work() {
        let mut pixels = vec![0; 120 * 20];
        for row in pixels.chunks_exact_mut(120).skip(2).take(16).step_by(3) {
            for span in [2..26, 32..88, 94..118] {
                row[span].fill(255);
            }
        }
        let image = Image {
            w: 120,
            h: 20,
            pixels,
            channels: 1,
            source: [17, 53, 257, 93],
        };
        let mut budget = 2400;
        let mut project = |b| image.inline_bounds(b, &[0, 200, 600, 800], 1..2, &mut budget);
        assert!(project([16, 53, 257, 93]).is_none());
        assert!(project([17, 53, 37, 93]).is_none());
        let m = project(image.source).unwrap();
        assert_eq!(m.bounds, [81, 55, 193, 91]);
        assert_eq!(m.max_pad, [12, 12]);
        assert!(project(image.source).is_none());
    }
}
