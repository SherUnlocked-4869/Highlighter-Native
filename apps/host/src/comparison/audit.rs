//! Local, conservative checks of the approved input, never a correctness score.
//! The comparison window receives only bounded differences, not a second source.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audit {
    pub corrected: bool,
    pub missing: Vec<(String, u16)>,
    pub extra: Vec<(String, u16)>,
    pub more: bool,
}

impl Audit {
    pub fn differs(&self) -> bool {
        !self.missing.is_empty() || !self.extra.is_empty()
    }
}

#[derive(Clone)]
pub(crate) struct Input {
    corrected: bool,
    counts: BTreeMap<String, i16>,
}

impl Input {
    pub(crate) fn new(source: &str, corrected: bool) -> Option<Self> {
        let mut counts = BTreeMap::new();
        count(source, 1, &mut counts)?;
        Some(Self { counts, corrected })
    }

    pub(crate) fn check(mut self, translation: &str) -> Option<Audit> {
        count(translation, -1, &mut self.counts)?;
        let mut result = Audit {
            corrected: self.corrected,
            missing: Vec::new(),
            extra: Vec::new(),
            more: false,
        };
        for (token, n) in self.counts {
            if n == 0 {
                continue;
            }
            let list = if n > 0 {
                &mut result.missing
            } else {
                &mut result.extra
            };
            if list.len() < 4 {
                list.push((token, n.unsigned_abs()));
            } else {
                result.more = true;
            }
        }
        Some(result)
    }
}

// A variable is a single token even when it contains digits. Preserve decimal
// punctuation, signs and common unit names for human review. Never infer a
// thousands separator, perform a conversion or normalize a leading-zero ID.
fn count(text: &str, change: i16, out: &mut BTreeMap<String, i16>) -> Option<()> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\{[a-zA-Z0-9_]+\}|%[sd]|[-+−＋－]?[0-9]+(?:[.,][0-9]+)*").unwrap()
    });
    if text.len() > 64 * 1024 {
        return None;
    }
    for (index, token) in TOKEN.find_iter(text).enumerate() {
        if index >= 512 || token.len() > 32 {
            return None;
        }
        let mut key = token.as_str().to_owned();
        if !key.starts_with(['{', '%']) {
            if key.starts_with(['−', '－']) {
                key.replace_range(..'−'.len_utf8(), "-");
            } else if key.starts_with('＋') {
                key.replace_range(..'＋'.len_utf8(), "+");
            }
            let tail = text[token.end()..]
                .trim_start_matches([' ', '\t', '\u{00a0}', '\u{202f}', '\u{3000}']);
            if tail.starts_with('％')
                || (tail.starts_with('%') && !tail.starts_with("%s") && !tail.starts_with("%d"))
            {
                key.push('%');
            } else if let Some(unit) = [
                "ms", "s", "min", "h", "mm", "cm", "km", "m", "kg", "g", "mg", "ml", "mL", "L",
                "KB", "MB", "GB", "KiB", "MiB", "GiB", "B", "°C", "°F", "℃", "℉",
            ]
            .into_iter()
            .find(|unit| {
                tail.strip_prefix(unit)
                    .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
            }) {
                key.push_str(match unit {
                    "℃" => "°C",
                    "℉" => "°F",
                    other => other,
                });
            }
        }
        *out.entry(key).or_default() += change;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: &str, response: &str) -> Audit {
        Input::new(input, false).unwrap().check(response).unwrap()
    }

    #[test]
    fn variables_are_atomic_and_multiplicity_survives_reordering() {
        assert!(!check("{name} {0} 5% %s %d -2.3", "%d 5 ％ {0} -2.3 %s {name}").differs());
        assert!(!check("2%s 1%d", "%s %d 1 2").differs());
        let result = check("{n1} {0} {0} {0} %s %s", "{0} 1 %d %s");
        assert_eq!(
            result.missing,
            [("%s".into(), 1), ("{0}".into(), 2), ("{n1}".into(), 1)]
        );
        assert_eq!(result.extra, [("%d".into(), 1), ("1".into(), 1)]);
    }

    #[test]
    fn units_percentage_and_ambiguous_punctuation_require_review() {
        let result = check("5% 2 kg 1,100", "5 2g 1.100");
        assert_eq!(
            result.missing,
            [("1,100".into(), 1), ("2kg".into(), 1), ("5%".into(), 1)]
        );
        assert_eq!(
            result.extra,
            [("1.100".into(), 1), ("2g".into(), 1), ("5".into(), 1)]
        );
        assert!(!check("5 ms 2 kg", "2kg 5ms").differs());
    }

    #[test]
    fn signs_and_temperature_symbols_retain_their_meaning() {
        for source in ["−5 °C", "－5℃", "-5\u{202f}°C"] {
            let changed = check(source, "5°C");
            assert_eq!(changed.missing, [("-5°C".to_owned(), 1)]);
            assert_eq!(changed.extra, [("5°C".to_owned(), 1)]);
            assert!(!check(source, "-5℃").differs());
        }
        assert!(check("－5℃", "＋5℃").differs());
        assert!(!check("＋5 ℉", "+5°F").differs());
        assert!(check("5℃", "5℉").differs());
        assert!(!check("5°C", "5℃").differs());
    }

    #[test]
    fn unsupported_sizes_never_report_a_match_and_output_is_bounded() {
        assert!(Input::new(&"1 ".repeat(513), false).is_none());
        assert!(
            Input::new("5", false)
                .unwrap()
                .check(&"3".repeat(33))
                .is_none()
        );
        assert!(Input::new(&"x".repeat(65537), false).is_none());
        let result = check("1 2 3 4 5", "6 7 8 9 10");
        assert!(result.more && result.missing.len() == 4 && result.extra.len() == 4);
        assert!(serde_json::to_vec(&result).unwrap().len() < 512);
    }
}
