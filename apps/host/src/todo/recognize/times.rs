//! One index per checked notice, shared by all proposed fields. Store byte
//! ranges into trimmed, non-empty checked lines, never another source copy.
use super::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

static DATES: LazyLock<Regex> = LazyLock::new(|| Regex::new(CALENDAR_DAY).unwrap());
static ZONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:^|[^a-zA-Z])(?i-u:UTC|GMT|[ECMP][SD]T|CEST|CET|EEST|EET|JST|KST|HKT|IST|BST|AEST|AEDT)(?:$|[^a-zA-Z])",
        r"|[0-9][ \t]*[Zz](?:$|[^a-zA-Z])|[时時][区區]|北京[时時][间間]",
        r"|[0-9][ \t]*[+−][0-9]{2}:?[0-9]{2}",
        r"|[0-9][ \t]*-(?:0[0-9]|1[0-4]):?[0-9]{2}",
    ))
    .unwrap()
});

// Reuse the same conservative exclusion for local outage suggestions and for
// matching a model's proposed minute. Never resolve an ambiguous abbreviation
// using this computer's clock. Spaces around a dash distinguish a local range.
pub(super) fn zoned(text: &str) -> bool {
    ZONE.is_match(text)
}

static RELATIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(OFFSET.as_str().trim_start_matches('^')).unwrap());

#[derive(Debug)]
pub struct TimeHit {
    /// Zero-based position among the non-empty lines actually sent.
    pub line: usize,
    pub span: Range<usize>,
    pub date_only: bool,
}

#[derive(Debug)]
pub struct TimeEvidence {
    pub at: i64,
    // (draft id, availability vs deadline) -> (minute, date-only answer)
    fields: HashMap<(u64, bool), (i64, bool)>,
    minutes: HashMap<i64, Vec<TimeHit>>,
    dates: HashMap<i64, Vec<TimeHit>>,
}

