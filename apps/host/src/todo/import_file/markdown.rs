use super::*;

// Decode only numeric escapes emitted by export::plain, in a single pass.
// An escaped literal such as "&#38;&#35;91;" must remain "&#91;".
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut parts = text.split("&#");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((digits, rest)) = part.split_once(';')
            && digits.len() <= 3
            && let Ok(code) = digits.parse::<u32>()
            && let Some(ch) = char::from_u32(code)
            && "&<>@:./\\[]()\x60*_~#!|$".contains(ch)
        {
            out.push(ch);
            out.push_str(rest);
        } else {
            out.push_str("&#");
            out.push_str(part);
        }
    }
    out
}

// Match export::report_line's optional fields in order. Entering the tags
// field ends metadata parsing; a tag can itself contain " · " and a status.
fn report_due<'a>(mut fields: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut next = fields.next();
    if next.is_some_and(|s| {
        ["计划 ", "計畫 ", "Planned "]
            .iter()
            .any(|p| s.starts_with(p))
    }) {
        next = fields.next();
    }
    let mut due = "";
    if let Some(d) = next.and_then(|s| s.strip_prefix("截止 ").or_else(|| s.strip_prefix("Due ")))
    {
        due = d;
        next = fields.next();
    }
    if next.is_some_and(|s| matches!(parse_time(s, false), Ok(Some(_)))) {
        next = fields.next();
    }
    next.is_none_or(|s| s.starts_with("&#35;")).then_some(due)
}

fn item(preview: &mut Preview, line: usize, text: &str, done: bool) -> Result<(), String> {
    const SEP: &str = " · ";
    for (offset, _) in text.match_indices(SEP) {
        let mut fields = text[offset + SEP.len()..].split(SEP);
        let Some(status) = fields.next().and_then(state) else {
            continue;
        };
        let Some(due) = report_due(fields) else {
            continue;
        };
        let prefix = &text[..offset];
        let row = if let Some((title, list)) = prefix.split_once(SEP) {
            // Both title and list can contain the separator. Keep both
            // in ambiguous cases, so no title text is silently lost.
            let ambiguous = list.contains(SEP);
            let title = unescape(if ambiguous { prefix } else { title });
            let row = preview.add(line, &title, "", due)?;
            if ambiguous {
                row.warn(pick(
                    "标题含清单名，请核对",
                    "Check title and list name",
                    "標題含清單名稱，請核對",
                ));
            }
            row
        } else {
            preview.add(line, text, "", "")?
        };
        if done || status != State::Open {
            row.closed(status == State::Skipped);
        }
        return Ok(());
    }
    let row = preview.add(line, text, "", "")?;
    if done {
        row.closed(false);
    }
    Ok(())
}

pub(super) fn parse(text: &str) -> Result<Preview, String> {
    let mut preview = Preview {
        rows: Vec::new(),
        notice: pick(
            "Markdown 仅导入复选项标题和回顾截止时间。请核对含「 · 」的标题。",
            "Markdown keeps task titles and review due dates. Check titles with “ · ”.",
            "Markdown 僅匯入核取項標題與回顧截止時間。請核對含「 · 」的標題。",
        )
        .into(),
    };
    let mut fence: Option<&str> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim_start();
        if let Some(marker) = fence {
            if let Some(tail) = line.strip_prefix(marker)
                && tail
                    .trim_start_matches(marker.as_bytes()[0] as char)
                    .trim()
                    .is_empty()
            {
                fence = None;
            }
            continue;
        }
        if let Some(&ch @ (b'\x60' | b'~')) = line.as_bytes().first() {
            let size = line.bytes().take_while(|&c| c == ch).count();
            if size >= 3 {
                fence = Some(&line[..size]);
                continue;
            }
        }
        let (tail, done) = if let Some(tail) = line.strip_prefix("- [ ]") {
            (tail, false)
        } else if let Some(tail) = line
            .strip_prefix("- [x]")
            .or_else(|| line.strip_prefix("- [X]"))
        {
            (tail, true)
        } else {
            continue;
        };
        if tail.is_empty() || tail.starts_with(char::is_whitespace) {
            item(&mut preview, i + 1, tail.trim(), done)?;
        }
    }
    Ok(preview)
}
