//! Markdown fallback for provider replies. Treat code as literal text and
//! keep figures unframed. Neither links nor commands are evaluated.
use super::{Block, Kind, TOO_MANY, append};

#[derive(Clone, Copy)]
pub(super) struct Wrapper {
    pub(super) open: &'static str,
    close: &'static str,
    pub(super) inline: bool,
}

impl Wrapper {
    pub(super) fn open(input: &str) -> Option<Self> {
        let (open, close, inline) = [
            ("$$", "$$", false),
            ("$", "$", true),
            (r"\[", r"\]", false),
            (r"\(", r"\)", true),
            (r"\begin{equation}", r"\end{equation}", false),
            (r"\begin{equation*}", r"\end{equation*}", false),
            (r"\begin{displaymath}", r"\end{displaymath}", false),
        ]
        .into_iter()
        .find(|(open, _, _)| input.starts_with(*open))?;
        Some(Self {
            open,
            close,
            inline,
        })
    }

    // The first unescaped closing marker ends this pair. Never consume a
    // second expression just because it has the same last delimiter.
    pub(super) fn split(self, input: &str) -> Option<(&str, &str)> {
        let mut rest = input;
        while let Some(i) = rest.find(['\\', '$']) {
            rest = &rest[i..];
            if let Some(after) = rest.strip_prefix(self.close) {
                if self.open == "$" && after.starts_with('$') {
                    return None;
                }
                return Some((&input[..input.len() - rest.len()], after));
            }
            if rest.starts_with(self.open) || (self.open == "$$" && rest.starts_with('$')) {
                return None;
            }
            rest = skip_escape(rest);
        }
        None
    }
}

fn skip_escape(input: &str) -> &str {
    if input.starts_with(r"\\") || input.starts_with(r"\$") || input.starts_with("\\\x60") {
        &input[2..]
    } else {
        &input[1..]
    }
}

pub(super) fn heading(input: &str) -> Option<(u8, &str)> {
    let rest = input.trim_start_matches('#');
    let level = input.len() - rest.len();
    ((1..=6).contains(&level) && rest.starts_with(char::is_whitespace) && !rest.trim().is_empty())
        .then(|| (level as u8, rest.trim()))
}

// Keep the actual opening run. Tildes do not close backticks and a shorter
// run inside a longer fence belongs to the code example.
#[derive(Clone, Copy)]
struct Fence<'a>(&'a str);
impl<'a> Fence<'a> {
    fn open(line: &'a str) -> Option<Self> {
        let marker = line.chars().next()?;
        if !matches!(marker, '\x60' | '~') {
            return None;
        }
        let count = line.len() - line.trim_start_matches(marker).len();
        (count >= 3).then(|| Self(&line[..count]))
    }
    fn closes(&self, line: &str) -> bool {
        line.starts_with(self.0) && line.bytes().all(|b| b == self.0.as_bytes()[0])
    }
}

pub(super) fn envelope(raw: &str) -> Option<(&str, &str)> {
    let (first, rest) = raw.trim().split_once('\n')?;
    let fence = Fence::open(first)?;
    let (body, last) = rest.rsplit_once('\n')?;
    if !fence.closes(last.trim()) {
        return None;
    }
    let language = first[fence.0.len()..].trim();
    let markdown = language.eq_ignore_ascii_case("md") || language.eq_ignore_ascii_case("markdown");
    let mut nested: Option<Fence<'_>> = None;
    for line in body.lines().map(str::trim) {
        if let Some(inner) = nested {
            if inner.closes(line) {
                nested = None;
            }
        } else if fence.closes(line) {
            // Two sibling examples must not be mistaken for one transport wrapper.
            return None;
        } else if markdown {
            nested = Fence::open(line);
        }
    }
    nested.is_none().then_some((language, body.trim()))
}

// Single dollars are also used for prices. A bare amount, a pair of prices,
// or prose with a space next to a dollar must not consume the rest of a line.
fn looks_like_math(body: &str, after: &str) -> bool {
    if body.trim() != body
        || body.is_empty()
        || body.encode_utf16().take(201).count() > 200
        || after.starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    if body.contains('\\') {
        return true;
    }
    if body.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
        return false;
    }
    if body.contains([
        '^', '_', '{', '}', '=', '<', '>', '+', '*', '/', '-', '(', ')', '∑', '∫', '√', '≤', '≥',
        '∞',
    ]) {
        return true;
    }
    body.chars().all(|c| c.is_alphanumeric() || c == '.')
        && body.chars().filter(|c| c.is_alphabetic()).count() <= 2
}

