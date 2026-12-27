//! Paragraphs refer back to the immutable OCR lines by index. No remote
//! response can create a rectangle or change a line's position.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MAX_BLOCKS: usize = 2000;
pub(super) const MAX_PARAGRAPHS: usize = crate::comparison::proofread::MAX_ITEMS;
const MAX_SEGMENT: usize = crate::ai::OCR_BATCH_UNITS;
const PENDING_UNITS: usize = "[Pending translation]".len();

#[derive(Clone)]
pub(super) struct Paragraph {
    pub lines: Vec<usize>,
    pub bounds: Area,
    pub vertical: bool,
    pub source: String,
    pub translated: Vec<u16>,
    pub manual: Option<String>,
    pending_audit: Option<crate::comparison::audit::Input>,
    pub audit: Option<crate::comparison::audit::Audit>,
    // An oversized answer can be uncheckable while its sent input is still
    // known. Rebuild counts on edit from the unchanged, permitted passage.
    audit_bound: bool,
    manual_bound: bool,
    pub edited: bool,
    pub busy: bool,
    pub skipped: bool,
    kind: Kind,
}
impl Paragraph {
    fn bind_audit(&mut self, input: Option<crate::comparison::audit::Input>, value: &str) {
        self.audit_bound = input.is_some();
        self.audit = input.and_then(|input| input.check(value));
    }

    pub fn missing(&self) -> bool {
        !self.skipped && self.translated.is_empty()
    }

    pub fn role(&self) -> &'static str {
        match self.kind {
            Kind::Heading => "heading",
            Kind::Body => "body",
            Kind::List => "list",
            Kind::Caption => "caption",
        }
    }
    fn reserve(&self) -> usize {
        // Reserve enough for any localized placeholder and for restoring an edit.
        self.source
            .encode_utf16()
            .count()
            .max(PENDING_UNITS)
            .max(self.manual.as_ref().map_or(0, |s| s.encode_utf16().count()))
            .max(self.translated.len())
    }
}
#[derive(Clone)]
pub(super) struct Translation {
    pub paragraphs: Vec<Paragraph>,
    pub revision: u64,
    pub original: String,
    pub text: String,
    pub failed: usize,
    pub active: Option<usize>,
    // Keep corrections separate from OCR, geometry, plain text and indexes.
    // Stable first-line ids survive a supplementary scan and reordering.
    scope: Option<Scope>,
}

