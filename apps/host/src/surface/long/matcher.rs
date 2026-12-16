//! Scroll displacement between two top-down captures. Keep only the samples
//! needed for registration, so a previous frame need not retain its bitmap.
const COARSE_KEEP: usize = 32;
const FINE_CENTERS: usize = 8;
const RADIUS: i32 = 4;
const MATCH_THRESHOLD: f64 = 24.;
const MARGIN_SCALE: f64 = 8.;

#[derive(Default)]
pub(super) struct Frame {
    shape: (usize, usize, bool),
    still: Vec<u8>,
    profile: Vec<f64>,
    // One contiguous sample strip per row (vertical) or column (horizontal).
    lines: Vec<u8>,
    stride: usize,
}

fn offsets(shift: i32) -> (usize, usize) {
    (shift.max(0) as usize, (-shift).max(0) as usize)
}

fn nearby(a: i32, b: i32) -> bool {
    a.signum() == b.signum() && a.abs_diff(b) <= 5
}

impl Frame {
    pub(super) fn new(w: usize, h: usize, bgra: &[u8], horizontal: bool) -> Self {
        if w == 0
            || h == 0
            || w.max(h) > (i32::MAX - RADIUS) as usize
            || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(bgra.len())
        {
            return Self::default();
        }
        let (axis, cross) = if horizontal { (w, h) } else { (h, w) };
        let inset = cross * 6 / 100;
        let span = cross - 2 * inset;
        let step = (span / 48).max(1);
        let stride = span.div_ceil(step);
        let still_step = (w * h / 12_000).max(1);
        let mut frame = Self {
            shape: (w, h, horizontal),
            still: Vec::with_capacity((w * h).div_ceil(still_step)),
            profile: vec![0.; axis],
            lines: vec![0; axis * stride],
            stride,
        };
        // Read each BGRA pixel once in memory order even for a horizontal
        // scroll. Only a scanline of full-resolution gray is needed.
        let mut row = Vec::with_capacity(w);
        let mut next_still = 0;
        for (y, source) in bgra.chunks_exact(w * 4).enumerate() {
            row.clear();
            row.extend(source.chunks_exact(4).map(|p| {
                ((299 * u32::from(p[2]) + 587 * u32::from(p[1]) + 114 * u32::from(p[0]) + 500)
                    / 1000) as u8
            }));
            while next_still < w {
                frame.still.push(row[next_still]);
                next_still += still_step;
            }
            next_still -= w;
            if horizontal {
                for (total, &gray) in frame.profile.iter_mut().zip(&row) {
                    *total += f64::from(gray);
                }
                if (inset..h - inset).contains(&y) && (y - inset) % step == 0 {
                    let sample = (y - inset) / step;
                    for (line, &gray) in frame.lines.chunks_exact_mut(stride).zip(&row) {
                        line[sample] = gray;
                    }
                }
            } else {
                frame.profile[y] = row.iter().map(|&v| u64::from(v)).sum::<u64>() as f64;
                let line = &mut frame.lines[y * stride..(y + 1) * stride];
                for (out, &gray) in line
                    .iter_mut()
                    .zip(row[inset..w - inset].iter().step_by(step))
                {
                    *out = gray;
                }
            }
        }
        for mean in &mut frame.profile {
            *mean /= cross as f64;
        }
        frame
    }

