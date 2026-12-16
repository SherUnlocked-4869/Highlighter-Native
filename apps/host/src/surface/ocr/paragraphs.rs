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
    pub source: String,
    pub translated: Vec<u16>,
    pub manual: Option<String>,
    pub edited: bool,
    pub busy: bool,
}
pub(super) struct Translation {
    pub paragraphs: Vec<Paragraph>,
    pub revision: u64,
    pub original: String,
    pub text: String,
    pub failed: usize,
    pub target: String,
    pub active: Option<usize>,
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
            && self
                .text
                .chars()
                .filter(|c| !c.is_whitespace())
                .nth(1)
                .is_some()
    }
    fn side(&self) -> i32 {
        if self.area.w <= 0 || self.area.h <= 0 {
            0
        } else if self.vertical() {
            self.area.w
        } else {
            self.area.h
        }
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
                && (r.x - start.x) as f32 <= typical * 2.25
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
        source: String::new(),
        translated: Vec::new(),
        manual: None,
        edited: false,
        busy: false,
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
            let mut previous = None::<usize>;
            let mut kind = Kind::Body;
            let mut first = false;
            for i in col {
                let next = &lines[i];
                let r = next.area;
                let next_kind = next.kind(typical);
                let continuation = previous.is_some_and(|prev| {
                    let p = lines[prev].area;
                    let tail = lines[prev].text.trim_end();
                    let gap = (r.y - p.y - p.h) as f32;
                    let indent = (p.x - r.x) as f32;
                    let baseline = if vertical {
                        typical
                    } else {
                        ((r.h + p.h) as f32 * 0.5).clamp(typical * 0.7, typical * 1.3)
                    };
                    let punctuation =
                        tail.ends_with(['。', '！', '？', '!', '?', '.', ':', '：', ';', '；']);
                    let short = p.w * 5 < r.w * 3 || (p.w as f32) < baseline * 4.;
                    let sentence_continues = !vertical
                        && !punctuation
                        && (tail.ends_with(['-', '‐', '\u{ad}', ',', '，', '、', '('])
                            || (!short && next.text.trim_start().starts_with(char::is_lowercase))
                            || (!short && tail.chars().next_back().is_some_and(cjk)));
                    if !vertical
                        && ((short && punctuation)
                            || (short && gap > baseline * 0.5 && !sentence_continues))
                    {
                        return false;
                    }
                    next_kind == Kind::Body
                        && matches!(kind, Kind::Body | Kind::List)
                        && gap >= -baseline * 0.25
                        && gap <= baseline * if sentence_continues { 1.18 } else { 0.8 }
                        && (indent.abs() <= baseline * if sentence_continues { 0.85 } else { 0.5 }
                            || (!vertical
                                && first
                                && if kind == Kind::List {
                                    indent < 0. && -indent <= baseline * 2.25
                                } else {
                                    indent > 0. && indent <= baseline * 2.25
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
                previous = Some(i);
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
fn append(text: &mut String, part: &str) {
    let line = part.trim();
    if line.is_empty() {
        return;
    }
    if text.ends_with('\u{ad}') {
        text.pop();
    } else if let (Some(last), Some(first)) = (text.chars().next_back(), line.chars().next())
        && !matches!(last, '-' | '‐' | '‑' | '(' | '[' | '“' | '（')
        && !"，。；：！？、）》】,.;:!?)]".contains(first)
        && !((cjk(last) || "，。！？；：、）》】".contains(last)) && cjk(first))
    {
        text.push(' ');
    }
    text.push_str(line);
}
fn combine(group: &Paragraph, lines: &[Line]) -> String {
    let mut text = String::new();
    for &i in &group.lines {
        append(&mut text, &lines[i].text);
    }
    text
}

pub(super) fn segment(text: &str, out: &mut Vec<String>) -> Range<usize> {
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
        if size > MAX_SEGMENT {
            // OCR sometimes drops all sentence punctuation. Prefer word
            // boundaries, then graphemes for an unbroken token. A paragraph
            // is still published only when all its pieces are present.
            for word in sentence.split_word_bounds() {
                let n = word.encode_utf16().count();
                if units + n > MAX_SEGMENT {
                    if !pending.trim().is_empty() {
                        out.push(pending.trim().to_owned());
                    }
                    pending.clear();
                    units = 0;
                }
                if n <= MAX_SEGMENT {
                    pending.push_str(word);
                    units += n;
                    continue;
                }
                for grapheme in word.graphemes(true) {
                    let n = grapheme.encode_utf16().count();
                    if n > MAX_SEGMENT {
                        out.truncate(start);
                        return start..start;
                    }
                    if units + n > MAX_SEGMENT {
                        if !pending.trim().is_empty() {
                            out.push(pending.trim().to_owned());
                        }
                        pending.clear();
                        units = 0;
                    }
                    pending.push_str(grapheme);
                    units += n;
                }
            }
            continue;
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
    pub ranges: Vec<Range<usize>>,
    pub segments: Vec<String>,
}

impl Plan {
    pub fn new(source: Vec<(Area, Vec<u16>)>, target: String) -> (Self, Translation) {
        let lines = source
            .into_iter()
            .map(|(area, text)| Line {
                area,
                text: String::from_utf16_lossy(&text),
            })
            .collect::<Vec<_>>();
        let mut paragraphs = groups(&lines);
        let mut original = String::new();
        let mut segments = Vec::new();
        let mut ranges = Vec::with_capacity(paragraphs.len());
        for (i, group) in paragraphs.iter_mut().enumerate() {
            if i != 0 {
                original.push_str("\r\n\r\n");
            }
            for (j, &line) in group.lines.iter().enumerate() {
                if j != 0 {
                    original.push_str("\r\n");
                }
                original.push_str(&lines[line].text);
            }
            group.source = combine(group, &lines);
            ranges.push(if i < MAX_PARAGRAPHS && group.lines[0] < MAX_BLOCKS {
                segment(&group.source, &mut segments)
            } else {
                segments.len()..segments.len()
            });
        }
        let mut result = Translation {
            paragraphs,
            revision: 0,
            original,
            text: String::new(),
            failed: 0,
            target,
            active: None,
        };
        result.rebuild();
        (Self { ranges, segments }, result)
    }
}

pub(super) fn joined(pieces: &[String]) -> Option<String> {
    if pieces.is_empty()
        || pieces
            .iter()
            .any(|v| v.trim().is_empty() || v.contains('\0'))
    {
        return None;
    }
    let mut text = String::new();
    for piece in pieces {
        for line in piece.split(['\r', '\n', '\u{2028}', '\u{2029}']) {
            append(&mut text, line);
        }
    }
    (!text.is_empty()).then_some(text)
}

impl Translation {
    const MAX: usize = 96 * 1024;

    // Each failed block keeps its space. Edits cannot crowd another
    // paragraph or the copyable text of a later untranslated block out.
    pub fn revise(&mut self, index: usize, value: &str, manual: bool) -> bool {
        if value.trim().is_empty() || value.contains('\0') || index >= self.paragraphs.len() {
            return false;
        }
        let units = value.encode_utf16().count();
        if manual && units > 24_000 {
            return false;
        }
        let mut total = self.paragraphs.len().saturating_sub(1) * 4;
        for (i, p) in self.paragraphs.iter().enumerate() {
            let size = if i == index {
                units
            } else {
                p.translated.len()
            };
            // Re-translating an edit must always leave enough space to
            // restore it, even if another card is edited in the meantime.
            let reserved = if manual && i == index {
                units
            } else {
                p.manual.as_ref().map_or(0, |s| s.encode_utf16().count())
            };
            total += size.max(p.source.encode_utf16().count()).max(reserved);
        }
        if total > Self::MAX {
            return false;
        }
        let p = &mut self.paragraphs[index];
        if manual {
            p.manual = Some(value.to_owned());
        }
        p.edited = manual;
        p.translated = value.encode_utf16().collect();
        self.rebuild();
        true
    }

    pub fn apply(&mut self, changes: Vec<(usize, String)>) {
        // Batch output is ordered. Reserve the source fallback for every
        // remaining paragraph even if a provider returns a very long answer.
        let used = self
            .paragraphs
            .iter()
            .map(|p| p.source.encode_utf16().count().max(p.translated.len()) + 4)
            .sum::<usize>();
        let mut free = Self::MAX.saturating_sub(used);
        for (i, text) in changes {
            let Some(p) = self.paragraphs.get_mut(i) else {
                continue;
            };
            let extra = text
                .encode_utf16()
                .count()
                .saturating_sub(p.source.encode_utf16().count());
            if extra <= free && p.translated.is_empty() {
                free -= extra;
                p.translated = text.encode_utf16().collect();
            }
        }
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.text.clear();
        self.failed = 0;
        for (i, p) in self.paragraphs.iter().enumerate() {
            if i != 0 {
                self.text.push_str("\r\n\r\n");
            }
            if p.translated.is_empty() {
                self.text.push_str(&p.source);
                self.failed += 1;
            } else {
                self.text.push_str(&String::from_utf16_lossy(&p.translated));
            }
        }
    }
}
