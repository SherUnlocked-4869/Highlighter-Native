//! Verification metadata belongs to the preview, never to exported values.
use super::{Entry, Merge, Table, selection::Pos};
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, HashMap},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Reason {
    Overlap,
    Cross,
    Joined,
    Empty,
    Duplicate,
}

#[derive(Default)]
pub(super) struct Review {
    pub issues: BTreeMap<Pos, Reason>,
    bounds: BTreeMap<Pos, [u32; 4]>,
    pub samples: BTreeMap<Pos, Sample>,
}

pub(super) struct Sample {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

fn covered(m: &Merge, columns: usize) -> impl Iterator<Item = usize> + '_ {
    (m.row..m.row + m.row_span).flat_map(move |row| {
        let start = row * columns + m.col;
        start..start + m.col_span
    })
}

pub(super) fn validate(rows: &[Vec<Entry>], columns: usize, merges: &mut Vec<Merge>) -> Review {
    let mut review = Review::default();
    let mut flag = |row: usize, entry: &Entry, reason| {
        let pos = Pos {
            row,
            col: entry.col,
        };
        review.issues.insert(pos, reason);
        review.bounds.insert(pos, entry.bounds);
    };
    for (row, entries) in rows.iter().enumerate() {
        for entry in entries.iter().filter(|e| e.joined) {
            flag(row, entry, Reason::Joined);
        }
    }
    if merges.is_empty() {
        return review;
    }
    // Reject spans covering any other occupied origin. Check the sparse row
    // first, so dense grids do not enumerate every possible span.
    let mut unseen = std::collections::BTreeSet::new();
    merges.retain(|m| {
        let mut ok = true;
        for (row, entries) in rows.iter().enumerate().skip(m.row).take(m.row_span) {
            let from = m.col + usize::from(row == m.row);
            let start = entries.partition_point(|e| e.col < from);
            let end = m.col + m.col_span;
            if entries.get(start).is_some_and(|e| e.col < end) {
                if unseen.is_empty() {
                    unseen.extend(rows.iter().enumerate().flat_map(|(row, cells)| {
                        cells.iter().map(move |e| Pos { row, col: e.col })
                    }));
                }
                let range = Pos { row, col: from }..Pos { row, col: end };
                while let Some(&pos) = unseen.range(range.clone()).next() {
                    unseen.remove(&pos);
                    let cell = entries.partition_point(|e| e.col < pos.col);
                    flag(row, &entries[cell], Reason::Overlap);
                }
                ok = false;
            }
        }
        ok
    });
    // Two otherwise valid spans can cross in an EMPTY coordinate. Count
    // first, then remove every participant together. At most 2048 × 256 B.
    if merges.len() > 1 {
        let mut occupancy = vec![0u8; rows.len() * columns];
        for i in merges.iter().flat_map(|m| covered(m, columns)) {
            occupancy[i] = occupancy[i].saturating_add(1);
        }
        merges.retain(|m| {
            if covered(m, columns).any(|i| occupancy[i] > 1) {
                if let Some(entry) = rows[m.row].iter().find(|e| e.col == m.col) {
                    flag(m.row, entry, Reason::Cross);
                }
                false
            } else {
                true
            }
        });
    }
    review
}

impl Review {
    // The OCR buffer is borrowed. Keep small, immutable excerpts only for
    // flagged cells. Never retain a second full screenshot for the dialog.
    pub(super) fn sample(
        &mut self,
        w: u32,
        h: u32,
        pixels: &[u8],
        bottom_up: bool,
        cancel: &AtomicBool,
    ) {
        let mut budget = 2 * 1024 * 1024;
        if u64::from(w) * u64::from(h) > (pixels.len() / 4) as u64 {
            return;
        }
        for (pos, [x, y, r, b]) in std::mem::take(&mut self.bounds) {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            let (x, y) = (x.saturating_sub(4), y.saturating_sub(3));
            let (r, b) = (r.saturating_add(4).min(w), b.saturating_add(3).min(h));
            if x >= r || y >= b {
                continue;
            }
            let step = (r - x).div_ceil(240).max((b - y).div_ceil(48));
            let width = (r - x).div_ceil(step);
            let height = (b - y).div_ceil(step);
            let bytes = (width * height * 4) as usize;
            if bytes > budget {
                continue;
            }
            budget -= bytes;
            let mut bgra = Vec::with_capacity(bytes);
            for j in (y..b).step_by(step as usize) {
                let row = (if bottom_up { h - 1 - j } else { j }) as usize;
                for i in (x..r).step_by(step as usize) {
                    let offset = (row * w as usize + i as usize) * 4;
                    bgra.extend_from_slice(&pixels[offset..offset + 4]);
                }
            }
            self.samples.insert(
                pos,
                Sample {
                    w: width as i32,
                    h: height as i32,
                    bgra,
                },
            );
        }
    }
}

// Only the user-chosen column is subject to a uniqueness check. Ignore
// intentional blanks in accepted merged regions.
pub(super) fn column(table: &Table, col: usize) -> BTreeMap<Pos, Reason> {
    let mut occupied = vec![false; table.rows.len()];
    for m in &table.merges {
        if (m.col..m.col + m.col_span).contains(&col) {
            let start = m.row + usize::from(col == m.col);
            occupied[start..m.row + m.row_span].fill(true);
        }
    }
    let mut seen = HashMap::new();
    let mut checks = BTreeMap::new();
    for (row, skip) in occupied.into_iter().enumerate() {
        if skip {
            continue;
        }
        let pos = Pos { row, col };
        let text = table.get(pos).trim();
        if text.is_empty() {
            checks.insert(pos, Reason::Empty);
        } else if let Some(previous) = seen.insert(text, pos) {
            checks.insert(previous, Reason::Duplicate);
            checks.insert(pos, Reason::Duplicate);
        }
    }
    checks
}
