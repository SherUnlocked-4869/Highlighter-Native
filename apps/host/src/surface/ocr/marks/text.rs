//! OCR returns line boxes. Keep a stable grapheme index independent of the
//! pin's current scale or scroll position, with UTF-16 boundaries for copy.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Row {
    start: usize,
    offsets: Vec<usize>,
    stops: Vec<i32>,
    vertical: bool,
}

impl Row {
    fn end(&self) -> usize {
        self.start + self.offsets.len() - 1
    }

    fn advance(&self, i: usize, length: i32) -> i32 {
        let end = i64::from((*self.stops.last().unwrap()).max(1));
        ((i64::from(self.stops[i]) * i64::from(length) + end / 2) / end) as i32
    }

    fn caret(&self, area: Area, point: Pt) -> usize {
        let (distance, length) = if self.vertical {
            (point.1 - area.y, area.h)
        } else {
            (point.0 - area.x, area.w)
        };
        let mut lo = 0;
        let mut hi = self.stops.len() - 1;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let left = self.advance(mid, length);
            let right = self.advance(mid + 1, length);
            if distance < left.midpoint(right) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.start + lo
    }
}

pub(super) fn append(rows: &mut Vec<Row>, result: &ResultText) {
    if rows.len() >= result.lines.len() {
        return;
    }
    let dc = unsafe { CreateCompatibleDC(null_mut()) };
    if !dc.is_null() {
        dib::select_caption_font(dc);
    }
    for (rect, units) in &result.lines[rows.len()..] {
        let start = rows.last().map_or(0, Row::end);
        let mut offsets = vec![0];
        let mut advances = vec![0; units.len()];
        let mut size = SIZE::default();
        let vertical = rect.h > rect.w * 2;
        let measured = !vertical
            && !dc.is_null()
            && !units.is_empty()
            && unsafe {
                GetTextExtentExPointW(
                    dc,
                    units.as_ptr(),
                    units.len() as i32,
                    i32::MAX,
                    null_mut(),
                    advances.as_mut_ptr(),
                    &mut size,
                ) != 0
            };
        let mut pos = 0;
        let mut stops = vec![0];
        for grapheme in String::from_utf16_lossy(units).graphemes(true) {
            pos += grapheme.encode_utf16().count();
            offsets.push(pos);
            let previous = *stops.last().unwrap();
            stops.push(if measured {
                advances[pos - 1].max(previous + 1)
            } else {
                previous + 1
            });
        }
        rows.push(Row {
            start,
            offsets,
            stops,
            vertical,
        });
    }
    if !dc.is_null() {
        unsafe {
            DeleteDC(dc);
        }
    }
}

pub(super) struct Scene<'a> {
    pub screen: Area,
    pub top: i32,
    pub image: Area,
    pub source: Area,
    pub result: &'a ResultText,
    pub rows: &'a [Row],
}

impl Scene<'_> {
    pub fn length(&self) -> usize {
        self.rows.last().map_or(0, Row::end)
    }

    fn bounds(&self, index: usize) -> Area {
        let a = self.result.lines[index].0;
        let project = |v: i32, scale: i32, size: i32| {
            (i64::from(v) * i64::from(scale) / i64::from(size.max(1))) as i32
        };
        let x = |v| self.image.x + project(v, self.image.w, self.source.w);
        let y = |v| self.image.y + project(v, self.image.h, self.source.h);
        Area {
            x: x(a.x),
            y: y(a.y),
            w: x(a.x + a.w) - x(a.x),
            h: y(a.y + a.h) - y(a.y),
        }
    }

    pub fn hit(&self, p: Pt, nearest: bool) -> Option<(usize, usize)> {
        let mut best = None;
        let mut distance = i64::MAX;
        for (i, row) in self.rows.iter().enumerate().rev() {
            let a = self.bounds(i);
            if a.w < 1 || a.h < 1 || row.end() == row.start {
                continue;
            }
            if inside(a, p) {
                return Some((i, row.caret(a, p)));
            }
            if nearest {
                let dx = i64::from(p.0 - p.0.clamp(a.x, a.x + a.w));
                let dy = i64::from(p.1 - p.1.clamp(a.y, a.y + a.h));
                let d = dx * dx + dy * dy;
                if d < distance {
                    distance = d;
                    best = Some((i, row.caret(a, p)));
                }
            }
        }
        best
    }

    pub fn line(&self, index: usize) -> Selection {
        let row = &self.rows[index];
        Selection(row.start, row.end())
    }

    pub fn word(&self, index: usize, caret: usize) -> Selection {
        let row = &self.rows[index];
        let local = (caret - row.start).min(row.offsets.len() - 2);
        let units = &self.result.lines[index].1;
        let mut start = 0;
        for word in String::from_utf16_lossy(units).split_word_bounds() {
            let end = start + word.encode_utf16().count();
            if row.offsets[local] < end {
                let lo = row
                    .offsets
                    .partition_point(|&n| n <= start)
                    .saturating_sub(1);
                let hi = row.offsets.partition_point(|&n| n < end);
                return Selection(row.start + lo, row.start + hi);
            }
            start = end;
        }
        Selection(row.start + local, row.start + local + 1)
    }

    pub fn step(&self, caret: usize, key: u16) -> usize {
        match key {
            VK_LEFT => return caret.saturating_sub(1),
            VK_RIGHT => return (caret + 1).min(self.length()),
            _ => {}
        }
        let i = self
            .rows
            .partition_point(|row| row.end() <= caret)
            .min(self.rows.len().saturating_sub(1));
        let Some(line) = self.rows.get(i) else {
            return 0;
        };
        let target = if key == VK_UP {
            if i == 0 {
                return 0;
            }
            i - 1
        } else {
            i + 1
        };
        self.rows.get(target).map_or(self.length(), |next| {
            (next.start + caret - line.start).min(next.end())
        })
    }

    pub fn copy(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        for (row, (_, units)) in self.rows.iter().zip(&self.result.lines) {
            let start = range.start.max(row.start);
            let end = range.end.min(row.end());
            if start >= end {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            let slice = row.offsets[start - row.start]..row.offsets[end - row.start];
            out.push_str(&String::from_utf16_lossy(&units[slice]));
        }
        out
    }

    pub fn fragments(&self, range: Range<usize>, mut draw: impl FnMut(Area, bool)) {
        let first = self.rows.partition_point(|row| row.end() <= range.start);
        for (i, row) in self.rows.iter().enumerate().skip(first) {
            if row.start >= range.end {
                break;
            }
            let start = range.start.max(row.start) - row.start;
            let end = range.end.min(row.end()) - row.start;
            let mut a = self.bounds(i);
            if start >= end
                || a.w < 1
                || a.h < 1
                || a.x + a.w <= 0
                || a.y + a.h <= 0
                || a.x >= self.screen.w
                || a.y >= self.screen.h
            {
                continue;
            }
            let (offset, length) = if row.vertical {
                (&mut a.y, &mut a.h)
            } else {
                (&mut a.x, &mut a.w)
            };
            let edge = row.advance(start, *length);
            *offset += edge;
            *length = (row.advance(end, *length) - edge).max(1);
            draw(a, row.vertical);
        }
    }
}
