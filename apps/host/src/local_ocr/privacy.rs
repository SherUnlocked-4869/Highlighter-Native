//! Match locally and retain only source rectangles for the editor. Windows
//! returns words, Paddle may return a whole line. Never guess character widths.
use super::{Line, windows_ocr};
use crate::settings::PrivacyRules;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};
use zeroize::Zeroizing;

type Bounds = [u32; 4];
const LIMIT: &str = "文字过多，请缩小识字范围";
const MISSING: &str = "缺少文字位置，请手动涂抹";

pub(crate) fn detect(lines: &[Line], rules: PrivacyRules) -> Result<Vec<Bounds>, &'static str> {
    if !rules.any() {
        return Ok(Vec::new());
    }
    if lines.len() > windows_ocr::MAX_WORDS {
        return Err(LIMIT);
    }
    let mut budget = windows_ocr::MAX_WORD_BYTES;
    let mut words = Vec::with_capacity(lines.len());
    for line in lines {
        budget = budget.checked_sub(line.text.len()).ok_or(LIMIT)?;
        if line.text.trim().is_empty() {
            continue;
        }
        let b = line
            .bounds
            .filter(|b| b[0] < b[2] && b[1] < b[3])
            .ok_or(MISSING)?;
        words.push((b, line.text.as_str()));
    }

    // OCR reading order can be column-major. Sort by vertical centre, then
    // by x inside a row, and never join distant columns into one number.
    let centre = |b: Bounds| b[1] + (b[3] - b[1]) / 2;
    words.sort_unstable_by_key(|&(b, _)| (centre(b), b[0]));
    let mut pending = words.as_mut_slice();
    let mut result = Vec::new();
    while let Some(&(first, _)) = pending.first() {
        let count = pending.partition_point(|&(b, _)| centre(b) < first[3]);
        let (row, rest) = pending.split_at_mut(count);
        pending = rest;
        row.sort_unstable_by_key(|&(b, _)| b[0]);
        for run in row.chunk_by(|&(a, _), &(b, _)| {
            b[0].saturating_sub(a[2]) <= (a[3] - a[1]).max(b[3] - b[1])
        }) {
            match_run(run, rules, &mut result);
        }
    }
    Ok(result)
}

fn normalize(text: &mut String, part: &str) {
    for ch in part.trim().chars() {
        let ch = match ch {
            '\u{ff01}'..='\u{ff5e}' => (ch as u32 - 0xfee0) as u8 as char,
            '‐' | '‑' | '–' | '—' | '−' => '-',
            '“' | '”' => '"',
            '。' => '.',
            '\u{200b}' | '\u{feff}' => continue,
            c if c.is_whitespace() && text.ends_with(' ') => continue,
            c if c.is_whitespace() => ' ',
            c => c,
        };
        text.push(ch.to_ascii_lowercase());
    }
}

fn match_run(run: &[(Bounds, &str)], rules: PrivacyRules, result: &mut Vec<Bounds>) {
    let size = run.iter().map(|(_, s)| s.len() + 1).sum();
    let mut text = Zeroizing::new(String::with_capacity(size));
    let mut spans = Vec::with_capacity(run.len());
    let mut tight = Vec::new();
    for (i, &(b, part)) in run.iter().enumerate() {
        if !text.is_empty() {
            let a = run[i - 1].0;
            if b[0].saturating_sub(a[2]) <= ((a[3] - a[1]).max(b[3] - b[1]) / 3).max(2) {
                tight.push(text.len());
            }
            text.push(' ');
        }
        let start = text.len();
        normalize(&mut text, part);
        spans.push((start..text.len(), false));
    }
    scan(&text, rules, &tight, |hit| {
        let start = spans.partition_point(|(r, _)| r.end <= hit.start);
        for (span, marked) in &mut spans[start..] {
            if span.start >= hit.end {
                break;
            }
            *marked = true;
        }
    });
    // Include the seams between consecutive fragments of a redacted value.
    let mut prev = false;
    for (&(b, _), (_, marked)) in run.iter().zip(spans) {
        if marked {
            if prev && let Some(a) = result.last_mut() {
                a[1] = a[1].min(b[1]);
                a[2] = a[2].max(b[2]);
                a[3] = a[3].max(b[3]);
            } else {
                result.push(b);
            }
        }
        prev = marked;
    }
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[a-z0-9_%+-]+(?: ?\. ?[a-z0-9_%+-]+)* ?@ ?[a-z0-9-]+(?: ?\. ?[a-z0-9-]+)* ?\. ?[a-z]{2,}",
    )
    .unwrap()
});
static IP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]{1,3}(?: ?\. ?[0-9]{1,3}){3}").unwrap());
// Keep labels outside the captured value when the engine supplies separate
// boxes. Unlabelled random strings are too ambiguous to treat as secrets.
static KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?:api ?[_-]? ?(?:key|token|secret)|secret ?[_-]? ?key|access ?[_-]? ?(?:key|token)|token|密钥|密鑰|金鑰|令牌)["']?(?: ?[:=] ?["']? ?| )|"#,
        r"bearer |",
        r"(sk ?[-_] ?|gh[pousr] ?_ ?|github ?_ ?pat ?_ ?|glpat ?- ?|hf ?_ ?|npm ?_ ?|xox[baprs] ?- ?|aiza|akia|asia)"
    )).unwrap()
});

