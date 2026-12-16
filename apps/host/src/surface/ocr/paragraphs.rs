//! Paragraphs refer back to the immutable OCR lines by index. No remote
//! response can create a rectangle or change a line's position.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MAX_BLOCKS: usize = 2000;
const MAX_PARAGRAPHS: usize = 500;
const MAX_SEGMENT: usize = 1200;

pub(super) struct Paragraph {
    pub lines: Vec<usize>,
    pub bounds: Area,
    pub vertical: bool,
    pub translated: Vec<u16>,
}
pub(super) struct Translation {
    pub paragraphs: Vec<Paragraph>,
    pub original: String,
    pub text: String,
    pub failed: usize,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Body,
    List,
    Caption,
    Heading,
}

struct Line {
    text: String,
    area: Area,
}
impl Line {
    fn vertical(&self) -> bool {
        self.area.h * 2 > self.area.w * 3
    }
    fn side(&self) -> i32 {
        self.area.w.min(self.area.h)
    }
    fn kind(&self, typical: f32) -> Kind {
        let text = self.text.trim();
        let lower = text[..text.floor_char_boundary(30)].to_ascii_lowercase();
        if ["fig", "figure", "table", "图", "表", "圖"]
            .iter()
            .any(|&prefix| {
                lower.strip_prefix(prefix).is_some_and(|tail| {
                    let tail = tail.strip_prefix('.').unwrap_or(tail);
                    (!prefix.is_ascii() || tail.starts_with(char::is_whitespace))
                        && tail.trim_start().starts_with(|c: char| c.is_ascii_digit())
                })
            })
        {
            return Kind::Caption;
        }
        let Some(first) = text.chars().next() else {
            return Kind::Body;
        };
        let tail = &text[first.len_utf8()..];
        let number = text.strip_prefix('(').unwrap_or(text);
        let rest = number.trim_start_matches(|c: char| c.is_ascii_digit());
        if ("•●▪◦*–—-".contains(first) && tail.starts_with(char::is_whitespace))
            || ("一二三四五六七八九十".contains(first) && tail.starts_with(['、', '．']))
            || ((1..=4).contains(&(number.len() - rest.len()))
                && rest.starts_with(['.', ')', '、']))
        {
            return Kind::List;
        }
        if self.side() as f32 >= typical * 1.25 {
            Kind::Heading
        } else {
            Kind::Body
        }
    }
}

fn union(a: Area, b: Area) -> Area {
    if a.w == 0 || a.h == 0 {
        return b;
    }
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Area {
        x,
        y,
        w: (a.x + a.w).max(b.x + b.w) - x,
        h: (a.y + a.h).max(b.y + b.h) - y,
    }
}

fn columns(lines: &[Line], mut order: Vec<usize>, vertical: bool, typical: f32) -> Vec<Vec<usize>> {
    order.sort_by_key(|&i| {
        let r = lines[i].area;
        if vertical { -(r.x + r.w) } else { r.x }
    });
    let mut columns: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let r = lines[i].area;
        let column = columns.iter_mut().find(|col| {
            let start = lines[col[0]].area;
            let overlap = (r.x + r.w).min(start.x + start.w) - r.x.max(start.x);
            if vertical {
                return overlap * 5 >= r.w.min(start.w) * 3;
            }
            overlap * 2 > r.w.min(start.w)
                && (r.x - start.x) as f32 <= typical * 1.5
                && !col.iter().any(|&j| {
                    let prev = lines[j].area;
                    ((r.y + r.h).min(prev.y + prev.h) - r.y.max(prev.y)) as f32 > typical * 0.35
                })
        });
        if let Some(col) = column {
            col.push(i);
        } else {
            columns.push(vec![i]);
        }
    }
    columns
}

fn groups(lines: &[Line]) -> Vec<Paragraph> {
    let mut groups: Vec<Paragraph> = Vec::new();
    let make = |i: usize| Paragraph {
        lines: vec![i],
        bounds: lines[i].area,
        vertical: lines[i].vertical(),
        translated: Vec::new(),
    };
    for vertical in [false, true] {
        let order = lines
            .iter()
            .take(MAX_BLOCKS)
            .enumerate()
            .filter(|(_, l)| l.side() > 0 && l.vertical() == vertical)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if order.is_empty() {
            continue;
        }
        let mut sides = order.iter().map(|&i| lines[i].side()).collect::<Vec<_>>();
        sides.sort_unstable();
        let typical = (sides[(sides.len() - 1) / 2] + sides[sides.len() / 2]) as f32 * 0.5;
        for mut col in columns(lines, order, vertical, typical) {
            col.sort_by_key(|&i| (lines[i].area.y, lines[i].area.x));
            let mut previous = None::<Area>;
            let mut kind = Kind::Body;
            let mut first = false;
            for i in col {
                let next = &lines[i];
                let r = next.area;
                let next_kind = next.kind(typical);
                let continuation = previous.is_some_and(|p| {
                    let gap = (r.y - p.y - p.h) as f32;
                    let indent = (p.x - r.x) as f32;
                    next_kind == Kind::Body
                        && matches!(kind, Kind::Body | Kind::List)
                        && gap >= -typical * 0.18
                        && gap <= typical * 0.8
                        && (indent.abs() <= typical * 0.5
                            || (!vertical
                                && first
                                && if kind == Kind::List {
                                    indent < 0. && -indent <= typical * 1.25
                                } else {
                                    indent > 0. && indent <= typical * 1.5
                                }))
                });
                if continuation && let Some(group) = groups.last_mut() {
                    group.lines.push(i);
                    group.bounds = union(group.bounds, r);
                    first = false;
                } else {
                    groups.push(make(i));
                    kind = next_kind;
                    first = true;
                }
                previous = Some(r);
            }
        }
    }
    // Unpositioned lines remain available to plain text. Over-budget lines
    // are never dropped or allowed to change the index of a later line.
    for (i, line) in lines.iter().enumerate() {
        if i >= MAX_BLOCKS || line.side() <= 0 {
            groups.push(make(i));
        }
    }
    groups
}

