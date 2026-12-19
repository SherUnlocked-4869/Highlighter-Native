//! DSH and OpenCode share half-hour detail rows. Keep source-specific
//! deduplication, timestamp coercion and limits in their respective parsers.
use super::details::{ActivityRow, SessionBucket, stable_id};
use super::types::{Source, Totals};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const ROW_LIMIT: usize = 12_000;
pub(super) const RECORD_LIMIT: usize = 60_000;
pub(super) const MAX_SAFE_INT: u64 = 9_007_199_254_740_991;

pub(super) fn label(raw: Option<&str>, limit: usize) -> String {
    let mut out = String::new();
    for ch in raw.unwrap_or("").chars() {
        if ch.is_control() || is_format_char(ch) { continue; }
        out.push(ch);
    }
    out.trim().chars().take(limit).collect()
}

fn is_format_char(ch: char) -> bool {
    matches!(ch as u32,
        0x00ad | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x08e2 |
        0x180e | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 |
        0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb)
}

pub(super) fn project_of(directory: Option<&str>) -> (String, String) {
    let Some(raw) = directory.map(str::trim).filter(|s| !s.is_empty()) else {
        return (String::new(), String::new());
    };
    let mut normalized = raw.replace('\\', "/");
    while normalized.ends_with('/') { normalized.pop(); }
    let name = label(normalized.rsplit('/').next(), 120);
    if name.is_empty() { return (String::new(), String::new()); }
    (stable_id("project", &normalized.to_lowercase()), name)
}

pub(super) fn half_hour(secs: i64) -> i64 { secs - secs.rem_euclid(1800) }

pub(super) fn positive_safe_int(value: Option<&Value>) -> u64 {
    let Some(n) = value.and_then(Value::as_f64) else { return 0; };
    if n.is_finite() && n > 0.0 && n.fract() == 0.0 && n <= MAX_SAFE_INT as f64 {
        n as u64
    } else { 0 }
}

pub(super) fn js_truthy_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::Bool(b) => b.then(|| "true".to_owned()),
        Value::Number(n) => {
            let v = n.as_f64()?;
            if v == 0.0 { None } else { Some(n.to_string()) }
        }
        Value::String(s) => (!s.is_empty()).then(|| s.clone()),
        other => Some(other.to_string()),
    }
}

/// One non-empty assistant message. Cache reads, writes and reasoning
/// count separately for these sources.
pub(super) fn message_tokens(fields: [u64; 5]) -> Option<Totals> {
    let total = fields.into_iter().fold(0u64, u64::saturating_add);
    let [input_tokens, cached_input_tokens, cache_creation_input_tokens, output_tokens, reasoning_output_tokens] = fields;
    (total > 0).then_some(Totals {
        input_tokens, cached_input_tokens, cache_creation_input_tokens, output_tokens,
        reasoning_output_tokens, total_tokens: total, billable_total_tokens: total,
        conversation_count: 1,
    })
}