fn scan(text: &str, rules: PrivacyRules, tight: &[usize], mut hit: impl FnMut(Range<usize>)) {
    let bytes = text.as_bytes();
    if rules.phone || rules.id_card || rules.bank_card {
        numbers(bytes, rules, &mut hit);
    }
    if rules.email {
        for m in EMAIL.find_iter(text) {
            hit(m.range());
        }
    }
    if rules.ipv4 {
        for m in IP.find_iter(text) {
            let left = &bytes[..m.start()];
            let right = &bytes[m.end()..];
            if !left.last().is_some_and(u8::is_ascii_alphanumeric)
                && !right.first().is_some_and(u8::is_ascii_alphanumeric)
                && !left
                    .strip_suffix(b".")
                    .and_then(|v| v.last())
                    .is_some_and(u8::is_ascii_digit)
                && !right
                    .strip_prefix(b".")
                    .and_then(|v| v.first())
                    .is_some_and(u8::is_ascii_digit)
                && m.as_str()
                    .split('.')
                    .all(|s| s.trim().parse::<u8>().is_ok())
            {
                hit(m.range());
            }
        }
    }
    if rules.api_key {
        let mut covered = 0;
        for caps in KEY.captures_iter(text) {
            let m = caps.get(0).unwrap();
            let prefix = caps.get(1).is_some();
            if m.end() <= covered
                || (prefix
                    && bytes[..m.start()]
                        .last()
                        .is_some_and(u8::is_ascii_alphanumeric))
            {
                continue;
            }
            let start = if prefix { m.start() } else { m.end() };
            let bare_label = !prefix && m.as_str() != "bearer " && !m.as_str().contains([':', '=']);
            let minimum = if prefix { 12 } else { 8 };
            let mut end = m.end();
            let mut count = 0;
            // Keep repeated bare labels without values (e.g. a table of
            // names) from rescanning the entire row at every occurrence.
            for chunk in text[m.end()..].split(' ').take(64) {
                let len = chunk
                    .bytes()
                    .take_while(|c| c.is_ascii_alphanumeric() || b"._~+/-=".contains(c))
                    .count();
                let adjacent = tight.binary_search(&end).is_ok();
                // Windows OCR can split a Latin letter into its own CJK
                // symbol. Bridge only a single glyph touching both fragments
                // of an already labelled or prefixed value.
                if len == 0
                    && count > 0
                    && adjacent
                    && !chunk.is_ascii()
                    && chunk.chars().count() == 1
                    && tight.binary_search(&(end + 1 + chunk.len())).is_ok()
                {
                    end += 1 + chunk.len();
                    continue;
                }
                let joined = matches!(bytes[end - 1], b'-' | b'_' | b'/' | b'.');
                if len == 0 || (count >= minimum && !adjacent && !joined) {
                    break;
                }
                if count != 0 {
                    end += 1;
                }
                count += len;
                end += len;
                if len != chunk.len() {
                    break;
                }
            }
            if count >= minimum && (!bare_label || bytes[start..end].iter().any(u8::is_ascii_digit))
            {
                covered = end;
                hit(start..end);
            }
        }
    }
}

