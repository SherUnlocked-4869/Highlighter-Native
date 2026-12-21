//! Match locally and retain only source rectangles for the editor. Windows
//! returns words. Paddle may return several fields in a single text block.
use super::{Image, Line, windows_ocr};
use crate::settings::PrivacyRules;
use regex::Regex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{ops::Range, sync::LazyLock};
use zeroize::Zeroizing;

type Bounds = [u32; 4];
const LIMIT: &str = "文字过多，请缩小识字范围";
const MISSING: &str = "缺少文字位置，请手动涂抹";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mask {
    pub bounds: Bounds,
    // A cut inside a line may have only a couple of blank pixels
    // between the value and the neighbouring label.
    pub max_pad: [u32; 2],
}

impl From<Bounds> for Mask {
    fn from(bounds: Bounds) -> Self {
        Self {
            bounds,
            max_pad: [u32::MAX; 2],
        }
    }
}

impl Mask {
    fn extend(&mut self, other: Self) {
        if other.bounds[0] < self.bounds[0] {
            self.bounds[0] = other.bounds[0];
            self.max_pad[0] = other.max_pad[0];
        }
        if other.bounds[2] > self.bounds[2] {
            self.bounds[2] = other.bounds[2];
            self.max_pad[1] = other.max_pad[1];
        }
        self.bounds[1] = self.bounds[1].min(other.bounds[1]);
        self.bounds[3] = self.bounds[3].max(other.bounds[3]);
    }
}

pub(crate) fn locate(
    lines: &[Line],
    rules: PrivacyRules,
    image: Option<&Image>,
    cancel: &AtomicBool,
) -> Result<Vec<Mask>, &'static str> {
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
    // Overlapping boxes must not turn a single scan into repeated reads of
    // the entire crop. Retain the original box when the budget runs out.
    let mut pixels_left = 2 * super::protocol::MAX_INPUT;
    while let Some(&(first, _)) = pending.first() {
        if cancel.load(Ordering::Relaxed) {
            return Err(super::image::CANCELLED);
        }
        let count = pending.partition_point(|&(b, _)| centre(b) < first[3]);
        let (row, rest) = pending.split_at_mut(count);
        pending = rest;
        row.sort_unstable_by_key(|&(b, _)| b[0]);
        for run in row.chunk_by(|&(a, _), &(b, _)| {
            b[0].saturating_sub(a[2]) <= (a[3] - a[1]).max(b[3] - b[1])
        }) {
            match_run(run, rules, &mut result, image, &mut pixels_left);
        }
    }
    Ok(result)
}

// Relative advances are only a prior for the gap search. Keep the original
// full-width punctuation and case even though matching folds both.
fn advance(ch: char) -> u32 {
    match ch {
        ' ' => 40,
        'i' | 'l' | 'I' | '.' | ':' | ';' | ',' | '!' | '\'' | '|' => 28,
        't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '/' | '-' => 38,
        'm' | 'w' | 'W' | 'M' | '@' => 88,
        'A'..='Z' => 66,
        '0'..='9' => 59,
        c if c.is_ascii() => 54,
        _ => 100,
    }
}

// A space inside a Paddle block may be an OCR artefact in a key. Keep
// mixed-case or alphanumeric fragments, stopping at normal prose and
// separators. This is only consulted after a key label or known prefix.
fn key_fragment(s: &str) -> bool {
    let mut upper = 0;
    let mut lower = 0;
    let mut digits = 0;
    for c in s.bytes().take(64) {
        match c {
            b'A'..=b'Z' => upper += 1,
            b'a'..=b'z' => lower += 1,
            b'0'..=b'9' => digits += 1,
            b'-' | b'_' => (),
            _ => break,
        }
    }
    upper + lower + digits >= 4 && ((digits > 0 && upper + lower > 0) || (upper >= 2 && lower > 0))
}

fn normalize(text: &mut String, part: &str, widths: &mut Vec<u32>, tight: &mut Vec<usize>) {
    let part = part.trim();
    for (i, original) in part.char_indices() {
        let ch = match original {
            '\u{ff01}'..='\u{ff5e}' => (original as u32 - 0xfee0) as u8 as char,
            '‐' | '‑' | '–' | '—' | '−' => '-',
            '“' | '”' => '"',
            '。' => '.',
            '\u{200b}' | '\u{feff}' => continue,
            c if c.is_whitespace() && text.ends_with(' ') => continue,
            c if c.is_whitespace() => {
                if key_fragment(&part[i + c.len_utf8()..]) {
                    tight.push(text.len());
                }
                ' '
            }
            c => c,
        };
        let next = widths.last().unwrap() + advance(original);
        text.push(ch.to_ascii_lowercase());
        widths.resize(text.len() + 1, next);
    }
}

