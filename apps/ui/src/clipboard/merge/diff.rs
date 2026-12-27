//! Exact, read-only comparison of two complete records. Align changed runs
//! while the line matrix is cheap. Never allocate an unbounded edit graph.
use super::{AtomicBool, Ordering, STALE};
use std::{collections::HashMap, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

const MATRIX: usize = 300_000;
const LINES: usize = 8_192;
const CONTEXT: usize = 28;
const SHOW: usize = 128;

pub(super) struct Comparison {
    records: [String; 2],
    lines: [Vec<Range<usize>>; 2],
    rows: Vec<[Option<usize>; 2]>,
    pub(super) current: usize,
    pub(super) swapped: bool,
    pub(super) visible: bool,
    pub(super) by_position: bool,
    cached: std::cell::OnceCell<[Fragment; 2]>,
}

pub(super) struct Fragment {
    pub(super) line: Option<usize>,
    pub(super) text: String,
    pub(super) mark: Range<usize>,
    pub(super) clipped: bool,
}

fn split(text: &str) -> Option<Vec<Range<usize>>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut iter = text.char_indices().peekable();
    while let Some((i, ch)) = iter.next() {
        if !matches!(ch, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            continue;
        }
        if lines.len() >= LINES {
            return None;
        }
        let end = if ch == '\r' && iter.next_if(|(_, ch)| *ch == '\n').is_some() {
            i + 2
        } else {
            i + ch.len_utf8()
        };
        lines.push(start..end);
        start = end;
    }
    if start < text.len() {
        if lines.len() >= LINES {
            return None;
        }
        lines.push(start..text.len());
    }
    Some(lines)
}

fn add_block(rows: &mut Vec<[Option<usize>; 2]>, a: Range<usize>, b: Range<usize>) {
    for i in 0..a.len().max(b.len()) {
        rows.push([
            (i < a.len()).then_some(a.start + i),
            (i < b.len()).then_some(b.start + i),
        ]);
    }
}