// Test candidate boundaries individually. OCR may insert spaces between
// every digit or put two complete numbers on a single line. Limit each
// probe to the length of the longest supported card.
fn numbers(bytes: &[u8], rules: PrivacyRules, hit: &mut impl FnMut(Range<usize>)) {
    let mut consumed = 0;
    for (start, &first) in bytes.iter().enumerate() {
        if start < consumed
            || !first.is_ascii_digit()
            || (start > 0 && bytes[start - 1].is_ascii_digit())
        {
            continue;
        }
        let mut digits = [0; 19];
        let mut n = 0;
        let mut candidate = None;
        // A hyphen may be returned as its own word, e.g. "1 - 3 - 8".
        for (offset, &c) in bytes[start..].iter().take(4 * digits.len()).enumerate() {
            if c == b' ' || c == b'-' {
                continue;
            }
            if !c.is_ascii_digit() && !(c == b'x' && n == 17) {
                break;
            }
            digits[n] = c;
            n += 1;
            let end = start + offset + 1;
            if !bytes
                .get(end)
                .is_some_and(|c| c.is_ascii_digit() || *c == b'x')
            {
                let d = &digits[..n];
                // An ID split after the region code can otherwise match a
                // second time as a phone number beginning with the year.
                if id_card(d) {
                    candidate = Some((end, rules.id_card));
                } else if (rules.phone && phone(d)) || (rules.bank_card && bank_card(d)) {
                    candidate = Some((end, true));
                }
            }
            if n == digits.len() || c == b'x' {
                break;
            }
        }
        if let Some((end, enabled)) = candidate {
            consumed = end;
            if enabled {
                hit(start..end);
            }
        }
    }
}

fn phone(d: &[u8]) -> bool {
    let d = d
        .strip_prefix(b"0086")
        .or_else(|| d.strip_prefix(b"86"))
        .unwrap_or(d);
    d.len() == 11 && d[0] == b'1' && matches!(d[1], b'3'..=b'9')
}

fn id_card(d: &[u8]) -> bool {
    // Check region and birth date structure. A misread check digit should
    // not leave an otherwise identifiable citizen ID exposed.
    if !matches!(d.len(), 15 | 18) {
        return false;
    }
    let pair = |i| (d[i] - b'0') * 10 + d[i + 1] - b'0';
    let month = if d.len() == 15 { 8 } else { 10 };
    matches!(pair(0), 11..=15 | 21..=23 | 31..=37 | 41..=46 | 50..=54 | 61..=65 | 71 | 81 | 82)
        && (d.len() == 15 || (18..=20).contains(&pair(6)))
        && (1..=12).contains(&pair(month))
        && (1..=31).contains(&pair(month + 2))
}