fn paragraph(text: &str, out: &mut Vec<Block>) -> Result<(), String> {
    if !text.trim().is_empty() {
        append(out, Block::new(Kind::Paragraph, text.trim()))?;
    }
    Ok(())
}

fn flush(body: &mut String, out: &mut Vec<Block>) -> Result<(), String> {
    paragraph(body, out)?;
    body.clear();
    Ok(())
}

fn push_line(body: &mut String, line: &str) -> Result<(), String> {
    // A UTF-16 unit has at most three UTF-8 bytes. Stop accumulating a
    // malformed, unterminated block before allocating the whole reply.
    if body.len() + line.len() > 3 * 20_000 {
        return Err(TOO_MANY.into());
    }
    body.push_str(line);
    body.push('\n');
    Ok(())
}

fn skip_code(input: &str) -> &str {
    let mut rest = input.trim_start_matches('\x60');
    let count = input.len() - rest.len();
    while let Some(at) = rest.find('\x60') {
        let run = &rest[at..];
        rest = run.trim_start_matches('\x60');
        if run.len() - rest.len() == count {
            return rest;
        }
    }
    ""
}

fn inline(line: &str, body: &mut String, out: &mut Vec<Block>) -> Result<(), String> {
    let mut plain = line;
    let mut rest = line;
    while let Some(index) = rest.find(['\\', '$', '\x60']) {
        rest = &rest[index..];
        if rest.starts_with('\x60') {
            rest = skip_code(rest);
            continue;
        }
        let Some(wrapper) = Wrapper::open(rest) else {
            rest = skip_escape(rest);
            continue;
        };
        let content = &rest[wrapper.open.len()..];
        if let Some((code, after)) = wrapper.split(content)
            && !code.trim().is_empty()
            && !code.contains('\x60')
            && (wrapper.open != "$" || looks_like_math(code, after))
        {
            flush(body, out)?;
            paragraph(&plain[..plain.len() - rest.len()], out)?;
            let mut formula = Block::new(Kind::Formula, code.trim());
            formula.inline = wrapper.inline;
            append(out, formula)?;
            plain = after;
            rest = after;
        } else {
            rest = content;
        }
    }
    if plain.len() == line.len() {
        push_line(body, line)
    } else {
        paragraph(plain, out)
    }
}

pub(super) fn parse(raw: &str, out: &mut Vec<Block>) -> Result<(), String> {
    let mut body = String::new();
    let mut fence: Option<Fence<'_>> = None;
    let mut display: Option<Wrapper> = None;
    for line in raw.lines() {
        let t = line.trim();
        if let Some(marker) = fence {
            push_line(&mut body, line)?;
            if marker.closes(t) {
                flush(&mut body, out)?;
                fence = None;
            }
            continue;
        }
        if let Some(wrapper) = display {
            if t.is_empty() || Fence::open(t).is_some() || heading(t).is_some() {
                // Keep the unmatched opener and text intact. Do not swallow
                // the following section or reinterpret a code example.
                flush(&mut body, out)?;
                display = None;
            } else if let Some((end, after)) = wrapper.split(line) {
                if body.len() + end.len() > 3 * 20_000 {
                    return Err(TOO_MANY.into());
                }
                body.push_str(end);
                let code = body[wrapper.open.len()..].trim();
                if code.is_empty() {
                    body.push_str(wrapper.close);
                    flush(&mut body, out)?;
                } else {
                    append(out, Block::new(Kind::Formula, code))?;
                    body.clear();
                }
                display = None;
                if !after.trim().is_empty() {
                    inline(after, &mut body, out)?;
                }
                continue;
            } else {
                push_line(&mut body, line)?;
                continue;
            }
        }
        if t.is_empty() {
            flush(&mut body, out)?;
        } else if let Some(marker) = Fence::open(t) {
            flush(&mut body, out)?;
            fence = Some(marker);
            push_line(&mut body, line)?;
        } else if let Some((level, text)) = heading(t) {
            flush(&mut body, out)?;
            let mut title = Block::new(Kind::Heading, text);
            title.level = level;
            append(out, title)?;
        } else if let Some((alt, _)) = t
            .strip_prefix("![")
            .and_then(|s| s.split_once("]("))
            .filter(|(_, link)| link.ends_with(')') && !link.contains("!["))
        {
            flush(&mut body, out)?;
            append(out, Block::new(Kind::Figure, alt.trim()))?;
        } else if let Some(wrapper) = Wrapper::open(t)
            && !wrapper.inline
            && wrapper.split(&t[wrapper.open.len()..]).is_none()
        {
            flush(&mut body, out)?;
            display = Some(wrapper);
            push_line(&mut body, t)?;
        } else {
            inline(line, &mut body, out)?;
        }
    }
    flush(&mut body, out)
}