#[derive(Clone)]
struct Scope {
    destination: crate::ai::vision::Destination,
    approved: std::collections::BTreeSet<usize>,
    corrections: std::collections::BTreeMap<usize, String>,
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
        if "•●▪◦".contains(first)
            || ("*–—-".contains(first) && tail.starts_with(char::is_whitespace))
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

// local_ocr::order has already resolved spanning rows, columns and vertical
// layout. Group only consecutive lines. Re-clustering by x here would turn a
// small indent or two touching line boxes into another column.
fn groups(lines: &[Line], order: &[usize]) -> Vec<Paragraph> {
    let mut sides: Vec<_> = lines.iter().map(Line::side).filter(|&s| s > 0).collect();
    sides.sort_unstable();
    let typical = sides.get(sides.len() / 2).copied().unwrap_or(1) as f32;
    let mut groups: Vec<Paragraph> = Vec::new();
    let mut row = Area::default();
    let mut first = true;
    for &i in order {
        let next = &lines[i];
        let r = next.area;
        let kind = next.kind(typical);
        if let Some(group) = groups.last_mut()
            && let Some(&prev) = group.lines.last()
            && i < MAX_BLOCKS
            && prev < MAX_BLOCKS
            && next.side() > 0
            && lines[prev].side() > 0
            && group.vertical == next.vertical()
        {
            let baseline = if group.vertical {
                typical
            } else {
                ((r.h + row.h) as f32 * 0.5).clamp(typical * 0.7, typical * 1.3)
            };
            let gap = (r.y - row.y - row.h) as f32;
            let indent = (row.x - r.x) as f32;
            let tail = lines[prev].text.trim_end();
            let punctuation =
                tail.ends_with(['。', '！', '？', '!', '?', '.', ':', '：', ';', '；']);
            let short = row.w * 5 < r.w * 3 || (row.w as f32) < baseline * 4.;
            let continues = !group.vertical
                && !punctuation
                && (tail.ends_with(['-', '‐', '\u{ad}', ',', '，', '、', '('])
                    || (!short && next.text.trim_start().starts_with(char::is_lowercase))
                    || (!short && tail.chars().next_back().is_some_and(cjk)));
            // OCR can split a link or a bullet from its text on one baseline.
            let distance = (r.x - row.x - row.w) as f32;
            let inline = !group.vertical
                && ((r.y * 2 + r.h) - (row.y * 2 + row.h)).abs() as f32 <= baseline * 0.55
                && distance >= -baseline * 0.15
                && distance <= baseline * if group.kind == Kind::List { 1.1 } else { 0.6 };
            let wrapped = matches!(group.kind, Kind::Body | Kind::List)
                && (group.vertical
                    || !short
                    || (!punctuation && (gap <= baseline * 0.5 || continues)))
                && gap >= -baseline * 0.4
                && gap <= baseline * if continues { 1.18 } else { 0.8 }
                && (indent.abs() <= baseline * if continues { 0.85 } else { 0.5 }
                    || (!group.vertical
                        && first
                        && if group.kind == Kind::List {
                            indent < 0. && -indent <= baseline * 2.25
                        } else {
                            indent > 0. && indent <= baseline * 2.25
                        }));
            if kind == Kind::Body && (inline || wrapped) {
                group.lines.push(i);
                group.bounds = union(group.bounds, r);
                row = if inline { union(row, r) } else { r };
                first &= inline;
                continue;
            }
        }
        row = r;
        first = true;
        groups.push(Paragraph {
            lines: vec![i],
            bounds: r,
            vertical: next.vertical(),
            source: String::new(),
            translated: Vec::new(),
            manual: None,
            pending_audit: None,
            audit: None,
            audit_bound: false,
            manual_bound: false,
            edited: false,
            busy: false,
            skipped: false,
            kind,
        });
    }
    for group in &mut groups {
        group.source = combine(group, lines);
    }
    groups
}

// A local crop has its own reading order. Insert only those additional IDs
// next to the closest line of the same column. Keep the old sequence intact,
// including the line indices used by selection, annotations and undo.
fn reading_order(lines: &[Line], supplements: usize) -> Vec<usize> {
    let base = lines.len().saturating_sub(supplements);
    let mut order: Vec<_> = (0..base).collect();
    for i in base..lines.len() {
        let a = lines[i].area;
        let center = a.y * 2 + a.h;
        let nearest = order
            .iter()
            .enumerate()
            .filter(|&(_, &j)| lines[j].area.w > 0 && lines[j].area.h > 0)
            .min_by_key(|&(_, &j)| {
                let b = lines[j].area;
                let shared = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                (
                    shared * 3 < a.w.min(b.w),
                    (center - (b.y * 2 + b.h)).abs(),
                    (a.x - b.x).abs(),
                )
            });
        let index = nearest.map_or(order.len(), |(slot, &j)| {
            let b = lines[j].area;
            slot + usize::from((center, a.x) >= (b.y * 2 + b.h, b.x))
        });
        order.insert(index, i);
    }
    order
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
        if units + size > MAX_SEGMENT {
            if !pending.trim().is_empty() {
                out.push(pending.trim().to_owned());
            }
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

fn decoded(source: &[(Area, Vec<u16>)]) -> Vec<Line> {
    source
        .iter()
        .map(|(area, text)| Line {
            area: *area,
            text: String::from_utf16_lossy(text),
        })
        .collect()
}

fn original_text(paragraphs: &[Paragraph], lines: &[Line]) -> String {
    let mut raw = String::new();
    for (i, p) in paragraphs.iter().enumerate() {
        if i != 0 {
            raw.push_str("\r\n\r\n");
        }
        for (j, &line) in p.lines.iter().enumerate() {
            if j != 0 {
                raw.push_str("\r\n");
            }
            raw.push_str(&lines[line].text);
        }
    }
    raw
}

// A rescan is local. Only new rows enter the pending queue; old paragraphs,
// including hand edits, skip flags and stable first-line IDs, move as a unit.
pub(super) fn supplement(
    source: &[(Area, Vec<u16>)],
    count: usize,
    first_new: usize,
    translated: Option<&mut Translation>,
) -> Result<String, &'static str> {
    let lines = decoded(source);
    let order = reading_order(&lines, count);
    if let Some(t) = translated {
        let new_ids: Vec<_> = order.iter().copied().filter(|&i| i >= first_new).collect();
        let mut new = groups(&lines, &new_ids);
        if t.scope.is_some() {
            for p in &mut new {
                p.skipped = true;
            }
        }
        let size: usize = t
            .paragraphs
            .iter()
            .chain(&new)
            .map(|p| p.reserve() + 4)
            .sum();
        if size.saturating_sub(4) > Translation::MAX {
            return Err("补识别后文字过长，已保留原内容");
        }
        let active = t
            .active
            .and_then(|i| t.paragraphs.get(i))
            .map(|p| p.lines[0]);
        let mut rank = vec![0; lines.len()];
        for (pos, &i) in order.iter().enumerate() {
            rank[i] = pos;
        }
        t.paragraphs.extend(new);
        t.paragraphs.sort_by_key(|p| rank[p.lines[0]]);
        t.active = active.and_then(|id| t.paragraphs.iter().position(|p| p.lines[0] == id));
        t.original = original_text(&t.paragraphs, &lines);
        t.rebuild();
    }
    Ok(order
        .iter()
        .map(|&i| lines[i].text.as_str())
        .collect::<Vec<_>>()
        .join("\r\n"))
}

impl Plan {
    pub fn new(source: Vec<(Area, Vec<u16>)>, supplements: usize) -> (Self, Translation) {
        let result = Translation::grouped(&source, supplements);
        let mut segments = Vec::new();
        let mut ranges = Vec::with_capacity(result.paragraphs.len());
        for (i, group) in result.paragraphs.iter().enumerate() {
            ranges.push(if i < MAX_PARAGRAPHS && group.lines[0] < MAX_BLOCKS {
                segment(&group.source, &mut segments)
            } else {
                segments.len()..segments.len()
            });
        }
        (Self { ranges, segments }, result)
    }
}

impl Translation {
    pub fn grouped(source: &[(Area, Vec<u16>)], supplements: usize) -> Self {
        let lines = decoded(source);
        let paragraphs = groups(&lines, &reading_order(&lines, supplements));
        let original = original_text(&paragraphs, &lines);
        let mut result = Translation {
            paragraphs,
            revision: 0,
            original,
            text: String::new(),
            failed: 0,
            active: None,
            scope: None,
        };
        result.rebuild();
        result
    }

    pub fn reviewable(&self) -> impl Iterator<Item = &Paragraph> {
        self.paragraphs
            .iter()
            .take(MAX_PARAGRAPHS)
            .filter(|p| p.lines[0] < MAX_BLOCKS)
    }

    pub fn limit_to(
        &mut self,
        selected: crate::comparison::proofread::Selection,
        destination: crate::ai::vision::Destination,
    ) -> bool {
        if !selected.valid() || self.paragraphs.iter().any(|p| p.busy) {
            return false;
        }
        let mut passages: std::collections::BTreeMap<_, _> = selected
            .items
            .into_iter()
            .map(|row| (row.id, row.text))
            .collect();
        if self
            .reviewable()
            .filter(|p| passages.contains_key(&p.lines[0]))
            .count()
            != passages.len()
        {
            return false;
        }
        let approved: std::collections::BTreeSet<_> = passages.keys().copied().collect();
        let mut corrections = self
            .scope
            .as_ref()
            .map(|s| s.corrections.clone())
            .unwrap_or_default();
        for p in self.reviewable() {
            let id = p.lines[0];
            if let Some(text) = passages.remove(&id) {
                if text == p.source {
                    corrections.remove(&id);
                } else {
                    corrections.insert(id, text);
                }
            }
        }
        if corrections
            .values()
            .map(|s| s.encode_utf16().count())
            .sum::<usize>()
            > crate::comparison::proofread::MAX_CORRECTIONS
        {
            return false;
        }
        let reselecting = self.scope.is_some();
        for p in &mut self.paragraphs {
            // A retained translation or manual edit may belong to a different
            // approved passage, even when its OCR id never changed.
            let id = p.lines[0];
            if !approved.contains(&id)
                || self
                    .scope
                    .as_ref()
                    .is_some_and(|s| !s.approved.contains(&id))
                || self.scope.as_ref().and_then(|s| s.corrections.get(&id)) != corrections.get(&id)
            {
                p.audit = None;
                p.audit_bound = false;
                p.manual_bound = false;
            }
            p.pending_audit = None;
            // Unchecked translations may stay on the screen, but they are
            // excluded from every request, context window and automatic retry.
            p.skipped = !approved.contains(&p.lines[0])
                && (!reselecting || p.skipped || p.translated.is_empty());
        }
        self.active = self
            .paragraphs
            .iter()
            .position(|p| approved.contains(&p.lines[0]));
        self.scope = Some(Scope {
            destination,
            approved,
            corrections,
        });
        self.rebuild();
        true
    }

    pub fn destination(&self) -> Option<&crate::ai::vision::Destination> {
        self.scope.as_ref().map(|s| &s.destination)
    }

    pub fn correction(&self, id: usize) -> Option<&str> {
        self.scope
            .as_ref()?
            .corrections
            .get(&id)
            .map(String::as_str)
    }

    pub fn permitted_text(&self, index: usize) -> Option<&str> {
        let p = self.paragraphs.get(index)?;
        if self
            .scope
            .as_ref()
            .is_some_and(|s| !s.approved.contains(&p.lines[0]))
        {
            return None;
        }
        Some(self.correction(p.lines[0]).unwrap_or(&p.source))
    }

    pub fn can_display(&self, index: usize) -> bool {
        self.permitted_text(index).is_some()
            || self
                .paragraphs
                .get(index)
                .is_some_and(|p| !p.translated.is_empty())
    }

    fn audit_input(&self, index: usize) -> Option<crate::comparison::audit::Input> {
        let input = self.permitted_text(index)?;
        crate::comparison::audit::Input::new(
            input,
            self.correction(self.paragraphs[index].lines[0]).is_some(),
        )
    }

    // Called for non-empty outgoing spans only, alongside the request. An
    // unsuccessful request never binds this input to an older translation.
    pub fn audit_sent(&mut self, index: usize) {
        let pending = self.audit_input(index);
        if let Some(p) = self.paragraphs.get_mut(index) {
            p.pending_audit = pending;
        }
    }

    pub fn discard_pending_audits(&mut self) {
        for p in &mut self.paragraphs {
            p.pending_audit = None;
        }
    }

    pub fn eligible(&self) -> usize {
        self.paragraphs
            .iter()
            .enumerate()
            .filter(|(i, p)| !p.skipped && self.permitted_text(*i).is_some())
            .count()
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

enum Revision {
    Reply,
    Manual,
    Restore,
}

impl Translation {
    const MAX: usize = 96 * 1024;

    // Preserve both the last translation and the restorable manual edit.
    // Their space stays reserved while the original text is displayed.
    pub fn set_skipped(&mut self, indices: &[usize], skipped: bool) {
        let mut changed = false;
        for &index in indices {
            if !skipped && !self.can_display(index) {
                continue;
            }
            if let Some(p) = self.paragraphs.get_mut(index)
                && p.skipped != skipped
            {
                p.skipped = skipped;
                p.pending_audit = None;
                changed = true;
            }
        }
        if changed {
            self.rebuild();
        }
    }

    // Each failed block keeps its space. Edits cannot crowd another
    // paragraph or the copyable text of a later untranslated block out.
    pub fn revise(&mut self, index: usize, value: &str, manual: bool) -> bool {
        self.revise_with(
            index,
            value,
            if manual {
                Revision::Manual
            } else {
                Revision::Reply
            },
        )
    }

    fn revise_with(&mut self, index: usize, value: &str, revision: Revision) -> bool {
        let manual = !matches!(revision, Revision::Reply);
        if value.trim().is_empty()
            || value.contains('\0')
            || self.paragraphs.get(index).is_none_or(|p| p.skipped)
        {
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
            total += size
                .max(p.source.encode_utf16().count())
                .max(reserved)
                .max(PENDING_UNITS);
        }
        if total > Self::MAX {
            return false;
        }
        let input = match revision {
            Revision::Reply => self.paragraphs[index].pending_audit.take(),
            Revision::Manual if self.paragraphs[index].audit_bound => self.audit_input(index),
            Revision::Restore if self.paragraphs[index].manual_bound => self.audit_input(index),
            _ => None,
        };
        let p = &mut self.paragraphs[index];
        p.bind_audit(input, value);
        if manual {
            p.manual = Some(value.to_owned());
            p.manual_bound = p.audit_bound;
        }
        p.edited = manual;
        p.translated = value.encode_utf16().collect();
        self.rebuild();
        true
    }

    pub fn restore_edit(&mut self, index: usize) -> bool {
        let Some(p) = self.paragraphs.get(index).filter(|p| !p.busy && !p.skipped) else {
            return false;
        };
        let Some(value) = p.manual.clone() else {
            return false;
        };
        self.revise_with(index, &value, Revision::Restore)
    }

    pub fn apply(&mut self, changes: Vec<(usize, String)>) {
        self.apply_changes(changes, false);
    }

    pub fn apply_confirmed(&mut self, changes: Vec<(usize, String)>) {
        self.apply_changes(changes, self.scope.is_some());
    }

    fn apply_changes(&mut self, changes: Vec<(usize, String)>, replace: bool) {
        // Reserve the placeholder and any earlier manual edits on bulk retry.
        let used = self
            .paragraphs
            .iter()
            .map(|p| p.reserve() + 4)
            .sum::<usize>()
            .saturating_sub(4);
        let mut free = Self::MAX.saturating_sub(used);
        for (i, text) in changes {
            if self.permitted_text(i).is_none() || text.trim().is_empty() || text.contains('\0') {
                continue;
            }
            let Some(p) = self
                .paragraphs
                .get_mut(i)
                .filter(|p| !p.skipped && (replace || p.missing()))
            else {
                continue;
            };
            let extra = text.encode_utf16().count().saturating_sub(p.reserve());
            if extra <= free {
                free -= extra;
                let input = p.pending_audit.take();
                p.bind_audit(input, &text);
                p.translated = text.encode_utf16().collect();
                p.edited = false;
            }
        }
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.text.clear();
        self.failed = 0;
        let pending = format!("[{}]", tr("待翻译"));
        for (i, p) in self.paragraphs.iter().enumerate() {
            if i != 0 {
                self.text.push_str("\r\n\r\n");
            }
            if p.skipped {
                self.text.push_str(&p.source);
            } else if p.missing() {
                self.text.push_str(&pending);
                self.failed += 1;
            } else {
                self.text.push_str(&String::from_utf16_lossy(&p.translated));
            }
        }
    }
}

#[cfg(test)]
mod tests;