fn bank_card(d: &[u8]) -> bool {
    if !(13..=19).contains(&d.len()) || !matches!(d[0], b'3'..=b'6') || d.ends_with(b"x") {
        return false;
    }
    let mut sum = 0u32;
    for (i, &byte) in d.iter().rev().enumerate() {
        let mut digit = u32::from(byte - b'0');
        if i % 2 != 0 {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
    }
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: PrivacyRules = PrivacyRules {
        phone: true,
        id_card: true,
        api_key: true,
        email: true,
        bank_card: true,
        ipv4: true,
    };

    fn word(s: &str, b: Bounds) -> Line {
        Line {
            bounds: Some(b),
            text: s.to_owned(),
        }
    }

    fn marked(s: &str, rules: PrivacyRules) -> bool {
        !detect(&[word(s, [1, 2, 200, 20])], rules)
            .unwrap()
            .is_empty()
    }

    #[test]
    fn each_switch_limits_its_own_matches() {
        for (s, off) in [
            (
                "＋８６ １３８－００００－００００",
                PrivacyRules {
                    phone: false,
                    ..ALL
                },
            ),
            (
                "110105 19491231 002Ｘ",
                PrivacyRules {
                    id_card: false,
                    ..ALL
                },
            ),
            (
                "110105 491231 002",
                PrivacyRules {
                    id_card: false,
                    ..ALL
                },
            ),
            (
                "邮箱：demo+tag ＠ example 。 test",
                PrivacyRules {
                    email: false,
                    ..ALL
                },
            ),
            (
                "sk-proj-Abcdef12345678",
                PrivacyRules {
                    api_key: false,
                    ..ALL
                },
            ),
            (
                "4111-1111 1111-1111",
                PrivacyRules {
                    bank_card: false,
                    ..ALL
                },
            ),
            ("IP=192 . 0 . 2 . 1。", PrivacyRules { ipv4: false, ..ALL }),
        ] {
            assert!(marked(s, ALL), "missed synthetic case {s}");
            assert!(
                !marked(s, off),
                "disabled category matched synthetic case {s}"
            );
        }
    }

    #[test]
    fn rejects_non_sensitive_formats_and_embedded_numbers() {
        for s in [
            "订单号 41380000000000",
            "110105 19491342 002X",
            "4111-1111-1111-1112",
            "不含域名 @example.test",
            "a@example",
            "task-abcdefghijk123456",
            "API key management",
            "0123456789abcdefabcdef",
            "256.1.1.1",
            "版本 v1.2.3.4",
            "1.2.3.4.5",
        ] {
            assert!(!marked(s, ALL), "unexpected match in synthetic case {s}");
        }
    }

    #[test]
    fn recognizes_prefixed_and_labelled_credentials_without_a_provider() {
        for s in [
            r#"{"api_key": "demotest-1234"}"#,
            "API KEY DEMO12345",
            "API _ KEY : demo12345",
            "OPENAI_API_KEY = 'demo12345'",
            "授权密钥：abcdef1234",
            "Authorization: Bearer abcdefgh.01234",
            "sk-ant-demo1234567890",
            "ghp_synthetic123456789",
            "ＡＩｚａDemo12345678",
        ] {
            assert!(marked(s, ALL));
        }
    }

    #[test]
    fn joins_unsorted_fragments_but_never_crosses_gaps_or_rows() {
        let words = [
            word("手机", [0, 1, 24, 17]),
            word("００００", [61, 2, 90, 18]),
            word("138", [28, 1, 56, 19]),
            word("0000", [96, 0, 125, 16]),
            word("工作", [130, 2, 155, 18]),
            word("138", [10, 24, 40, 40]),
            word("00000000", [120, 24, 180, 40]),
            word("00000000", [10, 45, 75, 61]),
        ];
        assert_eq!(detect(&words, ALL).unwrap(), [[28, 0, 125, 19]]);
    }

    #[test]
    fn fragmented_key_includes_touching_suffixes_but_stops_at_another_field() {
        let words = [
            word("API_KEY", [38, 173, 185, 206]),
            word("samp", [206, 180, 292, 206]),
            word("《", [296, 173, 299, 199]),
            word("e123456", [303, 173, 439, 199]),
            word("sk-proj-a12bc345def", [5, 230, 128, 246]),
            word("QWERasdf", [131, 230, 197, 246]),
            word("13800000000", [209, 230, 310, 246]),
        ];
        let rules = PrivacyRules {
            phone: false,
            ..ALL
        };
        assert_eq!(
            detect(&words, rules).unwrap(),
            [[206, 173, 439, 206], [5, 230, 197, 246]]
        );
    }

    #[test]
    fn limits_hit_to_value_boxes_and_keeps_disjoint_matches() {
        let words = [
            word("API_KEY:", [2, 0, 45, 16]),
            word("abc123", [50, 0, 80, 16]),
            word("test1234", [84, 0, 134, 16]),
            word("email", [145, 0, 180, 16]),
            word("local", [190, 0, 225, 16]),
            word("@", [227, 0, 240, 16]),
            word("example", [241, 0, 285, 16]),
            word(".", [286, 12, 289, 16]),
            word("test", [290, 0, 312, 16]),
        ];
        assert_eq!(
            detect(&words, ALL).unwrap(),
            [[50, 0, 134, 16], [190, 0, 312, 16]]
        );
    }

    #[test]
    fn one_ocr_block_gets_one_complete_cover_even_with_multiple_hits() {
        let b = [300, 20, 1300, 44];
        let text = format!(
            "{}联系方式 13800000000 / demo@example.test",
            "x".repeat(60_000)
        );
        assert_eq!(detect(&[word(&text, b)], ALL).unwrap(), [b]);
    }

    #[test]
    fn recognises_a_value_after_repeated_labels_and_adjacent_numbers() {
        let label = "api-key ".repeat(512);
        assert!(!marked(&label, ALL));
        assert!(marked(&format!("{label}API_KEY=synth12345"), ALL));
        let words = [
            word("13800000000", [0, 0, 70, 16]),
            word("13900000000", [74, 0, 144, 16]),
        ];
        assert_eq!(detect(&words, ALL).unwrap(), [[0, 0, 144, 16]]);
    }

    #[test]
    fn missing_geometry_and_oversized_input_do_not_succeed_partially() {
        let valid = word("13800000000", [1, 2, 200, 20]);
        let no_box = Line {
            text: "demo@example.test".to_string(),
            bounds: None,
        };
        assert_eq!(detect(&[valid.clone(), no_box], ALL), Err(MISSING));
        assert_eq!(detect(&[word("demo", [0, 0, 0, 4])], ALL), Err(MISSING));
        assert_eq!(
            detect(&vec![valid; windows_ocr::MAX_WORDS + 1], ALL),
            Err(LIMIT)
        );
        let huge = word(&"x".repeat(windows_ocr::MAX_WORD_BYTES + 1), [2, 0, 45, 16]);
        assert_eq!(detect(&[huge], ALL), Err(LIMIT));
    }
}