// The existing DSH checkpoint represents maps with tuple keys as arrays of
// pairs. Borrow entries on write instead of cloning the entire checkpoint.
pub(super) mod pairs {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(
        map: &BTreeMap<K, V>, serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map)
    }

    pub fn deserialize<'de, K: Ord + Deserialize<'de>, V: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<K, V>, D::Error> {
        Ok(Vec::<(K, V)>::deserialize(deserializer)?.into_iter().collect())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Context {
    pub(super) session_id: String,
    pub(super) current_title: String,
    pub(super) project: String,
    pub(super) project_name: String,
    pub(super) model: String,
}

type SessionKey = (String, String, String, i64);
type ActivityKey = (String, String, String, i64, String, String);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SessionAcc {
    title: String,
    project_name: String,
    first_ms: i64,
    last_ms: i64,
    totals: Totals,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ActivityAcc {
    project_name: String,
    calls: u64,
    last_at: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct DetailRows {
    #[serde(with = "pairs")]
    sessions: BTreeMap<SessionKey, SessionAcc>,
    #[serde(with = "pairs")]
    activities: BTreeMap<ActivityKey, ActivityAcc>,
    titles: BTreeMap<String, String>,
    detail_events: Vec<(String, i64, SessionKey)>,
}

impl DetailRows {
    pub(super) fn remember(&mut self, ctx: &Context) {
        if !ctx.current_title.is_empty() {
            self.titles.insert(ctx.session_id.clone(), ctx.current_title.clone());
        }
    }

    /// Returns false when a new row would exceed the cap.
    pub(super) fn token(&mut self, ctx: &Context, time_ms: i64, delta: Totals) -> bool {
        self.remember(ctx);
        let hour = half_hour(time_ms.div_euclid(1000));
        let key = (ctx.session_id.clone(), ctx.project.clone(), ctx.model.clone(), hour);
        if self.sessions.len() >= ROW_LIMIT && !self.sessions.contains_key(&key) {
            return false;
        }
        let acc = self.sessions.entry(key.clone()).or_insert_with(|| SessionAcc {
            title: ctx.current_title.clone(), project_name: ctx.project_name.clone(),
            first_ms: time_ms, last_ms: time_ms, totals: Totals::default(),
        });
        acc.totals.add(&delta);
        acc.first_ms = acc.first_ms.min(time_ms);
        acc.last_ms = acc.last_ms.max(time_ms);
        if acc.title.is_empty() { acc.title = ctx.current_title.clone(); }
        if acc.project_name.is_empty() { acc.project_name = ctx.project_name.clone(); }
        self.detail_events.push((ctx.session_id.clone(), time_ms, key));
        true
    }

    pub(super) fn call(&mut self, ctx: &Context, time_ms: i64, kind: &str, name: String) {
        self.remember(ctx);
        let sec = time_ms.div_euclid(1000);
        let hour = half_hour(sec);
        let key = (ctx.session_id.clone(), ctx.project.clone(), ctx.model.clone(), hour, kind.to_owned(), name);
        let acc = self.activities.entry(key).or_insert_with(|| ActivityAcc {
            project_name: ctx.project_name.clone(), calls: 0, last_at: sec,
        });
        acc.calls = acc.calls.saturating_add(1);
        acc.last_at = acc.last_at.max(sec);
        if acc.project_name.is_empty() { acc.project_name = ctx.project_name.clone(); }
    }

    pub(super) fn finish(self, source: Source) -> (Vec<SessionBucket>, Vec<ActivityRow>) {
        let mut active: BTreeMap<SessionKey, f64> = BTreeMap::new();
        let mut events = self.detail_events;
        events.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for pair in events.windows(2) {
            let (session, time_ms, key) = &pair[1];
            let gap = time_ms.saturating_sub(pair[0].1);
            if &pair[0].0 == session && gap > 0 && gap < 300_000 {
                *active.entry(key.clone()).or_default() += gap as f64 / 1000.0;
            }
        }
        let mut sessions: Vec<SessionBucket> = self.sessions.into_iter().map(|(key, acc)| {
            let title = self.titles.get(&key.0).filter(|s| !s.is_empty()).cloned().unwrap_or(acc.title);
            let active_seconds = active.get(&key).copied().unwrap_or(0.0);
            SessionBucket {
                source, session: key.0, title, project: key.1,
                project_name: acc.project_name, model: key.2, hour_start: key.3,
                first_at: acc.first_ms.div_euclid(1000), last_at: acc.last_ms.div_euclid(1000),
                active_seconds, totals: acc.totals,
            }
        }).collect();
        sessions.sort_by(|a, b| a.first_at.cmp(&b.first_at).then_with(|| a.hour_start.cmp(&b.hour_start))
            .then_with(|| a.session.cmp(&b.session)).then_with(|| a.model.cmp(&b.model)));
        let activities: Vec<ActivityRow> = self.activities.into_iter().map(|(key, acc)| ActivityRow {
            source, session: key.0, project: key.1, project_name: acc.project_name,
            model: key.2, hour_start: key.3, kind: key.4, name: key.5, calls: acc.calls,
            last_at: acc.last_at,
        }).collect();
        (sessions, activities)
    }
}
