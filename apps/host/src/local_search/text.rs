//! Read one bounded prefix. Never feed an incomplete document to a JSON
//! validator, or build a map that silently replaces earlier duplicate keys.
use super::{PREVIEW_TEXT_MAX, Preview};
use std::{borrow::Cow, io::Read};

#[derive(Debug, Default, PartialEq, Eq)]
pub enum JsonLayout {
    #[default]
    Unavailable,
    Ready(String),
    Invalid,
    TooLong,
    TooDeep,
}

fn decode(bytes: &[u8], truncated: bool) -> Option<(String, bool)> {
    if matches!(bytes, [0xff, 0xfe, ..] | [0xfe, 0xff, ..]) {
        let (pairs, tail) = bytes[2..].as_chunks::<2>();
        let mut words: Vec<_> = pairs
            .iter()
            .map(|&pair| {
                if bytes[0] == 0xff {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        if truncated && matches!(words.last().copied(), Some(0xd800..=0xdbff)) {
            words.pop();
        }
        let mut lossy = false;
        let mut text: String = char::decode_utf16(words)
            .map(|c| {
                c.unwrap_or_else(|_| {
                    lossy = true;
                    char::REPLACEMENT_CHARACTER
                })
            })
            .collect();
        if !tail.is_empty() && !truncated {
            lossy = true;
            text.push(char::REPLACEMENT_CHARACTER);
        }
        return (!text.contains('\0')).then_some((text, lossy));
    }
    let mut bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if bytes.contains(&0) {
        return None;
    }
    // At most the final code point can be incomplete because of our cap.
    if truncated
        && let Some(start) = bytes.iter().rposition(|b| b & 0xc0 != 0x80)
        && let Err(error) = str::from_utf8(&bytes[start..])
        && error.error_len().is_none()
    {
        bytes = &bytes[..start];
    }
    let text = String::from_utf8_lossy(bytes);
    let lossy = matches!(text, Cow::Owned(_));
    Some((text.into_owned(), lossy))
}

// RawValue validates a single complete JSON value without converting any
// number, string escape, or object member. Copy all non-whitespace verbatim.
// Bound indentation separately from the input budget.
fn pretty(input: &str, limit: usize) -> JsonLayout {
    if serde_json::from_str::<&serde_json::value::RawValue>(input).is_err() {
        return JsonLayout::Invalid;
    }
    let mut output = String::with_capacity(input.len().min(limit));
    let mut chars_left = limit;
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut previous = None;
    for c in input.chars() {
        if !quoted {
            if c.is_ascii_whitespace() {
                continue;
            }
            let closing = matches!(c, ']' | '}');
            if closing {
                depth = depth.saturating_sub(1);
            }
            let opening = matches!(previous, Some('[' | '{'));
            let padding = if (closing || opening || previous == Some(',')) && !(opening && closing)
            {
                1 + 2 * depth
            } else if previous == Some(':') {
                1
            } else {
                0
            };
            if padding > chars_left {
                return JsonLayout::TooLong;
            }
            if padding > 0 {
                if previous == Some(':') {
                    output.push(' ');
                } else {
                    output.push('\n');
                    output.extend(std::iter::repeat_n(' ', 2 * depth));
                }
                chars_left -= padding;
            }
            if matches!(c, '[' | '{') {
                depth += 1;
                if depth > 128 {
                    return JsonLayout::TooDeep;
                }
            }
            quoted = c == '"';
            previous = Some(c);
        } else if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = false;
        }
        if chars_left == 0 {
            return JsonLayout::TooLong;
        }
        chars_left -= 1;
        output.push(c);
    }
    JsonLayout::Ready(output)
}

pub(super) fn read(reader: impl Read, kind: &'static str, preview: Preview) -> Preview {
    let mut bytes = Vec::with_capacity((preview.size as usize).min(PREVIEW_TEXT_MAX) + 1);
    if reader
        .take(PREVIEW_TEXT_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return preview.unreadable();
    }
    let truncated = bytes.len() > PREVIEW_TEXT_MAX;
    bytes.truncate(PREVIEW_TEXT_MAX);
    let Some((mut text, lossy)) = decode(&bytes, truncated) else {
        return preview.info("binary");
    };
    let normalized = text.contains('\r');
    if normalized {
        text = text.replace("\r\n", "\n").replace('\r', "\n");
    }
    if !truncated && text.trim().is_empty() {
        return preview.info("empty");
    }
    let json = if kind == "json" && !truncated && !lossy {
        pretty(&text, PREVIEW_TEXT_MAX)
    } else {
        JsonLayout::Unavailable
    };
    Preview {
        kind,
        text,
        truncated,
        normalized,
        lossy,
        json,
        ..preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(input: &[u8]) -> Preview {
        read(
            input,
            "json",
            Preview {
                ok: true,
                ..Default::default()
            },
        )
    }

    #[test]
    fn preserves_duplicates_numbers_and_escapes_in_both_views() {
        let raw = r#"{"id":"A","id":"B","n":18446744073709551617,"v":1.2300e+45,"s":"a b ,:[{ \" \u0041 \\","empty":[{},[]]}"#;
        let result = json(raw.as_bytes());
        assert_eq!(result.text, raw);
        assert_eq!(
            result.json,
            JsonLayout::Ready(
                r#"{
  "id": "A",
  "id": "B",
  "n": 18446744073709551617,
  "v": 1.2300e+45,
  "s": "a b ,:[{ \" \u0041 \\",
  "empty": [
    {},
    []
  ]
}"#
                .into()
            )
        );
        assert_eq!(
            pretty(" [ 1e9999 ] ", 64),
            JsonLayout::Ready("[\n  1e9999\n]".into())
        );
        assert_eq!(pretty("[1,]", 64), JsonLayout::Invalid);
        assert_eq!(pretty("true false", 64), JsonLayout::Invalid);
        assert_eq!(
            pretty(r#""中文""#, 4),
            JsonLayout::Ready(r#""中文""#.into())
        );
        assert_eq!(pretty(r#""中文""#, 3), JsonLayout::TooLong);
        let nested = format!("{}{}", "[".repeat(129), "]".repeat(129));
        assert_eq!(pretty(&nested, PREVIEW_TEXT_MAX), JsonLayout::TooDeep);
    }

    #[test]
    fn sentinel_distinguishes_full_input_from_even_a_parseable_prefix() {
        let mut doc = vec![b' '; PREVIEW_TEXT_MAX];
        doc[..2].copy_from_slice(b"{}");
        let result = json(&doc);
        assert!(!result.truncated);
        assert_eq!(result.json, JsonLayout::Ready("{}".into()));
        doc.push(b' ');
        let result = json(&doc);
        assert!(result.truncated);
        assert_eq!(result.json, JsonLayout::Unavailable);
        assert_eq!(result.text.len(), PREVIEW_TEXT_MAX);
        let result = json(format!("{{\"id\":\"{}\"}}", "x".repeat(PREVIEW_TEXT_MAX)).as_bytes());
        assert!(result.truncated);
        assert_eq!(result.json, JsonLayout::Unavailable);
        let result = json(format!("[{}0]", "0,".repeat(110_000)).as_bytes());
        assert!(!result.truncated);
        assert_eq!(result.json, JsonLayout::TooLong);
        let mut endless = std::io::repeat(b'a').take(PREVIEW_TEXT_MAX as u64 + 3);
        read(&mut endless, "text", Preview::default());
        assert_eq!(endless.limit(), 2);
    }

    #[test]
    fn encoding_loss_and_clipped_characters_are_distinct() {
        assert_eq!(decode(b"\xef\xbb\xbfhi", false), Some(("hi".into(), false)));
        assert_eq!(
            decode(&[0xff, 0xfe, b'A', 0, b'B', 0], false),
            Some(("AB".into(), false))
        );
        assert_eq!(
            decode(&[0xfe, 0xff, 0, b'A', 0, b'B'], false),
            Some(("AB".into(), false))
        );
        assert!(decode(b"a\0b", false).is_none());
        for bytes in [
            &b"X\xe4\xb8"[..],
            &[0xff, 0xfe, b'X', 0, 0, 0xd8],
            &[0xfe, 0xff, 0, b'X', 0xd8],
        ] {
            assert_eq!(decode(bytes, true), Some(("X".into(), false)));
            assert!(decode(bytes, false).unwrap().1);
        }
        let result = json(b"\"x\xff\"");
        assert!(result.lossy);
        assert_eq!(result.json, JsonLayout::Unavailable);
        let result = json(b"{\r\n}");
        assert!(result.normalized);
        assert_eq!(result.text, "{\n}");
    }
}
