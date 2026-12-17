//! Block boundaries index the same display string used by selection and
//! quoting. The provider's Markdown is never rewritten in the conversation.
use super::*;

// Bound the number of GPUI elements even for an unusually dense model reply.
// Any overflow remains selectable and readable as text.
const MAX_BLOCKS: usize = 384;
const MAX_CELLS: usize = 768;
const MAX_COLUMNS: usize = 32;

pub(super) enum Block {
    Line(Kind, Range<usize>),
    Code(Range<usize>),
    Rule,
    Table {
        widths: Vec<usize>,
        rows: Vec<Vec<Range<usize>>>,
    },
}

pub(super) enum Kind {
    Paragraph,
    Heading(usize),
    Quote,
    Item,
}

fn cells(line: &str) -> impl Iterator<Item = &str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    line.strip_suffix('|')
        .unwrap_or(line)
        .split('|')
        .map(str::trim)
}

fn delimiter(line: &str) -> bool {
    line.contains('|')
        && cells(line).all(|cell| {
            let cell = cell.strip_prefix(':').unwrap_or(cell);
            let cell = cell.strip_suffix(':').unwrap_or(cell);
            cell.len() >= 3 && cell.bytes().all(|c| c == b'-')
        })
}

// Like split('\n') after CRLF/CR normalization, but keep byte positions
// relative to the original reply. An unterminated line can still change.
fn lines_from(raw: &str, mut offset: usize) -> impl Iterator<Item = (&str, Option<usize>)> {
    std::iter::from_fn(move || {
        let rest = raw.get(offset..)?;
        if let Some(i) = rest.find(['\r', '\n']) {
            let (line, tail) = rest.split_at(i);
            offset += i + if tail.starts_with("\r\n") { 2 } else { 1 };
            Some((line, Some(offset)))
        } else {
            offset = raw.len() + 1;
            Some((rest, None))
        }
    })
}

impl Markdown {
    // A blank line outside a fence or a completed closing fence resets
    // lists, tables and code. Only those boundaries are safe to resume at.
    fn checkpoint(&mut self, next: Option<usize>, budget: usize) {
        if let Some(source) = next {
            self.stable = Boundary {
                source,
                text: self.text.len(),
                spans: self.spans.len(),
                links: self.links.len(),
                blocks: self.blocks.len(),
                cells: MAX_CELLS - budget,
            };
        }
    }

    fn separate(&mut self) -> usize {
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.len()
    }

    fn table_row(&mut self, line: &str, widths: &mut Vec<usize>) -> Vec<Range<usize>> {
        self.separate();
        let mut row = Vec::new();
        for (i, cell) in cells(line).enumerate() {
            if i != 0 {
                self.text.push('\t');
            }
            let start = self.text.len();
            self.inline(cell);
            row.push(start..self.text.len());
            // Keep short columns compact without allowing one long value to
            // consume the width of the entire result window.
            let units = self.text[start..]
                .chars()
                .take(28)
                .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                .sum::<usize>();
            if widths.len() == i {
                widths.push(8);
            }
            widths[i] = widths[i].max(units.min(28));
        }
        row
    }

    pub(super) fn parse(mut md: Self, raw: &str) -> Self {
        let mut lines = lines_from(raw, md.stable.source).peekable();
        let mut ordered = 0;
        let mut budget = MAX_CELLS - md.stable.cells;
        while let Some((line, next)) = lines.next() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                ordered = 0;
                md.checkpoint(next, budget);
                continue;
            }
            if md.blocks.len() >= MAX_BLOCKS {
                let start = md.separate();
                md.text.push_str(line);
                for (tail, _) in lines {
                    md.text.push('\n');
                    md.text.push_str(tail);
                }
                md.blocks
                    .push(Block::Line(Kind::Paragraph, start..md.text.len()));
                break;
            }
            if trimmed.starts_with("```") {
                ordered = 0;
                let start = md.separate();
                let mut closed = None;
                for (i, (body, after)) in lines.by_ref().enumerate() {
                    let end = body.trim();
                    if end.len() >= 3 && end.bytes().all(|b| b == b'`') {
                        closed = after;
                        break;
                    }
                    if i > 0 {
                        md.text.push('\n');
                    }
                    md.text.push_str(body);
                }
                md.blocks.push(Block::Code(start..md.text.len()));
                md.checkpoint(closed, budget);
                continue;
            }
            if trimmed.contains('|')
                && lines.peek().is_some_and(|(next, _)| delimiter(next))
                && cells(trimmed).count() <= MAX_COLUMNS.min(budget)
            {
                ordered = 0;
                lines.next();
                let mut widths = Vec::new();
                let mut rows = vec![md.table_row(trimmed, &mut widths)];
                let mut reserved = widths.len();
                budget -= reserved;
                while let Some(&(next, _)) = lines.peek() {
                    if !next.contains('|') || next.trim_start().starts_with("```") {
                        break;
                    }
                    let cols = widths.len().max(cells(next).count());
                    let cost = (rows.len() + 1) * cols;
                    if cols > MAX_COLUMNS || cost - reserved > budget {
                        break;
                    }
                    budget -= cost - reserved;
                    reserved = cost;
                    lines.next();
                    rows.push(md.table_row(next, &mut widths));
                }
                md.blocks.push(Block::Table { widths, rows });
                continue;
            }
            if trimmed.len() >= 3 && trimmed.bytes().all(|c| c == b'-') {
                ordered = 0;
                md.blocks.push(Block::Rule);
                continue;
            }
            let start = md.separate();
            let heading = trimmed.trim_start_matches('#');
            let level = trimmed.len() - heading.len();
            let digits = trimmed.trim_start_matches(|c: char| c.is_ascii_digit());
            let number = digits
                .strip_prefix(". ")
                .filter(|_| digits.len() < trimmed.len());
            if number.is_none() {
                ordered = 0;
            }
            let (kind, body) =
                if (1..=6).contains(&level) && heading.starts_with(char::is_whitespace) {
                    (Kind::Heading(level), heading.trim_start())
                } else if let Some(body) = trimmed.strip_prefix("> ") {
                    (Kind::Quote, body)
                } else if let Some(body) = trimmed
                    .strip_prefix("- ")
                    .or_else(|| trimmed.strip_prefix("* "))
                {
                    md.text.push_str("•  ");
                    (Kind::Item, body.trim_start())
                } else if let Some(body) = number {
                    ordered += 1;
                    md.text.push_str(&format!("{ordered}.  "));
                    (Kind::Item, body.trim_start())
                } else {
                    (Kind::Paragraph, line)
                };
            md.inline(body);
            md.blocks.push(Block::Line(kind, start..md.text.len()));
        }
        md
    }
}