fn cjk(c: char) -> bool {
    matches!(c,'\u{3040}'..='\u{30ff}'|'\u{3400}'..='\u{9fff}'|'\u{ac00}'..='\u{d7af}'
        |'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}
fn combine(group: &Paragraph, lines: &[Line]) -> String {
    let mut text = String::new();
    for &i in &group.lines {
        let line = lines[i].text.trim();
        if let (Some(last), Some(first)) = (text.chars().next_back(), line.chars().next())
            && !matches!(last, '-' | '‐' | '‑')
            && !(cjk(last) && cjk(first))
        {
            text.push(' ');
        }
        text.push_str(line);
    }
    text
}

fn segment(text: &str, out: &mut Vec<String>) -> Range<usize> {
    let start = out.len();
    let mut pending = String::new();
    let mut units = 0;
    for sentence in text.split_sentence_bounds() {
        let size = sentence.encode_utf16().count();
        if units + size > MAX_SEGMENT && !pending.trim().is_empty() {
            out.push(pending.trim().to_owned());
            pending.clear();
            units = 0;
        }
        if size > MAX_SEGMENT && sentence.trim().encode_utf16().count() > MAX_SEGMENT {
            // Partial sentences cannot produce a reliable paragraph. Avoid
            // paying to translate its other segments only to discard them.
            out.truncate(start);
            return start..start;
        }
        pending.push_str(sentence);
        units += size;
    }
    if !pending.trim().is_empty() {
        out.push(pending.trim().to_owned());
    }
    start..out.len()
}

pub(super) struct Plan {
    groups: Vec<Paragraph>,
    lines: Vec<Line>,
    ranges: Vec<Range<usize>>,
    pub segments: Vec<String>,
}

impl Plan {
    pub fn new(source: Vec<(Area, Vec<u16>)>) -> Self {
        let lines = source
            .into_iter()
            .map(|(area, text)| Line {
                area,
                text: String::from_utf16_lossy(&text),
            })
            .collect::<Vec<_>>();
        let groups = groups(&lines);
        let mut segments = Vec::new();
        let ranges = groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                if i >= MAX_PARAGRAPHS || g.lines[0] >= MAX_BLOCKS {
                    0..0
                } else {
                    segment(&combine(g, &lines), &mut segments)
                }
            })
            .collect();
        Self {
            lines,
            groups,
            ranges,
            segments,
        }
    }

    pub fn finish(mut self, values: &[String]) -> Option<Translation> {
        let mut text = String::new();
        let mut original = String::new();
        let mut failed = 0;
        // Reserve the source and paragraph separators up front, so a long
        // translation cannot crowd out the original of a later failed block.
        let reserve = self
            .lines
            .iter()
            .map(|line| line.text.encode_utf16().count() + 4)
            .sum::<usize>();
        let mut extra = (96 * 1024usize).saturating_sub(reserve);
        for (i, (group, range)) in self.groups.iter_mut().zip(self.ranges).enumerate() {
            if i > 0 {
                text.push_str("\r\n\r\n");
                original.push_str("\r\n\r\n");
            }
            for (index, &line) in group.lines.iter().enumerate() {
                if index > 0 {
                    original.push_str("\r\n");
                }
                original.push_str(&self.lines[line].text);
            }
            let fallback = combine(group, &self.lines);
            let pieces = values.get(range).filter(|parts| {
                !parts.is_empty()
                    && parts
                        .iter()
                        .all(|p| !p.trim().is_empty() && !p.contains('\0'))
            });
            if let Some(pieces) = pieces {
                let rendered = pieces
                    .join(" ")
                    .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
                let units = rendered
                    .encode_utf16()
                    .count()
                    .saturating_sub(fallback.encode_utf16().count());
                if units <= extra {
                    extra -= units;
                    group.translated = rendered.encode_utf16().collect();
                    text.push_str(&rendered);
                    continue;
                }
            }
            failed += 1;
            text.push_str(&fallback);
        }
        (failed < self.groups.len()).then_some(Translation {
            paragraphs: self.groups,
            original,
            text,
            failed,
        })
    }
}