    fn peaks(&self, next: &Self, min: usize, max: usize) -> Vec<i32> {
        let mut kept: Vec<(i32, f64)> = Vec::with_capacity(COARSE_KEEP);
        // Preserve the original tie order: forward first, then backward,
        // smaller amounts first within each direction.
        for direction in [1, -1] {
            'candidate: for amount in min..=max {
                let shift = direction * amount as i32;
                let (old, new) = offsets(shift);
                let overlap = self.profile.len() - amount;
                let step = (overlap / 720).max(1);
                let count = overlap.div_ceil(step);
                let cutoff = kept.get(COARSE_KEEP - 1).map_or(f64::INFINITY, |c| c.1);
                let budget = cutoff * count as f64;
                let mut total = 0.;
                for (n, line) in (0..overlap).step_by(step).enumerate() {
                    total += (self.profile[old + line] - next.profile[new + line]).abs();
                    if n % 8 == 7 && total > budget {
                        continue 'candidate;
                    }
                }
                let score = total / count as f64;
                if score >= cutoff {
                    continue;
                }
                if kept.len() == COARSE_KEEP {
                    kept.pop();
                }
                let at = kept.partition_point(|c| c.1 <= score);
                kept.insert(at, (shift, score));
            }
        }
        let mut peaks = Vec::with_capacity(FINE_CENTERS);
        for (shift, _) in kept {
            if !peaks
                .iter()
                .any(|&other| shift.abs_diff(other) <= RADIUS as u32)
            {
                peaks.push(shift);
                if peaks.len() == FINE_CENTERS {
                    break;
                }
            }
        }
        peaks
    }

    fn line(&self, index: usize) -> &[u8] {
        &self.lines[index * self.stride..(index + 1) * self.stride]
    }

    fn refine(&self, next: &Self, shift: i32, limit: f64) -> Option<f64> {
        let (old, new) = offsets(shift);
        let overlap = self.profile.len() - old - new;
        let step = (overlap / 180).max(1);
        let samples = overlap.div_ceil(step) * self.stride;
        // All remaining terms are non-negative. Reject only if even a
        // perfect remainder cannot bring this candidate below the limit.
        let budget = limit * samples as f64;
        let mut total = 0u64;
        let mut remaining = 48;
        for line in (0..overlap).step_by(step) {
            for (&a, &b) in self.line(old + line).iter().zip(next.line(new + line)) {
                total += u64::from(a.abs_diff(b));
                remaining -= 1;
                if remaining == 0 {
                    if total as f64 > budget {
                        return None;
                    }
                    remaining = 48;
                }
            }
        }
        Some(total as f64 / samples as f64)
    }

    fn sticky(&self, next: &Self) -> (usize, usize) {
        let axis = self.profile.len();
        let fixed = |&i: &usize| {
            let mut difference = 0usize;
            for (&a, &b) in self.line(i).iter().zip(next.line(i)) {
                difference += usize::from(a.abs_diff(b));
                if difference * 2 > self.stride * 3 {
                    return false;
                }
            }
            true
        };
        let start = (0..axis).take_while(fixed).count();
        if start == axis {
            return (0, 0);
        }
        let end = (0..axis).rev().take_while(fixed).count();
        let max = ((axis / 2).saturating_sub(1)).min(axis * 4 / 10).max(1);
        let (start, end) = (start.min(max), end.min(max));
        if start + end > axis - 2 {
            return (0, 0);
        }
        let min = ((axis + 125) / 250).max(2);
        let band = |len| if len >= min { len } else { 0 };
        (band(start), band(end))
    }

    /// Positive shifts expose new content at the bottom or right. None
    /// means that no unique, reliable displacement was found.
    pub(super) fn compare(&self, next: &Self) -> Option<(i32, usize, usize, u8)> {
        if self.shape != next.shape || self.still.is_empty() {
            return None;
        }
        let still: u64 = self
            .still
            .iter()
            .zip(&next.still)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)))
            .sum();
        if still as f64 / self.still.len() as f64 <= 2.8 {
            return Some((0, 0, 0, 100));
        }
        let axis = self.profile.len();
        let min = (axis / 250).max(2);
        let max = (axis * 82 / 100).max(min).min(axis - 1);
        let mut scored = Vec::with_capacity(FINE_CENTERS * (2 * RADIUS + 1) as usize);
        let mut best = (0, f64::INFINITY);
        for center in self.peaks(next, min, max) {
            for shift in center - RADIUS..=center + RADIUS {
                let amount = shift.unsigned_abs() as usize;
                if !(min..=max).contains(&amount) || scored.iter().any(|&(s, _)| s == shift) {
                    continue;
                }
                let limit = if nearby(shift, best.0) {
                    best.1
                } else {
                    best.1 + MARGIN_SCALE
                };
                let score = self.refine(next, shift, limit);
                scored.push((shift, score));
                if let Some(score) = score.filter(|&s| s < best.1) {
                    best = (shift, score);
                }
            }
        }
        if best.1 > MATCH_THRESHOLD {
            return None;
        }
        let second = scored
            .into_iter()
            .filter(|&(shift, _)| !nearby(shift, best.0))
            .filter_map(|(_, score)| score)
            .fold(255., f64::min);
        let margin = second - best.1;
        if margin < 0.8 {
            return None;
        }
        let confidence =
            (1. - best.1 / MATCH_THRESHOLD) * 0.75 + (margin / MARGIN_SCALE).min(1.) * 0.25;
        let (start, end) = self.sticky(next);
        Some((best.0, start, end, (confidence * 100.).round() as u8))
    }
}