fn match_run(
    run: &[(Bounds, &str)],
    rules: PrivacyRules,
    result: &mut Vec<Mask>,
    image: Option<&Image>,
    pixels_left: &mut u32,
) {
    let size = run.iter().map(|(_, s)| s.len() + 1).sum();
    let mut text = Zeroizing::new(String::with_capacity(size));
    let mut spans = Vec::with_capacity(run.len());
    let mut tight = Vec::new();
    let mut widths = Zeroizing::new(Vec::with_capacity(size + 1));
    widths.push(0);
    for (i, &(b, part)) in run.iter().enumerate() {
        if !text.is_empty() {
            let a = run[i - 1].0;
            if b[0].saturating_sub(a[2]) <= ((a[3] - a[1]).max(b[3] - b[1]) / 3).max(2) {
                tight.push(text.len());
            }
            text.push(' ');
            let previous = *widths.last().unwrap();
            widths.push(previous);
        }
        let start = text.len();
        normalize(&mut text, part, &mut widths, &mut tight);
        spans.push(start..text.len());
    }
    let mut hits = Vec::new();
    scan(&text, rules, &tight, |hit| hits.push(hit));
    hits.sort_unstable_by_key(|h| h.start);
    // A hit can cross word boxes. Conversely, two hits may share one box
    // with an ordinary label between them. Keep both byte boundaries.
    let mut previous = None;
    let mut hits = hits.into_iter().peekable();
    while let Some(mut hit) = hits.next() {
        while let Some(other) = hits.next_if(|other| other.start <= hit.end) {
            hit.end = hit.end.max(other.end);
        }
        let start = spans.partition_point(|s| s.end <= hit.start);
        for (i, s) in spans
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, s)| s.start < hit.end)
        {
            let b = run[i].0;
            let part = s.start.max(hit.start)..s.end.min(hit.end);
            let region = if part == *s || part.is_empty() {
                b.into()
            } else {
                image
                    .and_then(|img| {
                        img.inline_bounds(
                            b,
                            &widths[s.start..=s.end],
                            part.start - s.start..part.end - s.start,
                            pixels_left,
                        )
                    })
                    .unwrap_or_else(|| b.into())
            };
            if let Some((last, at_end)) = previous
                && let Some(a) = result.last_mut()
                && ((last + 1 == i && at_end && part.start == s.start)
                    || (last == i && region.bounds[0] <= a.bounds[2]))
            {
                a.extend(region);
            } else {
                result.push(region);
            }
            previous = Some((i, part.end == s.end));
        }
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

    fn detect(lines: &[Line], rules: PrivacyRules) -> Result<Vec<Bounds>, &'static str> {
        locate(lines, rules, None, &AtomicBool::new(false))
            .map(|regions| regions.into_iter().map(|m| m.bounds).collect())
    }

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
    fn keep_labels_between_two_values_in_one_or_two_paddle_blocks() {
        let mut pixels = vec![240; 400 * 20];
        for row in pixels.chunks_exact_mut(400).skip(2).take(16).step_by(3) {
            for offset in [0, 200] {
                for r in [3..39, 48..152, 164..197] {
                    row[offset + r.start..offset + r.end].fill(20);
                }
            }
        }
        let image = Image::gray(400, 20, pixels).unwrap();
        let cancel = AtomicBool::new(false);
        let pair = [
            word("电话：13800000000已绑定", [0, 0, 200, 20]),
            word("电话：13900000000已绑定", [200, 0, 400, 20]),
        ];
        let combined = [word(
            "电话：13800000000已绑定电话：13900000000已绑定",
            [0, 0, 400, 20],
        )];
        for lines in [&pair[..], &combined[..]] {
            let masks = locate(lines, ALL, Some(&image), &cancel).unwrap();
            assert_eq!(masks.len(), 2);
            assert_eq!(masks[0].bounds, [48, 1, 152, 19]);
            assert_eq!(masks[1].bounds, [248, 1, 352, 19]);
            assert_eq!(masks[0].max_pad, [9, 12]);
        }
        let blank = Image::gray(400, 20, vec![255; 400 * 20]).unwrap();
        let fallback = locate(&combined, ALL, Some(&blank), &cancel).unwrap();
        assert_eq!(fallback, [Mask::from([0, 0, 400, 20])]);
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            locate(&pair, ALL, Some(&image), &cancel),
            Err(super::super::image::CANCELLED)
        );
    }

    #[test]
    fn keep_split_key_tail_and_byte_offsets_after_normalization() {
        let mut text = String::new();
        let mut widths = vec![0];
        let mut tight = Vec::new();
        normalize(
            &mut text,
            "密钥：abcdef012345 QWERasdf AB12 / sandbox",
            &mut widths,
            &mut tight,
        );
        assert_eq!(widths.len(), text.len() + 1);
        assert_eq!(widths["密钥:".len()], 300);
        let mut hits = vec![];
        scan(&text, ALL, &tight, |r| hits.push(&text[r]));
        assert_eq!(hits, ["abcdef012345 qwerasdf ab12"]);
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