impl TimeEvidence {
    pub(crate) fn new(
        checked: &str,
        at: i64,
        tasks: &[Task],
        date_only: &HashSet<(u64, bool)>,
    ) -> Self {
        let mut proof = Self {
            at,
            fields: HashMap::new(),
            minutes: HashMap::new(),
            dates: HashMap::new(),
        };
        for t in tasks {
            for (start, minute) in [(true, t.start), (false, t.due)] {
                if let Some(minute) = minute {
                    let key = (t.id, start);
                    proof.fields.insert(key, (minute, date_only.contains(&key)));
                }
            }
        }
        if !proof.fields.is_empty() {
            for (line, text) in checked
                .split('\n')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                proof.scan(line, text);
            }
        }
        proof
    }

    pub fn remove(&mut self, id: u64, start: bool) {
        self.fields.remove(&(id, start));
    }

    /// A matching value is not proof of the intended action. A bare date
    /// may explain the day, but it can never substantiate the proposed clock.
    pub fn matches(&self, t: &Task, start: bool) -> Option<(bool, &[TimeHit])> {
        let &(minute, date_only) = self.fields.get(&(t.id, start))?;
        if (if start { t.start } else { t.due }) != Some(minute) {
            return None;
        }
        let hits = if date_only {
            None
        } else {
            self.minutes.get(&minute)
        }
        .or_else(|| self.dates.get(&day(minute)));
        Some((date_only, hits.map_or(&[], Vec::as_slice)))
    }

    fn scan(&mut self, line: usize, text: &str) {
        if zoned(text) {
            return;
        }
        let today = day(self.at);
        let preceded_by_digit = |i| text[..i].ends_with(|c: char| c.is_ascii_digit());
        for m in DATES.find_iter(text) {
            if preceded_by_digit(m.start()) {
                continue;
            }
            let Some(date) = calendar(m.as_str(), today) else {
                continue;
            };
            let suffix = text[m.end()..].trim_start();
            let suffix = suffix.strip_prefix('T').unwrap_or(suffix);
            let Some((first, rest)) = clock(suffix) else {
                // Never reduce a malformed time, relative offset or partial
                // numeric timestamp to a credible-looking date.
                if !CLOCK.is_match(suffix)
                    && !suffix.starts_with(|c: char| c.is_ascii_digit())
                    && !suffix.starts_with([':', '：', '+', '-', '/'])
                {
                    self.dates.entry(date).or_default().push(TimeHit {
                        line,
                        span: m.range(),
                        date_only: true,
                    });
                }
                continue;
            };
            let end = text[..text.len() - rest.len()].trim_end().len();
            self.minutes
                .entry(date * DAY + first)
                .or_default()
                .push(TimeHit {
                    line,
                    span: m.start()..end,
                    date_only: false,
                });
            // Only a later clock with no date can inherit the same day.
            // "Today 23:00 to 01:00" must not invent a next-day match.
            let rest = rest.strip_prefix('整').unwrap_or(rest).trim_start();
            if let Some(tail) = rest.strip_prefix(['至', '到', '–', '—', '-', '~', '～'])
                && let Some((second, rest)) = clock(tail.trim_start())
                && second > first
            {
                let end = text[..text.len() - rest.len()].trim_end().len();
                self.minutes
                    .entry(date * DAY + second)
                    .or_default()
                    .push(TimeHit {
                        line,
                        span: m.start()..end,
                        date_only: false,
                    });
            }
        }
        for m in RELATIVE.captures_iter(text) {
            let part = m.get(0).unwrap();
            if preceded_by_digit(part.start()) {
                continue;
            }
            if let Some(minute) = offset_time(&m, self.at) {
                self.minutes.entry(minute).or_default().push(TimeHit {
                    line,
                    span: part.range(),
                    date_only: false,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::parse_time;

    fn at(text: &str) -> i64 {
        parse_time(text, false).unwrap().unwrap()
    }

    #[test]
    fn checked_offsets_are_utf8_and_duplicate_times_are_not_attributed_to_one_line() {
        let t = Task {
            id: 1,
            due: Some(at("2032-02-29 12:00")),
            ..Default::default()
        };
        let line = "📝 预计明日12点整恢复";
        let source =
            format!("通知\n\n {line} \n2032-02-29 12:00\n明日 12:00 CST\n明日 12:00+08:00");
        let mut proof = TimeEvidence::new(
            &source,
            at("2032-02-28 16:00"),
            &[t.clone()],
            &HashSet::new(),
        );
        let (_, hits) = proof.matches(&t, false).unwrap();
        assert_eq!(hits.iter().map(|x| x.line).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(&line[hits[0].span.clone()], "明日12点");
        proof.remove(1, false);
        assert!(proof.matches(&t, false).is_none());
    }

    #[test]
    fn ranges_can_share_one_day_but_cannot_invent_an_overnight_end() {
        let t = Task {
            id: 1,
            due: Some(at("2032-03-01 01:00")),
            start: Some(at("2032-02-29 19:00")),
            ..Default::default()
        };
        let text = "明天16:00 至 19:00\n明天 23:00 至 01:00\n3小时后";
        let proof = TimeEvidence::new(text, at("2032-02-28 16:00"), &[t.clone()], &HashSet::new());
        assert!(proof.matches(&t, false).unwrap().1.is_empty());
        assert_eq!(proof.matches(&t, true).unwrap().1.len(), 1);
        assert_eq!(proof.minutes[&at("2032-02-28 19:00")][0].line, 2);
    }

    #[test]
    fn named_zones_do_not_become_local_matches_and_an_evening_range_is_not_an_offset() {
        for zone in ["PDT", "JST", "CET", "CST", "Z", "-08:00", "+0800"] {
            assert!(zoned(&format!("明日 12:00 {zone}")));
        }
        let t = Task {
            id: 4,
            due: Some(at("2032-02-28 18:00")),
            ..Default::default()
        };
        let proof = TimeEvidence::new(
            "今日 17:00-18:00 停服",
            at("2032-02-28 16:00"),
            &[t.clone()],
            &HashSet::new(),
        );
        assert_eq!(proof.matches(&t, false).unwrap().1.len(), 1);
    }
}