impl Comparison {
    pub(super) fn new(records: [String; 2], stop: &AtomicBool) -> Result<Self, &'static str> {
        let mut view = Self {
            records,
            lines: Default::default(),
            rows: Vec::new(),
            current: 0,
            cached: Default::default(),
            swapped: false,
            visible: true,
            by_position: false,
        };
        if stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let mut keys = [Vec::new(), Vec::new()];
        let mut intern = HashMap::new();
        for (n, text) in view.records.iter().enumerate() {
            let lines = split(text).ok_or_else(|| {
                platform_win::locale::pick(
                    "行数超过 8192，未完成比较。请缩小范围。",
                    "Too many lines to compare. Choose records with up to 8192 lines each.",
                    "行數超過 8192，未完成比較。請縮小範圍。",
                )
            })?;
            for range in &lines {
                let value = intern.len();
                keys[n].push(*intern.entry(&text[range.clone()]).or_insert(value));
            }
            view.lines[n] = lines;
        }
        let [a, b] = &keys;
        if stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        if a == b {
            return Ok(view);
        }
        let prefix = a.iter().zip(b).take_while(|(l, r)| l == r).count();
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(l, r)| l == r)
            .count();
        let a = &a[prefix..a.len() - suffix];
        let b = &b[prefix..b.len() - suffix];
        let (n, m) = (a.len(), b.len());
        let cells = (n + 1) * (m + 1);
        if cells > MATRIX {
            view.by_position = true;
            for i in 0..n.max(m) {
                if a.get(i) != b.get(i) {
                    view.rows
                        .push([(i < n).then_some(prefix + i), (i < m).then_some(prefix + i)]);
                }
            }
        } else {
            // IDs are interned by the exact line including its line ending.
            // Each cell therefore has constant cost even for a 70 KiB line.
            let at = |i: usize, j: usize| i * (m + 1) + j;
            let mut lengths = vec![0u16; cells];
            for i in (0..n).rev() {
                if stop.load(Ordering::Acquire) {
                    return Err(STALE);
                }
                for j in (0..m).rev() {
                    lengths[at(i, j)] = if a[i] == b[j] {
                        1 + lengths[at(i + 1, j + 1)]
                    } else {
                        lengths[at(i + 1, j)].max(lengths[at(i, j + 1)])
                    };
                }
            }
            let (mut i, mut j, mut left, mut right) = (0, 0, 0, 0);
            while i < n && j < m {
                if a[i] == b[j] {
                    add_block(
                        &mut view.rows,
                        prefix + left..prefix + i,
                        prefix + right..prefix + j,
                    );
                    i += 1;
                    j += 1;
                    left = i;
                    right = j;
                } else if lengths[at(i + 1, j)] >= lengths[at(i, j + 1)] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
            add_block(
                &mut view.rows,
                prefix + left..prefix + n,
                prefix + right..prefix + m,
            );
        }
        if view.rows.is_empty() || stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        view.page();
        Ok(view)
    }

    pub(super) fn count(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn step(&mut self, delta: isize) {
        self.cached.take();
        if !self.rows.is_empty() {
            self.current =
                (self.current as isize + delta).rem_euclid(self.rows.len() as isize) as usize;
        }
    }

    pub(super) fn page(&self) -> Option<&[Fragment; 2]> {
        if self.cached.get().is_none() {
            let _ = self.cached.set(self.fragments()?);
        }
        self.cached.get()
    }

    pub(super) fn fragments(&self) -> Option<[Fragment; 2]> {
        let row = self.rows.get(self.current)?;
        let lines: [&str; 2] = std::array::from_fn(|i| {
            row[i].map_or("", |line| &self.records[i][self.lines[i][line].clone()])
        });
        let [left, right] = lines.map(|s| s.graphemes(true).collect::<Vec<_>>());
        let first = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
        let tail = left[first..]
            .iter()
            .rev()
            .zip(right[first..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let mut result = [
            fragment(&left, row[0], first, tail, self.visible),
            fragment(&right, row[1], first, tail, self.visible),
        ];
        if self.swapped {
            result.swap(0, 1);
        }
        Some(result)
    }
}

fn fragment(
    clusters: &[&str],
    line: Option<usize>,
    first: usize,
    tail: usize,
    visible: bool,
) -> Fragment {
    let from = first.saturating_sub(CONTEXT);
    let end = clusters.len() - tail;
    let stop = (first + SHOW).min(end + CONTEXT).min(clusters.len());
    let mut text = if from > 0 {
        "…".to_owned()
    } else {
        String::new()
    };
    let mut mark = 0..0;
    let mut clipped = from > 0 || stop < clusters.len();
    // A missing final grapheme still needs a visible insertion marker.
    for (offset, unit) in clusters[from..stop].iter().copied().chain([""]).enumerate() {
        let index = from + offset;
        if index == first {
            mark.start = text.len();
            if first == end && line.is_some() {
                text.push('∅');
            }
            mark.end = text.len();
        }
        if unit.len() > 512 {
            clipped = true;
            text.push_str(&format!("⟨{} B⟩", unit.len()));
        } else if !visible {
            text.push_str(unit);
        } else {
            text.push_str(match unit {
                "\r\n" => "⟨CRLF⟩",
                "\n" => "⟨LF⟩",
                "\r" => "⟨CR⟩",
                " " => "·",
                "\t" => "⇥",
                "\u{a0}" => "⟨NBSP⟩",
                "\u{200b}" => "⟨U+200B⟩",
                "\u{feff}" => "⟨U+FEFF⟩",
                "\u{2028}" => "⟨LS⟩",
                "\u{2029}" => "⟨PS⟩",
                "\u{85}" => "⟨NEL⟩",
                _ => unit,
            });
        }
        if (first..end).contains(&index) {
            mark.end = text.len();
        }
    }
    if stop < clusters.len() {
        text.push('…');
    }
    Fragment {
        line: line.map(|i| i + 1),
        text,
        mark,
        clipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(left: &str, right: &str) -> Comparison {
        Comparison::new([left.into(), right.into()], &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn line_endings_hidden_spaces_and_clusters_are_visible_in_both_directions() {
        for (a, b, x, y) in [
            ("\r\n", "\n", "⟨CRLF⟩", "⟨LF⟩"),
            (" ", "\u{a0}", "·", "⟨NBSP⟩"),
            ("\u{200b}", "", "⟨U+200B⟩", "∅"),
            ("👩‍👩‍👦", "👩‍👦", "👩‍👩‍👦", "👩‍👦"),
            ("e\u{301}", "é", "e\u{301}", "é"),
        ] {
            let mut c = compare(&format!("A{a}"), &format!("A{b}"));
            assert_eq!(c.count(), 1);
            for (l, r) in [(x, y), (y, x)] {
                let [left, right] = c.fragments().unwrap();
                assert_eq!(&left.text[left.mark], l);
                assert_eq!(&right.text[right.mark], r);
                c.swapped = true;
            }
        }
    }

    #[test]
    fn full_payload_and_middle_insertions_do_not_shift_the_rest_of_the_notice() {
        let prefix = "x".repeat(70 * 1024);
        let c = compare(&format!("{prefix}12"), &format!("{prefix}13"));
        let [l, r] = c.fragments().unwrap();
        assert!(l.clipped && r.clipped);
        assert_eq!(&l.text[l.mark], "2");
        assert_eq!(&r.text[r.mark], "3");
        let mut c = compare("a\nc\nd\ng\n", "a\nb\nc\ng\n");
        assert_eq!(c.rows, [[None, Some(1)], [Some(2), None]]);
        c.step(-1);
        assert_eq!(c.current, 1);
        c.step(1);
        assert_eq!(c.current, 0);
        assert_eq!(compare("same", "same").count(), 0);
    }

    #[test]
    fn repeated_lines_cancel_and_overflow_never_claim_equality() {
        let c = compare(&"a\n".repeat(1200), &"b\n".repeat(1200));
        assert!(c.by_position && c.count() == 1200);
        assert!(
            Comparison::new(["A\n".repeat(9000), "A".into()], &AtomicBool::new(false)).is_err()
        );
        assert!(
            Comparison::new(
                ["A\n".repeat(8193), "A\n".repeat(8193)],
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(compare(&"A\n".repeat(8192), &"A\n".repeat(8192)).count(), 0);
        assert!(Comparison::new(["same".into(), "same".into()], &AtomicBool::new(true)).is_err());
    }
}
