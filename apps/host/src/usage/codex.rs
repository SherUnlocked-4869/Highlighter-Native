//! Codex rollout parser. Each file is recomputed from its full contents; the
//! returned buckets are the file's absolute contribution so a refresh can
//! replace, never add to, the previous contribution.
#![allow(dead_code)]

use super::details::{stable_id, ActivityRow, SessionBucket};
use super::scan::{ParsedFile, ParsedSource};
use super::time;
use super::types::{Bucket, Source, Totals};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_USAGE_BASELINES: usize = 32;
const FORK_REPLAY_GAP_MS: i64 = 500;
const MAX_COMPACTION_RESPONSE_IDS: usize = 20_000;
const MAX_LOG_BYTES: usize = 256 * 1024 * 1024;
const DETAIL_FILE_LIMIT: usize = 64 * 1024 * 1024;
const DETAIL_RECORD_LIMIT: usize = 8 * 1024 * 1024;
const ROW_LIMIT: usize = 12_000;
const LABEL_LIMIT: usize = 160;
const CODEX_TOOL_TYPES: [&str; 6] = [
    "function_call",
    "custom_tool_call",
    "local_shell_call",
    "web_search_call",
    "tool_search_call",
    "image_generation_call",
];

pub fn session_id(raw: &str) -> String {
    super::details::stable_id("codex-session", raw)
}

// ---------------------------------------------------------------------------
// Small JSON helpers shared by the bucket and detail scanners.
// ---------------------------------------------------------------------------

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

fn clean_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        _ => None,
    }
}

fn is_format_char(c: char) -> bool {
    let code = c as u32;
    matches!(code,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891
        | 0x08E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB
        | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

fn label(text: &str, limit: usize) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() && !is_format_char(*c))
        .collect();
    cleaned.trim().chars().take(limit).collect()
}

fn label_value(value: Option<&Value>, limit: usize) -> String {
    match value.and_then(Value::as_str) {
        Some(text) => label(text, limit),
        None => String::new(),
    }
}

fn first_truthy<'a>(values: &[Option<&'a Value>]) -> Option<&'a Value> {
    for candidate in values.iter().copied().flatten() {
        if truthy(Some(candidate)) {
            return Some(candidate);
        }
    }
    None
}

fn count_value(value: Option<&Value>) -> u64 {
    let Some(Value::Number(number)) = value else { return 0 };
    if let Some(value) = number.as_u64() {
        return if value > 0 && value <= 9_007_199_254_740_991 { value } else { 0 };
    }
    if let Some(value) = number.as_i64() {
        return if value > 0 && value <= 9_007_199_254_740_991 { value as u64 } else { 0 };
    }
    if let Some(value) = number.as_f64() {
        if value.is_finite() && value > 0.0 && value.fract() == 0.0 && value <= 9_007_199_254_740_991.0 {
            return value as u64;
        }
    }
    0
}

/// JavaScript Number(value) for the handful of JSON primitives the original
/// parser feeds into Number(). Non-numeric values become NaN.
fn js_number(value: Option<&Value>) -> f64 {
    match value {
        None | Some(Value::Null) => 0.0,
        Some(Value::Bool(flag)) => if *flag { 1.0 } else { 0.0 },
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() { 0.0 } else { trimmed.parse::<f64>().unwrap_or(f64::NAN) }
        }
        _ => f64::NAN,
    }
}

fn num_or_zero(value: Option<&Value>) -> f64 {
    let number = js_number(value);
    if number.is_finite() { number } else { 0.0 }
}

/// Parse an ISO-8601 timestamp into milliseconds since the Unix epoch. The
/// rollout timestamps are Z-suffixed or carry an explicit numeric offset; a
/// timestamp without an offset is interpreted as UTC for deterministic results.
fn parse_iso_time_ms(input: &str) -> Option<i64> {
    let text = input.trim();
    let bytes = text.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let days = time::days_from_civil(year, month, day)?;
    let mut ms = days.checked_mul(86_400_000)?;
    if bytes.len() == 10 {
        return Some(ms);
    }
    if bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ' {
        return None;
    }
    let digits = |at: usize, width: usize| -> Option<u32> {
        let slice = text.as_bytes().get(at..at + width)?;
        if !slice.iter().all(u8::is_ascii_digit) { return None; }
        std::str::from_utf8(slice).ok()?.parse().ok()
    };
    let mut i = 11usize;
    let hour = digits(i, 2)?;
    if bytes.get(i + 2) != Some(&b':') { return None; }
    let minute = digits(i + 3, 2)?;
    i += 5;
    let mut second = 0u32;
    let mut milli = 0u32;
    if bytes.get(i) == Some(&b':') {
        second = digits(i + 1, 2)?;
        i += 3;
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            let start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) { i += 1; }
            if i == start { return None; }
            let frac = &text[start..i];
            let mut padded = frac.as_bytes().iter().take(3).copied().collect::<Vec<u8>>();
            while padded.len() < 3 { padded.push(b'0'); }
            milli = std::str::from_utf8(&padded).ok()?.parse().ok()?;
        }
    }
    if hour > 24 || minute > 59 || second > 59 { return None; }
    let mut offset_minutes: i64 = 0;
    if i < bytes.len() {
        match bytes[i] {
            b'Z' | b'z' => { i += 1; }
            b'+' | b'-' => {
                let sign = if bytes[i] == b'-' { -1 } else { 1 };
                i += 1;
                let oh = digits(i, 2)?;
                i += 2;
                if bytes.get(i) == Some(&b':') { i += 1; }
                let om = digits(i, 2)?;
                i += 2;
                if oh > 23 || om > 59 { return None; }
                offset_minutes = sign * (i64::from(oh) * 60 + i64::from(om));
            }
            _ => return None,
        }
    }
    if i != bytes.len() { return None; }
    let day_ms = i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000 + i64::from(second) * 1_000 + i64::from(milli);
    ms = ms.checked_add(day_ms)?;
    ms = ms.checked_sub(offset_minutes * 60_000)?;
    Some(ms)
}

/// Detail-scan isoTime: accepts a string timestamp or an epoch number (seconds
/// below 1e11, milliseconds otherwise) in the original date range.
fn iso_time_value(value: Option<&Value>) -> Option<i64> {
    let ms = match value? {
        Value::String(text) => parse_iso_time_ms(text)?,
        Value::Number(number) => {
            let raw = number.as_f64()?;
            let scaled = if raw < 1e11 { raw * 1000.0 } else { raw };
            if !scaled.is_finite() { return None; }
            scaled as i64
        }
        _ => return None,
    };
    (ms >= 0 && ms < 253_402_300_800_000).then_some(ms)
}

fn half_hour_secs(ms: i64) -> i64 {
    let half_ms = ms.div_euclid(1_800_000) * 1_800_000;
    half_ms / 1000
}

fn to_utc_half_hour_start(timestamp: &str) -> Option<i64> {
    parse_iso_time_ms(timestamp).map(half_hour_secs)
}

fn normalize_iso_date(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 10 { return None; }
    let candidate = &bytes[..10];
    if candidate[4] != b'-' || candidate[7] != b'-' { return None; }
    if !candidate.iter().enumerate().all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit()) {
        return None;
    }
    std::str::from_utf8(candidate).ok().map(str::to_owned)
}

fn codex_session_id_from_path(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let without_compression = name
        .strip_suffix(".zstd")
        .or_else(|| name.strip_suffix(".zst"))
        .unwrap_or(name);
    let stem = without_compression.strip_suffix(".jsonl")?;
    if stem.len() < 36 || !stem.is_char_boundary(stem.len() - 36) { return None; }
    let tail = &stem[stem.len() - 36..];
    let bytes = tail.as_bytes();
    let lengths = [8usize, 4, 4, 4, 12];
    let mut at = 0usize;
    for (index, length) in lengths.into_iter().enumerate() {
        if index > 0 {
            if bytes.get(at) != Some(&b'-') { return None; }
            at += 1;
        }
        if at + length > bytes.len() { return None; }
        if !bytes[at..at + length].iter().all(u8::is_ascii_hexdigit) { return None; }
        at += length;
    }
    if at != bytes.len() { return None; }
    Some(tail.to_owned())
}

fn rollout_date_from_path(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let rest = name.strip_prefix("rollout-")?;
    if rest.len() < 11 || rest.as_bytes()[10] != b'T' { return None; }
    normalize_iso_date(&rest[..10])
}

// ---------------------------------------------------------------------------
// Codex model attribution (codex-model-attribution.js).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ModelState {
    selected: Option<String>,
    effective: Option<String>,
    turn_id: Option<String>,
    rerouted: bool,
    reroute_reason: Option<String>,
}

impl ModelState {
    fn current(&self) -> Option<String> {
        self.effective.clone().filter(|s| !s.is_empty()).or_else(|| self.selected.clone())
    }

    fn apply(&mut self, obj: &Value) {
        if obj.get("type").and_then(Value::as_str) == Some("turn_context")
            && obj.get("payload").is_some_and(Value::is_object)
        {
            let payload = obj.get("payload").unwrap();
            if let Some(selected) = clean_string(payload.get("model")) {
                self.selected = Some(selected);
            }
            self.effective = self.selected.clone().or_else(|| self.effective.clone());
            let turn_id = clean_string(payload.get("turn_id"))
                .or_else(|| clean_string(payload.get("turnId")));
            if turn_id.is_some() { self.turn_id = turn_id; }
            self.rerouted = false;
            self.reroute_reason = None;
            return;
        }
        if obj.get("type").and_then(Value::as_str) == Some("session_meta")
            && obj.get("payload").is_some_and(Value::is_object)
        {
            let payload = obj.get("payload").unwrap();
            let Some(meta_model) = clean_string(payload.get("model")) else { return };
            if self.selected.is_some() { return; }
            self.selected = Some(meta_model.clone());
            if self.effective.is_none() { self.effective = Some(meta_model); }
            return;
        }
        let Some(reroute) = extract_model_reroute(obj) else { return };
        self.selected = reroute.from_model.clone()
            .or_else(|| self.selected.clone())
            .or_else(|| self.effective.clone());
        self.effective = Some(reroute.to_model.clone());
        if let Some(turn_id) = reroute.turn_id { self.turn_id = Some(turn_id); }
        self.rerouted = true;
        self.reroute_reason = reroute.reason;
    }
}

struct ModelReroute {
    from_model: Option<String>,
    to_model: String,
    reason: Option<String>,
    turn_id: Option<String>,
}

fn normalized_event_name(value: Option<&Value>) -> String {
    match clean_string(value) {
        Some(text) => text.to_lowercase().replace('_', "/"),
        None => String::new(),
    }
}

fn extract_model_reroute(obj: &Value) -> Option<ModelReroute> {
    let payload = obj.get("payload");
    let msg = obj.get("msg");
    let payload_msg = payload.and_then(|value| value.get("msg"));
    let candidates: [(Option<&Value>, Option<&Value>); 8] = [
        (obj.get("method"), obj.get("params")),
        (obj.get("type"), obj.get("payload")),
        (payload.and_then(|value| value.get("method")), payload.and_then(|value| value.get("params"))),
        (payload.and_then(|value| value.get("type")), payload),
        (payload_msg.and_then(|value| value.get("method")), payload_msg.and_then(|value| value.get("params"))),
        (payload_msg.and_then(|value| value.get("type")), payload_msg),
        (msg.and_then(|value| value.get("method")), msg.and_then(|value| value.get("params"))),
        (msg.and_then(|value| value.get("type")), msg),
    ];
    let mut data: Option<&Value> = None;
    let mut matched = false;
    for (name, candidate_data) in candidates {
        if normalized_event_name(name) == "model/rerouted" {
            data = candidate_data;
            matched = true;
            break;
        }
    }
    if !matched { return None; }
    let empty = Value::Null;
    let data = data.unwrap_or(&empty);
    let to_model = clean_string(data.get("toModel")).or_else(|| clean_string(data.get("to_model")))?;
    let from_model = clean_string(data.get("fromModel")).or_else(|| clean_string(data.get("from_model")));
    let reason = clean_string(data.get("reason"));
    let turn_id = clean_string(data.get("turnId")).or_else(|| clean_string(data.get("turn_id")));
    Some(ModelReroute { from_model, to_model, reason, turn_id })
}

fn read_codex_service_tier(obj: &Value) -> Option<String> {
    if obj.get("type").and_then(Value::as_str) != Some("event_msg") { return None; }
    let payload = obj.get("payload")?;
    if payload.get("type").and_then(Value::as_str) != Some("thread_settings_applied") { return None; }
    let settings = payload.get("thread_settings")?;
    if !settings.is_object() { return None; }
    let tier = settings.get("service_tier").and_then(Value::as_str)?;
    if tier.trim().is_empty() { return None; }
    Some(tier.trim().to_lowercase())
}

fn is_codex_turn_end_event(obj: &Value) -> bool {
    if obj.get("type").and_then(Value::as_str) != Some("event_msg") { return false; }
    matches!(
        obj.get("payload").and_then(|p| p.get("type")).and_then(Value::as_str),
        Some("task_complete") | Some("turn_aborted")
    )
}

// ---------------------------------------------------------------------------
// Cumulative token usage state (codex-token-usage.js).
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Usage {
    input: u64,
    cached: u64,
    cache_creation: u64,
    output: u64,
    reasoning: u64,
    total: u64,
}

impl Usage {
    fn from_counts(counts: [u64; 6]) -> Self {
        Self {
            input: counts[0], cached: counts[1], cache_creation: counts[2],
            output: counts[3], reasoning: counts[4], total: counts[5],
        }
    }

    fn is_zero(&self) -> bool {
        self.input == 0 && self.cached == 0 && self.cache_creation == 0
            && self.output == 0 && self.reasoning == 0 && self.total == 0
    }
}

fn js_floor_nonnegative(value: Option<&Value>) -> Option<u64> {
    let raw = value?;
    let number = js_number(Some(raw));
    if number.is_finite() && number >= 0.0 {
        Some(number.floor() as u64)
    } else {
        None
    }
}

/// canonicalUsage: aliases cache_write_input_tokens to cache_creation_input_tokens,
/// floors numeric fields, and returns None only when no field was numeric.
fn canonical_usage(value: Option<&Value>) -> Option<Usage> {
    let obj = value?.as_object()?;
    let fields = [
        "input_tokens", "cached_input_tokens", "cache_creation_input_tokens",
        "output_tokens", "reasoning_output_tokens", "total_tokens",
    ];
    let mut counts = [0u64; 6];
    let mut saw_number = false;
    for (index, field) in fields.iter().enumerate() {
        let raw = if *field == "cache_creation_input_tokens" {
            obj.get("cache_creation_input_tokens").or_else(|| obj.get("cache_write_input_tokens"))
        } else {
            obj.get(*field)
        };
        if let Some(number) = js_floor_nonnegative(raw) {
            counts[index] = number;
            saw_number = true;
        }
    }
    saw_number.then(|| Usage::from_counts(counts))
}

fn subtract_usage(total: Usage, last: Usage) -> Option<Usage> {
    if total.input < last.input || total.cached < last.cached
        || total.cache_creation < last.cache_creation || total.output < last.output
        || total.reasoning < last.reasoning || total.total < last.total
    {
        return None;
    }
    Some(Usage {
        input: total.input - last.input,
        cached: total.cached - last.cached,
        cache_creation: total.cache_creation - last.cache_creation,
        output: total.output - last.output,
        reasoning: total.reasoning - last.reasoning,
        total: total.total - last.total,
    })
}

fn diff_usage(total: Usage, previous: Usage) -> Usage {
    Usage {
        input: total.input.saturating_sub(previous.input),
        cached: total.cached.saturating_sub(previous.cached),
        cache_creation: total.cache_creation.saturating_sub(previous.cache_creation),
        output: total.output.saturating_sub(previous.output),
        reasoning: total.reasoning.saturating_sub(previous.reasoning),
        total: total.total.saturating_sub(previous.total),
    }
}

fn totals_reset(total: Usage, previous: Usage) -> bool { total.total < previous.total }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct DeltaState {
    last_total: Option<Usage>,
    baselines: Vec<Usage>,
    saw_divergent_cumulative: bool,
    saw_interleaved: bool,
}

impl DeltaState {
    fn new() -> Self { Self::default() }

    fn find(&self, usage: &Usage) -> Option<usize> {
        self.baselines.iter().position(|baseline| baseline == usage)
    }

    fn touch_at(&mut self, index: Option<usize>, usage: Usage) {
        if let Some(index) = index {
            if index < self.baselines.len() {
                self.baselines.remove(index);
            } else if let Some(index) = self.find(&usage) {
                self.baselines.remove(index);
            }
        } else if let Some(index) = self.find(&usage) {
            self.baselines.remove(index);
        }
        self.baselines.push(usage);
        if self.baselines.len() > MAX_USAGE_BASELINES {
            self.baselines.remove(0);
        }
        self.last_total = Some(usage);
    }

    fn touch(&mut self, usage: Usage) {
        let index = self.find(&usage);
        self.touch_at(index, usage);
    }

    /// Port of consumeUsageDelta from codex-token-usage.js. last and total are
    /// already canonical; None means the field was not a usable object.
    fn consume(&mut self, last: Option<Usage>, total: Option<Usage>) -> Option<Usage> {
        let Some(total) = total else { return last };
        let active_signature = self.last_total;
        if let Some(index) = self.find(&total) {
            if active_signature.is_some() && self.baselines.get(index).copied() != active_signature {
                self.saw_interleaved = true;
            }
            self.touch_at(Some(index), total);
            return None;
        }
        if let Some(last_usage) = last {
            let expected = subtract_usage(total, last_usage);
            if let Some(expected) = expected {
                if let Some(index) = self.find(&expected) {
                    if active_signature.is_some() && self.baselines.get(index).copied() != active_signature {
                        self.saw_interleaved = true;
                    }
                    self.touch_at(Some(index), total);
                    return Some(last_usage);
                }
                if self.last_total.is_some() { self.saw_divergent_cumulative = true; }
                self.touch(total);
                return Some(last_usage);
            }
        }
        if let Some(active) = self.last_total {
            if !totals_reset(total, active) {
                let delta = diff_usage(total, active);
                if last.is_none() || delta.total <= last.unwrap().total {
                    let index = self.find(&active);
                    self.touch_at(index, total);
                    return Some(delta);
                }
                self.saw_divergent_cumulative = true;
            }
        }
        self.touch(total);
        Some(last.unwrap_or(total))
    }
}

fn normalize_usage(usage: Usage) -> Usage {
    Usage {
        input: usage.input.saturating_sub(usage.cached),
        cached: usage.cached,
        cache_creation: usage.cache_creation,
        output: usage.output,
        reasoning: usage.reasoning,
        total: usage.total,
    }
}

fn component_total(usage: Option<&Value>) -> f64 {
    let obj = usage.and_then(Value::as_object);
    let field = |name: &str| num_or_zero(obj.and_then(|map| map.get(name)));
    let cache_creation = if obj.and_then(|map| map.get("cache_creation_input_tokens")).is_some_and(|v| !v.is_null()) {
        num_or_zero(obj.and_then(|map| map.get("cache_creation_input_tokens")))
    } else {
        num_or_zero(obj.and_then(|map| map.get("cache_write_input_tokens")))
    };
    let values = [
        field("input_tokens"), field("cached_input_tokens"), cache_creation,
        field("output_tokens"), field("reasoning_output_tokens"),
    ];
    values.into_iter().map(|v| v.max(0.0)).sum()
}

fn is_codex_total_only_reset_sentinel(last: Option<&Value>, total: Option<&Value>) -> bool {
    let last_total = num_or_zero(last.and_then(|v| v.get("total_tokens")));
    let total_total = num_or_zero(total.and_then(|v| v.get("total_tokens")));
    last_total > 0.0 && total_total == 0.0 && component_total(last) == 0.0 && component_total(total) == 0.0
}

fn extract_token_count(obj: &Value) -> Option<(&Value, Option<&str>)> {
    let payload = obj.get("payload")?;
    if payload.get("type").and_then(Value::as_str) == Some("token_count") {
        let info = payload.get("info")?;
        return Some((info, obj.get("timestamp").and_then(Value::as_str)));
    }
    let msg = payload.get("msg")?;
    if msg.get("type").and_then(Value::as_str) == Some("token_count") {
        let info = msg.get("info")?;
        return Some((info, obj.get("timestamp").and_then(Value::as_str)));
    }
    None
}

struct UsageRecord {
    usage: Usage,
    timestamp: String,
    response_id: Option<String>,
}

fn extract_token_usage_record(obj: &Value) -> Option<UsageRecord> {
    if obj.get("type").and_then(Value::as_str) != Some("token_usage_record") { return None; }
    let payload = obj.get("payload")?;
    let usage_value = payload.get("usage")?;
    if !usage_value.is_object() { return None; }
    let timestamp = obj.get("timestamp").and_then(Value::as_str).filter(|s| !s.is_empty())?.to_owned();
    let usage = canonical_usage(Some(usage_value))?;
    let response_id = payload.get("response_id").and_then(Value::as_str)
        .filter(|s| !s.is_empty()).map(str::to_owned);
    Some(UsageRecord { usage, timestamp, response_id })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CompactionCandidate {
    response_id: String,
    bucket_start: i64,
    model: Option<String>,
    delta: Usage,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CompactionState {
    candidate: CompactionCandidate,
    compacted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct UsageRecordState {
    saw_token_count: bool,
    unmatched_record: bool,
    record_only: bool,
    compaction: Option<CompactionState>,
}

impl UsageRecordState {
    fn note_token_count(&mut self) {
        self.saw_token_count = true;
        self.unmatched_record = false;
        self.record_only = false;
    }

    fn note_usage_record(&mut self, candidate: Option<CompactionCandidate>) {
        if self.saw_token_count {
            self.compaction = candidate.map(|candidate| CompactionState { candidate, compacted: false });
            return;
        }
        if self.unmatched_record { self.record_only = true; }
        self.unmatched_record = true;
    }

    fn note_turn_end(&mut self) {
        if self.saw_token_count { return; }
        if self.unmatched_record { self.record_only = true; }
        self.unmatched_record = false;
    }

    fn awaits_compacted_line(&self) -> bool {
        self.compaction.as_ref().is_some_and(|state| !state.compacted)
    }

    fn note_line_after_usage_record(&mut self, is_compacted: bool) {
        if !self.awaits_compacted_line() { return; }
        if is_compacted {
            if let Some(state) = self.compaction.as_mut() { state.compacted = true; }
        } else {
            self.compaction = None;
        }
    }

    fn take_compaction_on_token_count(
        &mut self, previous_total: Option<Usage>, total_usage: Option<Usage>,
    ) -> Option<CompactionCandidate> {
        let compaction = self.compaction.take()?;
        if !compaction.compacted { return None; }
        let previous = previous_total?;
        let total = total_usage?;
        if previous != total { return None; }
        Some(compaction.candidate)
    }
}

// ---------------------------------------------------------------------------
// Bucket scanner: one whole-file pass, absolute per-file contribution.
// ---------------------------------------------------------------------------

struct BucketScanner {
    model_state: ModelState,
    model: Option<String>,
    service_tier: Option<String>,
    delta: DeltaState,
    record_state: UsageRecordState,
    record_ids: HashSet<String>,
    seen_events: HashSet<String>,
    session_key: String,
    rollout_date: Option<String>,
    current_date: Option<String>,
    is_forked: bool,
    replay_prefix_active: bool,
    prev_forked_token_ms: Option<i64>,
    buckets: BTreeMap<(i64, String), Totals>,
    partial: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct BucketCheckpoint {
    model_state: ModelState,
    model: Option<String>,
    service_tier: Option<String>,
    delta: DeltaState,
    record_state: UsageRecordState,
    record_ids: Vec<String>,
    seen_events: Vec<String>,
    session_key: String,
    rollout_date: Option<String>,
    current_date: Option<String>,
    is_forked: bool,
    replay_prefix_active: bool,
    prev_forked_token_ms: Option<i64>,
    partial: bool,
}

impl BucketScanner {
    fn new(session_key: String, rollout_date: Option<String>) -> Self {
        Self {
            model_state: ModelState::default(),
            model: None,
            service_tier: None,
            delta: DeltaState::new(),
            record_state: UsageRecordState::default(),
            record_ids: HashSet::new(),
            seen_events: HashSet::new(),
            session_key,
            rollout_date,
            current_date: None,
            is_forked: false,
            replay_prefix_active: true,
            prev_forked_token_ms: None,
            buckets: BTreeMap::new(),
            partial: false,
        }
    }

    fn checkpoint(&self) -> BucketCheckpoint {
        BucketCheckpoint {
            model_state: self.model_state.clone(),
            model: self.model.clone(),
            service_tier: self.service_tier.clone(),
            delta: self.delta.clone(),
            record_state: self.record_state.clone(),
            record_ids: self.record_ids.iter().cloned().collect(),
            seen_events: self.seen_events.iter().cloned().collect(),
            session_key: self.session_key.clone(),
            rollout_date: self.rollout_date.clone(),
            current_date: self.current_date.clone(),
            is_forked: self.is_forked,
            replay_prefix_active: self.replay_prefix_active,
            prev_forked_token_ms: self.prev_forked_token_ms,
            partial: self.partial,
        }
    }

    fn from_checkpoint(state: BucketCheckpoint, buckets: BTreeMap<(i64, String), Totals>) -> Self {
        Self {
            model_state: state.model_state,
            model: state.model,
            service_tier: state.service_tier,
            delta: state.delta,
            record_state: state.record_state,
            record_ids: state.record_ids.into_iter().collect(),
            seen_events: state.seen_events.into_iter().collect(),
            session_key: state.session_key,
            rollout_date: state.rollout_date,
            current_date: state.current_date,
            is_forked: state.is_forked,
            replay_prefix_active: state.replay_prefix_active,
            prev_forked_token_ms: state.prev_forked_token_ms,
            buckets,
            partial: state.partial,
        }
    }

    fn add_usage(&mut self, model: &str, hour_start: i64, usage: &Usage) {
        let model = normalize_model(model);
        let totals = self.buckets.entry((hour_start, model)).or_default();
        totals.input_tokens = totals.input_tokens.saturating_add(usage.input);
        totals.cached_input_tokens = totals.cached_input_tokens.saturating_add(usage.cached);
        totals.cache_creation_input_tokens = totals.cache_creation_input_tokens.saturating_add(usage.cache_creation);
        totals.output_tokens = totals.output_tokens.saturating_add(usage.output);
        totals.reasoning_output_tokens = totals.reasoning_output_tokens.saturating_add(usage.reasoning);
        totals.total_tokens = totals.total_tokens.saturating_add(usage.total);
        totals.billable_total_tokens = totals.billable_total_tokens.saturating_add(usage.total);
        totals.conversation_count = totals.conversation_count.saturating_add(1);
    }

    fn build_compaction_event(&self, record: &UsageRecord) -> Option<CompactionCandidate> {
        let response_id = record.response_id.clone()?;
        let delta = normalize_usage(record.usage);
        if delta.is_zero() { return None; }
        let bucket_start = to_utc_half_hour_start(&record.timestamp)?;
        Some(CompactionCandidate { response_id, bucket_start, model: self.model.clone(), delta })
    }

    fn add_compaction_event(&mut self, candidate: CompactionCandidate) {
        if self.record_ids.len() >= MAX_COMPACTION_RESPONSE_IDS && !self.record_ids.contains(&candidate.response_id) {
            self.partial = true;
            return;
        }
        if !self.record_ids.insert(candidate.response_id.clone()) { return; }
        let model = candidate.model.unwrap_or_else(|| "unknown".to_owned());
        self.add_usage(&model, candidate.bucket_start, &candidate.delta);
    }

    /// A physical line that could not be parsed as JSON. The original top-of-
    /// record compaction check decides a pending candidate for complete lines.
    fn on_malformed_line(&mut self, terminated: bool) {
        if self.record_state.awaits_compacted_line() && terminated {
            self.record_state.note_line_after_usage_record(false);
        }
    }

    fn ingest(&mut self, obj: &Value) {
        if self.record_state.awaits_compacted_line() {
            let is_compacted = obj.get("type").and_then(Value::as_str) == Some("compacted");
            self.record_state.note_line_after_usage_record(is_compacted);
            if is_compacted { return; }
        }

        self.model_state.apply(obj);
        if let Some(current) = self.model_state.current() { self.model = Some(current); }

        if let Some(tier) = read_codex_service_tier(obj) {
            self.service_tier = Some(tier);
            return;
        }

        let line_type = obj.get("type").and_then(Value::as_str);
        if (line_type == Some("turn_context") || line_type == Some("session_meta"))
            && obj.get("payload").is_some_and(Value::is_object)
        {
            let payload = obj.get("payload").unwrap();
            if line_type == Some("session_meta") {
                if let Some(value) = payload.get("forked_from_id").and_then(Value::as_str) {
                    self.is_forked = !value.trim().is_empty();
                }
            }
            if line_type == Some("turn_context") {
                if let Some(value) = payload.get("current_date").and_then(Value::as_str) {
                    self.current_date = normalize_iso_date(value);
                }
            }
            return;
        }

        if let Some(record) = extract_token_usage_record(obj) {
            let candidate = self.build_compaction_event(&record);
            self.record_state.note_usage_record(candidate);
            return;
        }
        if is_codex_turn_end_event(obj) {
            self.record_state.note_turn_end();
            return;
        }

        let Some((info, timestamp)) = extract_token_count(obj) else { return };
        if !info.is_object() { return; }
        let total_raw = info.get("total_token_usage");
        let previous_total = self.delta.last_total;
        let canonical_total = canonical_usage(total_raw);
        self.record_state.note_token_count();
        let compaction = self.record_state.take_compaction_on_token_count(previous_total, canonical_total);
        if let Some(candidate) = compaction { self.add_compaction_event(candidate); }

        let Some(timestamp) = timestamp else { return };
        let last_raw = info.get("last_token_usage");
        let last_usage = canonical_usage(last_raw);
        let total_usage = canonical_usage(total_raw);
        let raw_delta = self.delta.consume(last_usage, total_usage);
        let sentinel = is_codex_total_only_reset_sentinel(last_raw, total_raw);
        let delta = if sentinel { None } else { raw_delta.map(normalize_usage) };
        let Some(delta) = delta else { return };
        if delta.is_zero() { return; }

        let mut forked_replay_skip = false;
        if self.is_forked && self.replay_prefix_active {
            match parse_iso_time_ms(timestamp) {
                None => self.replay_prefix_active = false,
                Some(token_ms) => {
                    if self.prev_forked_token_ms.is_some_and(|previous| token_ms < previous) {
                        self.replay_prefix_active = false;
                    } else {
                        if self.prev_forked_token_ms.is_some_and(|previous| token_ms - previous >= FORK_REPLAY_GAP_MS) {
                            self.replay_prefix_active = false;
                        }
                        forked_replay_skip = self.replay_prefix_active
                            && self.prev_forked_token_ms.is_some_and(|previous| token_ms - previous < FORK_REPLAY_GAP_MS);
                        self.prev_forked_token_ms = Some(token_ms);
                    }
                }
            }
        }
        if forked_replay_skip || is_forked_replay_token(self.is_forked, self.rollout_date.as_deref(), self.current_date.as_deref()) {
            return;
        }

        let Some(hour_start) = to_utc_half_hour_start(timestamp) else { return };
        let dedup_key = format!("{}:{}", self.session_key, timestamp);
        if !self.seen_events.insert(dedup_key) { return; }

        let model = self.model.clone().unwrap_or_else(|| "unknown".to_owned());
        self.add_usage(&model, hour_start, &delta);
    }

    fn finish(self) -> Vec<Bucket> {
        self.buckets.into_iter().map(|((hour_start, model), totals)| Bucket {
            source: Source::Codex,
            model,
            hour_start,
            totals,
            usage_precision: None,
        }).collect()
    }
}

fn normalize_model(model: &str) -> String {
    let trimmed = model.trim();
    if trimmed.is_empty() { "unknown".to_owned() } else { trimmed.to_owned() }
}

fn is_forked_replay_token(is_forked: bool, rollout_date: Option<&str>, current_date: Option<&str>) -> bool {
    match (is_forked, rollout_date, current_date) {
        (true, Some(rollout_date), Some(current_date)) => current_date < rollout_date,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Detail scanner (usage-detail-scan.js Codex branch).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct DetailContext {
    session: String,
    project: String,
    project_name: String,
    title: String,
    model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DetailBucketAccum {
    session: String,
    title: String,
    project: String,
    project_name: String,
    model: String,
    hour_start: i64,
    first_ms: i64,
    last_ms: i64,
    active_seconds: f64,
    totals: Totals,
    times: Vec<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DetailCallAccum {
    session: String,
    project: String,
    project_name: String,
    model: String,
    hour_start: i64,
    kind: String,
    name: String,
    calls: u64,
    last_ms: i64,
}

struct DetailScanner {
    context: DetailContext,
    model_state: ModelState,
    seen_header: bool,
    cumulative: Option<[u64; 6]>,
    fork_cutoff_ms: Option<i64>,
    session_titles: HashMap<String, String>,
    buckets: Vec<DetailBucketAccum>,
    bucket_index: HashMap<(String, String, String, i64), usize>,
    calls: Vec<DetailCallAccum>,
    call_index: HashMap<(String, String, String, i64, String, String), usize>,
    call_ids: HashSet<(String, String, String, String)>,
    records: usize,
    partial: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct DetailCheckpoint {
    context: DetailContext,
    model_state: ModelState,
    seen_header: bool,
    cumulative: Option<[u64; 6]>,
    fork_cutoff_ms: Option<i64>,
    session_titles: HashMap<String, String>,
    buckets: Vec<DetailBucketAccum>,
    calls: Vec<DetailCallAccum>,
    call_ids: HashSet<(String, String, String, String)>,
    records: usize,
    partial: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Checkpoint {
    bucket: BucketCheckpoint,
    detail: DetailCheckpoint,
    line_number: usize,
    partial: bool,
}

impl DetailScanner {
    fn new(fallback_session: String) -> Self {
        Self {
            context: DetailContext {
                session: fallback_session,
                project: String::new(),
                project_name: String::new(),
                title: String::new(),
                model: "unknown".to_owned(),
            },
            model_state: ModelState::default(),
            seen_header: false,
            cumulative: None,
            fork_cutoff_ms: None,
            session_titles: HashMap::new(),
            buckets: Vec::new(),
            bucket_index: HashMap::new(),
            calls: Vec::new(),
            call_index: HashMap::new(),
            call_ids: HashSet::new(),
            records: 0,
            partial: false,
        }
    }

    fn checkpoint(&self) -> DetailCheckpoint {
        DetailCheckpoint {
            context: self.context.clone(),
            model_state: self.model_state.clone(),
            seen_header: self.seen_header,
            cumulative: self.cumulative,
            fork_cutoff_ms: self.fork_cutoff_ms,
            session_titles: self.session_titles.clone(),
            buckets: self.buckets.iter().map(|row| DetailBucketAccum {
                session: row.session.clone(),
                title: row.title.clone(),
                project: row.project.clone(),
                project_name: row.project_name.clone(),
                model: row.model.clone(),
                hour_start: row.hour_start,
                first_ms: row.first_ms,
                last_ms: row.last_ms,
                active_seconds: row.active_seconds,
                totals: row.totals,
                times: row.times.clone(),
            }).collect(),
            calls: self.calls.iter().map(|row| DetailCallAccum {
                session: row.session.clone(),
                project: row.project.clone(),
                project_name: row.project_name.clone(),
                model: row.model.clone(),
                hour_start: row.hour_start,
                kind: row.kind.clone(),
                name: row.name.clone(),
                calls: row.calls,
                last_ms: row.last_ms,
            }).collect(),
            call_ids: self.call_ids.clone(),
            records: self.records,
            partial: self.partial,
        }
    }

    fn from_checkpoint(state: DetailCheckpoint) -> Self {
        let mut bucket_index = HashMap::new();
        for (index, row) in state.buckets.iter().enumerate() {
            bucket_index.insert(
                (row.session.clone(), row.project.clone(), row.model.clone(), row.hour_start),
                index,
            );
        }
        let mut call_index = HashMap::new();
        for (index, row) in state.calls.iter().enumerate() {
            call_index.insert(
                (
                    row.session.clone(), row.project.clone(), row.model.clone(),
                    row.hour_start, row.kind.clone(), row.name.clone(),
                ),
                index,
            );
        }
        Self {
            context: state.context,
            model_state: state.model_state,
            seen_header: state.seen_header,
            cumulative: state.cumulative,
            fork_cutoff_ms: state.fork_cutoff_ms,
            session_titles: state.session_titles,
            buckets: state.buckets,
            bucket_index,
            calls: state.calls,
            call_index,
            call_ids: state.call_ids,
            records: state.records,
            partial: state.partial,
        }
    }

    fn remember(&mut self, context: &DetailContext) {
        if !context.title.is_empty() {
            self.session_titles.insert(context.session.clone(), context.title.clone());
        }
    }

    fn fork_allows(&self, timestamp: Option<&Value>) -> bool {
        match self.fork_cutoff_ms {
            None => true,
            Some(cutoff) => iso_time_value(timestamp).is_some_and(|ms| ms >= cutoff),
        }
    }

    fn token(&mut self, context: &DetailContext, timestamp: Option<&Value>, usage: Usage) {
        let Some(ms) = iso_time_value(timestamp) else { return };
        let total = if usage.total > 0 {
            usage.total
        } else {
            usage.input + usage.cached + usage.cache_creation + usage.output + usage.reasoning
        };
        if total == 0 { return; }
        if self.records >= ROW_LIMIT * 5 {
            self.partial = true;
            return;
        }
        self.records += 1;
        self.remember(context);
        let hour_start = half_hour_secs(ms);
        let key = (context.session.clone(), context.project.clone(), context.model.clone(), hour_start);
        if !self.bucket_index.contains_key(&key) {
            if self.buckets.len() >= ROW_LIMIT {
                self.partial = true;
                return;
            }
            let index = self.buckets.len();
            self.bucket_index.insert(key.clone(), index);
            self.buckets.push(DetailBucketAccum {
                session: context.session.clone(),
                title: context.title.clone(),
                project: context.project.clone(),
                project_name: context.project_name.clone(),
                model: context.model.clone(),
                hour_start,
                first_ms: ms,
                last_ms: ms,
                active_seconds: 0.0,
                totals: Totals::default(),
                times: Vec::new(),
            });
        }
        let Some(index) = self.bucket_index.get(&key).copied() else { return };
        let row = &mut self.buckets[index];
        row.times.push(ms);
        if ms < row.first_ms { row.first_ms = ms; }
        if ms > row.last_ms { row.last_ms = ms; }
        row.totals.conversation_count = row.totals.conversation_count.saturating_add(1);
        row.totals.total_tokens = row.totals.total_tokens.saturating_add(total);
        row.totals.billable_total_tokens = row.totals.billable_total_tokens.saturating_add(total);
        row.totals.input_tokens = row.totals.input_tokens.saturating_add(usage.input);
        row.totals.cached_input_tokens = row.totals.cached_input_tokens.saturating_add(usage.cached);
        row.totals.cache_creation_input_tokens = row.totals.cache_creation_input_tokens.saturating_add(usage.cache_creation);
        row.totals.output_tokens = row.totals.output_tokens.saturating_add(usage.output);
        row.totals.reasoning_output_tokens = row.totals.reasoning_output_tokens.saturating_add(usage.reasoning);
    }

    fn call(&mut self, context: &DetailContext, timestamp: Option<&Value>, kind: &str, name: &str, identity: &str) {
        let Some(ms) = iso_time_value(timestamp) else { return };
        if name.is_empty() { return; }
        let dedup = (context.session.clone(), kind.to_owned(), name.to_owned(), identity.to_owned());
        if self.call_ids.contains(&dedup) { return; }
        if self.call_ids.len() >= ROW_LIMIT * 5 {
            self.partial = true;
            return;
        }
        self.call_ids.insert(dedup);
        self.remember(context);
        let hour_start = half_hour_secs(ms);
        let key = (
            context.session.clone(), context.project.clone(), context.model.clone(), hour_start,
            kind.to_owned(), name.to_owned(),
        );
        if let Some(index) = self.call_index.get(&key).copied() {
            let row = &mut self.calls[index];
            row.calls = row.calls.saturating_add(1);
            if ms > row.last_ms { row.last_ms = ms; }
            return;
        }
        if self.calls.len() >= ROW_LIMIT {
            self.partial = true;
            return;
        }
        let index = self.calls.len();
        self.call_index.insert(key, index);
        self.calls.push(DetailCallAccum {
            session: context.session.clone(),
            project: context.project.clone(),
            project_name: context.project_name.clone(),
            model: context.model.clone(),
            hour_start,
            kind: kind.to_owned(),
            name: name.to_owned(),
            calls: 1,
            last_ms: ms,
        });
    }

    fn ingest(&mut self, obj: &Value, line_number: usize) {
        let line_type = obj.get("type").and_then(Value::as_str);
        let data = obj.get("payload");

        if !self.seen_header && line_type == Some("session_meta") {
            let id_value = first_truthy(&[
                data.and_then(|d| d.get("id")),
                data.and_then(|d| d.get("sessionId")),
                obj.get("id"),
            ]);
            if let Some(Value::String(id)) = id_value {
                if !id.is_empty() { self.context.session = session_id(id); }
            }
            let project = project_of(&[
                data.and_then(|d| d.get("cwd")),
                obj.get("cwd"),
                obj.get("workingDirectory"),
                data.and_then(|d| d.get("workingDirectory")),
            ]);
            self.context.project = project.0;
            self.context.project_name = project.1;
            let title_value = first_truthy(&[
                data.and_then(|d| d.get("title")),
                obj.get("title"),
            ]);
            self.context.title = label_value(title_value, LABEL_LIMIT);

            let forked = truthy(data.and_then(|d| d.get("forked_from_id")))
                || truthy(
                    data.and_then(|d| d.get("source"))
                        .and_then(|s| s.get("subagent"))
                        .and_then(|s| s.get("thread_spawn"))
                        .and_then(|s| s.get("parent_thread_id")),
                );
            if forked {
                let timestamp = first_truthy(&[
                    data.and_then(|d| d.get("timestamp")),
                    obj.get("timestamp"),
                ]);
                self.fork_cutoff_ms = iso_time_value(timestamp).filter(|ms| *ms > 0);
            }
            self.seen_header = true;
        }

        self.model_state.apply(obj);
        let current_model = self.model_state.current().unwrap_or_default();
        let labelled_model = label(&current_model, 256);
        self.context.model = if labelled_model.is_empty() { "unknown".to_owned() } else { labelled_model };

        if line_type == Some("turn_context") {
            if let Some(cwd) = data.and_then(|d| d.get("cwd")).filter(|value| truthy(Some(value))) {
                let project = project_of(&[Some(cwd)]);
                self.context.project = project.0;
                self.context.project_name = project.1;
            }
        }

        let payload_type = data.and_then(|d| d.get("type")).and_then(Value::as_str);
        if payload_type == Some("thread_name_updated") {
            let name_value = first_truthy(&[
                data.and_then(|d| d.get("thread_name")),
                data.and_then(|d| d.get("name")),
            ]);
            self.context.title = label_value(name_value, LABEL_LIMIT);
            let context = self.context.clone();
            self.remember(&context);
        }

        if payload_type == Some("token_count") {
            if let Some(info) = data.and_then(|d| d.get("info")).filter(|value| truthy(Some(value))) {
                self.on_token_count(info, obj.get("timestamp"));
            }
        }

        if line_type == Some("response_item") {
            let data_type = data.and_then(|d| d.get("type")).and_then(Value::as_str);
            if data_type.is_some_and(|kind| CODEX_TOOL_TYPES.contains(&kind)) && self.fork_allows(obj.get("timestamp")) {
                let name_value = first_truthy(&[
                    data.and_then(|d| d.get("name")),
                    data.and_then(|d| d.get("type")),
                ]);
                let name = label_value(name_value, LABEL_LIMIT);
                let identity = detail_identity(data, obj, line_number);
                let context = self.context.clone();
                self.call(&context, obj.get("timestamp"), "tool", &name, &identity);
                if let Some(payload) = data {
                    for skill in file_skills(&name, payload) {
                        self.call(&context, obj.get("timestamp"), "skill", &skill, &identity);
                    }
                }
            }
        }
    }

    fn on_token_count(&mut self, info: &Value, timestamp: Option<&Value>) {
        let next = info.get("total_token_usage");
        let last = info.get("last_token_usage");
        let next_truthy = truthy(next);
        let usage_value = if truthy(last) { last } else { next };
        let mut usage = None;

        if next_truthy {
            let next_counts = usage_counts(next);
            if let Some(cumulative) = self.cumulative {
                if (0..5).all(|index| next_counts[index] >= cumulative[index]) {
                    let mut diff = [0u64; 6];
                    for index in 0..6 { diff[index] = next_counts[index].saturating_sub(cumulative[index]); }
                    usage = Some(Usage::from_counts(diff));
                }
            }
            self.cumulative = Some(next_counts);
        }
        if usage.is_none() && truthy(usage_value) {
            usage = Some(Usage::from_counts(usage_counts(usage_value)));
        }
        if let Some(mut usage) = usage {
            if self.fork_allows(timestamp) {
                usage.input = usage.input.saturating_sub(usage.cached);
                let context = self.context.clone();
                self.token(&context, timestamp, usage);
            }
        }
    }

    fn finish(mut self) -> (Vec<SessionBucket>, Vec<ActivityRow>) {
        let mut order: Vec<usize> = (0..self.buckets.len()).collect();
        order.sort_by_key(|index| self.buckets[*index].first_ms);
        let mut previous_by_session: HashMap<String, i64> = HashMap::new();
        for index in &order {
            let row = &mut self.buckets[*index];
            let mut previous = previous_by_session.get(&row.session).copied().unwrap_or(0);
            let mut times = row.times.clone();
            times.sort_unstable();
            let mut active = 0.0f64;
            for time in times {
                let gap = (time - previous) as f64 / 1000.0;
                if gap > 0.0 && gap < 300.0 { active += gap; }
                previous = previous.max(time);
            }
            previous_by_session.insert(row.session.clone(), previous);
            row.active_seconds = active;
        }
        let mut sessions = Vec::with_capacity(self.buckets.len());
        for index in order {
            let row = &self.buckets[index];
            let title = self.session_titles.get(&row.session).cloned()
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| row.title.clone());
            sessions.push(SessionBucket {
                source: Source::Codex,
                session: row.session.clone(),
                title,
                project: row.project.clone(),
                project_name: row.project_name.clone(),
                model: row.model.clone(),
                hour_start: row.hour_start,
                first_at: row.first_ms.div_euclid(1000),
                last_at: row.last_ms.div_euclid(1000),
                active_seconds: row.active_seconds,
                totals: row.totals,
            });
        }
        let activities = self.calls.iter().map(|row| ActivityRow {
            source: Source::Codex,
            session: row.session.clone(),
            project: row.project.clone(),
            project_name: row.project_name.clone(),
            model: row.model.clone(),
            hour_start: row.hour_start,
            kind: row.kind.clone(),
            name: row.name.clone(),
            calls: row.calls,
            last_at: row.last_ms.div_euclid(1000),
        }).collect();
        (sessions, activities)
    }
}

fn usage_counts(value: Option<&Value>) -> [u64; 6] {
    [
        count_value(value.and_then(|v| v.get("input_tokens"))),
        count_value(value.and_then(|v| v.get("cached_input_tokens"))),
        count_value(value.and_then(|v| v.get("cache_creation_input_tokens"))),
        count_value(value.and_then(|v| v.get("output_tokens"))),
        count_value(value.and_then(|v| v.get("reasoning_output_tokens"))),
        count_value(value.and_then(|v| v.get("total_tokens"))),
    ]
}

fn detail_identity(data: Option<&Value>, obj: &Value, line_number: usize) -> String {
    if let Some(value) = first_truthy(&[
        data.and_then(|d| d.get("call_id")),
        data.and_then(|d| d.get("id")),
        obj.get("ordinal"),
    ]) {
        return value_identity(value);
    }
    format!("n:{line_number}")
}

fn value_identity(value: &Value) -> String {
    match value {
        Value::String(text) => format!("s:{text}"),
        Value::Number(number) => format!("d:{}", number.as_f64().unwrap_or(0.0)),
        Value::Bool(flag) => format!("b:{flag}"),
        _ => format!("j:{value}"),
    }
}

fn project_of(values: &[Option<&Value>]) -> (String, String) {
    for value in values.iter().copied().flatten() {
        if let Some(text) = value.as_str() {
            if text.trim().is_empty() { continue; }
            let normalized = text.trim().replace('\\', "/");
            let normalized = normalized.trim_end_matches('/').to_owned();
            let name = normalized.rsplit('/').next().map(|s| label(s, 120)).unwrap_or_default();
            if name.is_empty() { return (String::new(), String::new()); }
            return (stable_id("project", &normalized.to_lowercase()), name);
        }
    }
    (String::new(), String::new())
}

// ---------------------------------------------------------------------------
// fileSkills: a dependency-free port of the original SKILL.md path extractor.
// ---------------------------------------------------------------------------

fn simple_tool_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn allowed_skill_tool(name: &str) -> bool {
    matches!(name, "exec" | "exec_command" | "shell" | "shell_command" | "local_shell_call" | "read" | "read_file" | "view")
}

fn is_skill_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '-')
}

fn skill_lookahead(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '\'' | '"' | '\u{60}' | ')' | ';'),
    }
}

/// Return capture groups of /(?:^|[/\\])([\p{L}\p{N}_.:-]+)[/\\]SKILL\.md(?=$|[\s'"\x60);])/gu
fn skill_name_at(chars: &[char], start: usize) -> Option<String> {
    let mut end = start;
    while end < chars.len() && is_skill_name_char(chars[end]) { end += 1; }
    if end == start || end >= chars.len() || (chars[end] != '/' && chars[end] != '\\') {
        return None;
    }
    let after_sep = end + 1;
    let marker: String = chars[after_sep..].iter().take(8).collect();
    if marker == "SKILL.md" && skill_lookahead(chars.get(after_sep + 8).copied()) {
        Some(chars[start..end].iter().collect())
    } else {
        None
    }
}

fn find_skill_paths(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    if !chars.is_empty() && chars[0] != '/' && chars[0] != '\\' {
        if let Some(name) = skill_name_at(&chars, 0) { out.push(name); }
    }
    for index in 0..chars.len() {
        if chars[index] == '/' || chars[index] == '\\' {
            if let Some(name) = skill_name_at(&chars, index + 1) { out.push(name); }
        }
    }
    out
}

fn parse_args(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        Value::Object(_) => value.cloned(),
        _ => None,
    }
}

fn command_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => Some(items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    }
}

fn command_prefix_ok(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    let mut rest = lower.trim_start();
    if rest.starts_with("pwsh") || rest.starts_with("powershell") {
        let word_len = if rest.starts_with("powershell") { 10 } else { 4 };
        let after_word = &rest[word_len..];
        let after_word = after_word.strip_prefix(".exe").unwrap_or(after_word);
        let after_word = after_word.trim_start();
        let Some(after_flag) = after_word.strip_prefix('-') else { return false };
        let lower_flag = after_flag.to_ascii_lowercase();
        let flag_len = if lower_flag.starts_with("command") {
            7
        } else if lower_flag.starts_with('c') {
            1
        } else {
            return false;
        };
        rest = after_flag[flag_len..].trim_start();
        rest = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\'')).unwrap_or(rest);
    }
    for command in ["get-content", "cat", "type", "gc", "head", "tail", "sed", "bat"] {
        if let Some(after) = rest.strip_prefix(command) {
            if after.is_empty() || after.chars().next().is_some_and(|c| !c.is_alphanumeric() && c != '_') {
                return true;
            }
        }
    }
    false
}

fn file_skills(tool: &str, payload: &Value) -> Vec<String> {
    let name = simple_tool_name(tool);
    if !allowed_skill_tool(name) { return Vec::new(); }
    let args = parse_args(payload.get("arguments"));
    let args_value = args.as_ref();
    let mut skills: Vec<String> = Vec::new();
    let mut add = |skill: String| {
        if !skills.iter().any(|existing| existing == &skill) { skills.push(skill); }
    };

    if matches!(name, "read" | "read_file" | "view") {
        if let Some(args) = args_value {
            for field in ["path", "file_path", "filePath"] {
                let Some(value) = args.get(field).and_then(Value::as_str) else { continue };
                if value.contains('*') || value.contains('?') { continue; }
                if !(value.ends_with("/SKILL.md") || value.ends_with("\\SKILL.md")) { continue; }
                let matches = find_skill_paths(value);
                if let Some(skill) = matches.last() { add(skill.clone()); }
            }
        }
    }

    let command_values = [
        args_value.and_then(|a| a.get("cmd")),
        args_value.and_then(|a| a.get("command")),
        payload.get("action").and_then(|action| action.get("command")),
        payload.get("input"),
    ];
    for value in command_values.into_iter().flatten() {
        let Some(text) = command_text(value) else { continue };
        if !text.contains("SKILL.md") || text.contains("*** Begin Patch") { continue; }
        for segment in text.split(|c| matches!(c, ';' | '\r' | '\n' | '|' | '&')) {
            if segment.contains('>') || segment.contains('*') || segment.contains('?') { continue; }
            if !command_prefix_ok(segment) { continue; }
            for skill in find_skill_paths(segment) { add(skill); }
        }
    }
    skills
}

// ---------------------------------------------------------------------------
// Public entry points.
// ---------------------------------------------------------------------------

fn is_compressed(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")
}

fn read_log_bytes(path: &Path) -> Result<Vec<u8>, String> {
    if is_compressed(path) {
        let file = fs::File::open(path).map_err(|error| format!("无法读取 Codex 会话文件: {error}"))?;
        let mut decoder = zstd::stream::read::Decoder::new(std::io::BufReader::new(file))
            .map_err(|error| format!("无法解压 Codex 会话文件: {error}"))?;
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).map_err(|error| format!("无法解压 Codex 会话文件: {error}"))?;
        Ok(out)
    } else {
        fs::read(path).map_err(|error| format!("无法读取 Codex 会话文件: {error}"))
    }
}

fn scan_lines(
    bytes: &[u8],
    mut line_number: usize,
    partial: &mut bool,
    bucket: &mut BucketScanner,
    detail: &mut DetailScanner,
) -> usize {
    let mut start = 0usize;
    while start < bytes.len() {
        let end = match bytes[start..].iter().position(|byte| *byte == b'\n') {
            Some(offset) => start + offset,
            None => bytes.len(),
        };
        let terminated = end < bytes.len();
        line_number += 1;
        let mut content = &bytes[start..end];
        if terminated && content.last() == Some(&b'\r') { content = &content[..content.len() - 1]; }
        start = if terminated { end + 1 } else { bytes.len() };

        if content.is_empty() { continue; }
        if content.iter().all(u8::is_ascii_whitespace) {
            bucket.on_malformed_line(terminated);
            continue;
        }
        if content.len() > DETAIL_RECORD_LIMIT { *partial = true; }
        match serde_json::from_slice::<Value>(content) {
            Ok(value) => {
                bucket.ingest(&value);
                detail.ingest(&value, line_number);
            }
            Err(_) => {
                *partial = true;
                bucket.on_malformed_line(terminated);
            }
        }
    }
    line_number
}

fn checkpoint(
    bucket: &BucketScanner,
    detail: &DetailScanner,
    line_number: usize,
    partial: bool,
) -> Checkpoint {
    Checkpoint {
        bucket: bucket.checkpoint(),
        detail: detail.checkpoint(),
        line_number,
        partial,
    }
}

pub(crate) fn parse_for_scan(path: &Path) -> Result<ParsedSource, String> {
    let meta = fs::metadata(path).map_err(|error| format!("无法读取 Codex 会话文件: {error}"))?;
    if !meta.is_file() { return Err("Codex 会话文件不是普通文件".to_owned()); }
    if !is_compressed(path) && meta.len() > MAX_LOG_BYTES as u64 {
        return Ok(ParsedSource {
            parsed: ParsedFile { partial: true, ..Default::default() },
            state: None,
            offset: None,
        });
    }
    let bytes = read_log_bytes(path)?;
    if bytes.len() > MAX_LOG_BYTES {
        return Ok(ParsedSource {
            parsed: ParsedFile { partial: true, ..Default::default() },
            state: None,
            offset: None,
        });
    }
    let mut partial = bytes.len() > DETAIL_FILE_LIMIT;
    let path_text = path.to_string_lossy().into_owned();
    let session_key = codex_session_id_from_path(&path_text).unwrap_or_else(|| path_text.clone());
    let rollout_date = rollout_date_from_path(&path_text);
    let mut bucket = BucketScanner::new(session_key, rollout_date);
    let mut detail = DetailScanner::new(session_id(&path_text));
    let line_number = scan_lines(&bytes, 0, &mut partial, &mut bucket, &mut detail);
    partial |= bucket.partial || detail.partial;
    let eligible = !is_compressed(path) && bytes.last() == Some(&b'\n');
    let state = eligible
        .then(|| serde_json::to_value(checkpoint(&bucket, &detail, line_number, partial)).ok())
        .flatten();
    let offset = eligible.then_some(bytes.len() as u64);
    let buckets = bucket.finish();
    let (sessions, activities) = detail.finish();
    Ok(ParsedSource {
        parsed: ParsedFile { buckets, sessions, activities, partial },
        state,
        offset,
    })
}

/// Continue a plain JSONL file from the previous consumed byte offset. Returns
/// None when the tail is not a complete appended line or the checkpoint is
/// unusable, so the caller rebuilds the whole file contribution instead.
pub(crate) fn continue_file(
    path: &Path,
    offset: u64,
    state: &Value,
    previous: &ParsedFile,
) -> Option<(ParsedFile, Value, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() <= offset || meta.len() > MAX_LOG_BYTES as u64 {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if bytes.is_empty()
        || bytes.last() != Some(&b'\n')
        || offset.checked_add(bytes.len() as u64)? != meta.len()
    {
        return None;
    }
    let saved: Checkpoint = serde_json::from_value(state.clone()).ok()?;
    let mut buckets: BTreeMap<(i64, String), Totals> = BTreeMap::new();
    for bucket in &previous.buckets {
        if bucket.source == Source::Codex {
            buckets
                .entry((bucket.hour_start, bucket.model.clone()))
                .or_default()
                .add(&bucket.totals);
        }
    }
    let mut bucket = BucketScanner::from_checkpoint(saved.bucket, buckets);
    let mut detail = DetailScanner::from_checkpoint(saved.detail);
    let mut partial = saved.partial;
    let line_number = scan_lines(&bytes, saved.line_number, &mut partial, &mut bucket, &mut detail);
    partial |= bucket.partial || detail.partial;
    let new_offset = offset + bytes.len() as u64;
    let next = checkpoint(&bucket, &detail, line_number, partial);
    let state = serde_json::to_value(next).ok()?;
    let buckets = bucket.finish();
    let (sessions, activities) = detail.finish();
    Some((
        ParsedFile { buckets, sessions, activities, partial },
        state,
        new_offset,
    ))
}

pub fn parse_file(path: &Path) -> Result<ParsedFile, String> {
    parse_for_scan(path).map(|source| source.parsed)
}

pub fn read_titles(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let bytes = fs::read(path).map_err(|error| format!("无法读取 Codex 会话索引: {error}"))?;
    let mut titles = BTreeMap::new();
    let mut start = 0usize;
    while start < bytes.len() {
        let end = match bytes[start..].iter().position(|byte| *byte == b'\n') {
            Some(offset) => start + offset,
            None => bytes.len(),
        };
        let mut content = &bytes[start..end];
        if content.last() == Some(&b'\r') { content = &content[..content.len() - 1]; }
        start = if end < bytes.len() { end + 1 } else { bytes.len() };
        if content.is_empty() { continue; }
        let Ok(value) = serde_json::from_slice::<Value>(content) else { continue };
        let Some(id) = value.get("id").and_then(Value::as_str) else { continue };
        let Some(thread_name) = value.get("thread_name").and_then(Value::as_str) else { continue };
        titles.insert(session_id(id), label(thread_name, LABEL_LIMIT));
    }
    Ok(titles)
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_log(text: &str, name: &str) -> PathBuf {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "highlighter-codex-test-{}-{serial}", std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn cleanup(path: &Path) {
        let _ = fs::remove_file(path);
        if let Some(dir) = path.parent() { let _ = fs::remove_dir_all(dir); }
    }

    fn json_line(value: Value) -> String { format!("{value}\n") }

    fn meta(id: &str, cwd: &str) -> Value {
        json!({"timestamp":"2026-03-14T01:15:00.000Z","type":"session_meta","payload":{"id":id,"cwd":cwd}})
    }

    fn context(model: &str, date: &str) -> Value {
        json!({"timestamp":"2026-03-14T01:15:01.000Z","type":"turn_context","payload":{"model":model,"current_date":date}})
    }

    fn token_count(
        timestamp: &str, input: u64, cached: u64, output: u64, reasoning: u64, total: u64,
        last: Option<(u64, u64, u64, u64, u64)>,
    ) -> Value {
        let last_values = last.unwrap_or((input, cached, output, reasoning, total));
        json!({
            "timestamp": timestamp,
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "total_token_usage": {
                        "input_tokens": input, "cached_input_tokens": cached,
                        "cache_creation_input_tokens": 0, "output_tokens": output,
                        "reasoning_output_tokens": reasoning, "total_tokens": total
                    },
                    "last_token_usage": {
                        "input_tokens": last_values.0, "cached_input_tokens": last_values.1,
                        "cache_creation_input_tokens": 0, "output_tokens": last_values.2,
                        "reasoning_output_tokens": last_values.3, "total_tokens": last_values.4
                    }
                }
            }
        })
    }

    #[test]
    fn codex_fixture_recomputes_golden_buckets_and_is_idempotent() {
        let mut text1 = String::new();
        text1.push_str(&json_line(meta("00000000-0000-4000-8000-000000000001", "C:\\fixtures\\codex-project")));
        text1.push_str(&json_line(context("gpt-5.4-codex", "2026-03-14")));
        text1.push_str(&json_line(token_count(
            "2026-03-14T01:15:10.000Z", 12000, 8000, 300, 100, 12300,
            Some((12000, 8000, 300, 100, 12300)),
        )));
        text1.push_str(&json_line(token_count(
            "2026-03-14T01:15:40.000Z", 16000, 9000, 550, 150, 16550,
            Some((4000, 1000, 250, 50, 4250)),
        )));
        text1.push_str(&json_line(json!({"timestamp":"2026-03-14T01:15:45.000Z","type":"event_msg","payload":{"type":"task_complete"}})));

        let mut text2 = String::new();
        text2.push_str(&json_line(meta("00000000-0000-4000-8000-000000000002", "C:\\fixtures\\codex-project")));
        text2.push_str(&json_line(context("gpt-5.2", "2026-03-14")));
        text2.push_str(&json_line(token_count(
            "2026-03-14T02:05:10.000Z", 5000, 2000, 400, 0, 5400,
            Some((5000, 2000, 400, 0, 5400)),
        )));
        text2.push_str("{\"timestamp\":\"2026-03-14T02:06:00.000Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":7000\n");
        text2.push_str("{not-json}\n");

        let mut text3 = String::new();
        text3.push_str(&json_line(meta("00000000-0000-4000-8000-000000000003", "C:\\fixtures\\codex-project")));
        text3.push_str(&json_line(context("gpt-5.4-mini", "2026-03-15")));
        text3.push_str(&json_line(token_count(
            "2026-03-15T23:50:10.000Z", 6000, 3000, 200, 50, 6200,
            Some((6000, 3000, 200, 50, 6200)),
        )));
        text3.push_str(&json_line(token_count(
            "2026-03-16T00:10:00.000Z", 8000, 4000, 300, 50, 8300,
            Some((2000, 1000, 100, 0, 2100)),
        )));

        let p1 = temp_log(&text1, "rollout-2026-03-14T01-15-00-00000000-0000-4000-8000-000000000001.jsonl");
        let p2 = temp_log(&text2, "rollout-2026-03-14T02-05-00-00000000-0000-4000-8000-000000000002.jsonl");
        let p3 = temp_log(&text3, "rollout-2026-03-15T23-50-00-00000000-0000-4000-8000-000000000003.jsonl");
        let h_0100 = to_utc_half_hour_start("2026-03-14T01:00:00.000Z").unwrap();
        let h_0200 = to_utc_half_hour_start("2026-03-14T02:00:00.000Z").unwrap();
        let h_2330 = to_utc_half_hour_start("2026-03-15T23:30:00.000Z").unwrap();
        let h_0000 = to_utc_half_hour_start("2026-03-16T00:00:00.000Z").unwrap();

        let first = parse_file(&p1).unwrap();
        assert_eq!(first.buckets.len(), 1);
        assert_eq!(first.buckets[0].model, "gpt-5.4-codex");
        assert_eq!(first.buckets[0].hour_start, h_0100);
        assert_eq!(first.buckets[0].totals.input_tokens, 7000);
        assert_eq!(first.buckets[0].totals.cached_input_tokens, 9000);
        assert_eq!(first.buckets[0].totals.output_tokens, 550);
        assert_eq!(first.buckets[0].totals.reasoning_output_tokens, 150);
        assert_eq!(first.buckets[0].totals.total_tokens, 16550);
        assert_eq!(first.buckets[0].totals.billable_total_tokens, 16550);
        assert_eq!(first.buckets[0].totals.conversation_count, 2);
        assert_eq!(first.buckets[0].usage_precision, None);

        let second = parse_file(&p2).unwrap();
        assert!(second.partial, "malformed lines make the detail pass partial");
        assert_eq!(second.buckets.len(), 1);
        assert_eq!(second.buckets[0].model, "gpt-5.2");
        assert_eq!(second.buckets[0].hour_start, h_0200);
        assert_eq!(second.buckets[0].totals.total_tokens, 5400);
        assert_eq!(second.buckets[0].totals.conversation_count, 1);

        let third = parse_file(&p3).unwrap();
        assert_eq!(third.buckets.len(), 2);
        let early = third.buckets.iter().find(|b| b.hour_start == h_2330).unwrap();
        let late = third.buckets.iter().find(|b| b.hour_start == h_0000).unwrap();
        assert_eq!((early.model.as_str(), early.totals.input_tokens, early.totals.total_tokens, early.totals.conversation_count), ("gpt-5.4-mini", 3000, 6200, 1));
        assert_eq!((late.model.as_str(), late.totals.input_tokens, late.totals.total_tokens, late.totals.conversation_count), ("gpt-5.4-mini", 1000, 2100, 1));

        let mut all: Vec<(String, i64, u64, u64)> = Vec::new();
        for parsed in [&first, &second, &third] {
            for bucket in &parsed.buckets {
                all.push((bucket.model.clone(), bucket.hour_start, bucket.totals.total_tokens, bucket.totals.conversation_count));
            }
        }
        all.sort();
        assert_eq!(all, vec![
            ("gpt-5.2".to_owned(), h_0200, 5400, 1),
            ("gpt-5.4-codex".to_owned(), h_0100, 16550, 2),
            ("gpt-5.4-mini".to_owned(), h_2330, 6200, 1),
            ("gpt-5.4-mini".to_owned(), h_0000, 2100, 1),
        ]);
        assert_eq!(all.iter().map(|row| row.2).sum::<u64>(), 30250);
        assert_eq!(all.iter().map(|row| row.3).sum::<u64>(), 5);

        let again = parse_file(&p1).unwrap();
        assert_eq!(again.buckets, first.buckets);
        cleanup(&p1);
        cleanup(&p2);
        cleanup(&p3);
    }

    #[test]
    fn half_line_is_ignored_until_completed_then_counted_once() {
        let mut text = String::new();
        text.push_str(&json_line(meta("11111111-1111-4111-8111-111111111111", "C:\\work")));
        text.push_str(&json_line(context("m", "2026-03-14")));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:01:00.000Z", 100, 20, 30, 0, 130,
            Some((100, 20, 30, 0, 130)),
        )));
        let full_second = token_count(
            "2026-03-14T01:02:00.000Z", 200, 40, 60, 0, 260,
            Some((100, 20, 30, 0, 130)),
        );
        let second_text = full_second.to_string();
        let cut = second_text.len() / 2;
        text.push_str(&second_text[..cut]);

        let path = temp_log(&text, "rollout-2026-03-14T01-00-00-11111111-1111-4111-8111-111111111111.jsonl");
        let incomplete = parse_file(&path).unwrap();
        assert!(incomplete.partial);
        assert_eq!(incomplete.buckets.len(), 1);
        assert_eq!(incomplete.buckets[0].totals.total_tokens, 130);
        assert_eq!(incomplete.buckets[0].totals.conversation_count, 1);

        let mut completed = text[..text.len() - cut].to_owned();
        completed.push_str(&second_text);
        completed.push('\n');
        fs::write(&path, completed).unwrap();
        let full = parse_file(&path).unwrap();
        assert_eq!(full.buckets.len(), 1);
        assert_eq!(full.buckets[0].totals.total_tokens, 260);
        assert_eq!(full.buckets[0].totals.conversation_count, 2);
        cleanup(&path);
    }

    #[test]
    fn model_switch_dedup_and_compaction_follow_codex_rules() {
        let mut text = String::new();
        text.push_str(&json_line(meta("22222222-2222-4222-8222-222222222222", "C:\\work")));
        text.push_str(&json_line(context("model-a", "2026-03-14")));
        let first = token_count("2026-03-14T01:01:00.000Z", 100, 0, 10, 0, 110, Some((100, 0, 10, 0, 110)));
        text.push_str(&json_line(first.clone()));
        text.push_str(&json_line(first));
        text.push_str(&json_line(context("model-b", "2026-03-14")));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:02:00.000Z", 300, 0, 20, 0, 320,
            Some((200, 0, 10, 0, 210)),
        )));
        text.push_str(&json_line(json!({
            "timestamp":"2026-03-14T01:03:00.000Z", "type":"token_usage_record",
            "payload":{"response_id":"resp-1","usage":{"input_tokens":30,"cached_input_tokens":0,
                "cache_creation_input_tokens":0,"output_tokens":7,"reasoning_output_tokens":0,"total_tokens":37}}
        })));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:03:00.100Z","type":"compacted","payload":{}})));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:03:01.000Z", 300, 0, 20, 0, 320,
            Some((0, 0, 0, 0, 0)),
        )));
        let path = temp_log(&text, "rollout-2026-03-14T01-00-00-22222222-2222-4222-8222-222222222222.jsonl");
        let parsed = parse_file(&path).unwrap();
        let hour = to_utc_half_hour_start("2026-03-14T01:00:00.000Z").unwrap();
        let a = parsed.buckets.iter().find(|b| b.model == "model-a" && b.hour_start == hour).unwrap();
        let b = parsed.buckets.iter().find(|b| b.model == "model-b" && b.hour_start == hour).unwrap();
        assert_eq!((a.totals.total_tokens, a.totals.conversation_count), (110, 1));
        // 210 from the model-b token_count plus 37 from the compaction record.
        assert_eq!((b.totals.total_tokens, b.totals.conversation_count), (247, 2));
        assert_eq!(b.totals.input_tokens, 230);
        assert_eq!(b.totals.output_tokens, 17);
        cleanup(&path);
    }

    #[test]
    fn forked_rollout_skips_burst_then_counts_live_tokens_and_guards_cross_day() {
        let mut text = String::new();
        text.push_str(&json_line(json!({
            "timestamp":"2026-03-14T01:00:00.000Z","type":"session_meta",
            "payload":{"id":"33333333-3333-4333-8333-333333333333","cwd":"C:\\work","forked_from_id":"parent-1"}
        })));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:00:01.000Z","type":"turn_context","payload":{"model":"m","current_date":"2026-03-14"}})));
        text.push_str(&json_line(token_count("2026-03-14T01:00:02.000Z", 100, 0, 10, 0, 110, Some((100, 0, 10, 0, 110)))));
        text.push_str(&json_line(token_count("2026-03-14T01:00:02.100Z", 150, 0, 15, 0, 165, Some((50, 0, 5, 0, 55)))));
        text.push_str(&json_line(token_count("2026-03-14T01:00:02.150Z", 200, 0, 20, 0, 220, Some((50, 0, 5, 0, 55)))));
        text.push_str(&json_line(token_count("2026-03-14T01:00:03.000Z", 250, 0, 25, 0, 275, Some((50, 0, 5, 0, 55)))));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:00:04.000Z","type":"turn_context","payload":{"model":"m","current_date":"2026-03-13"}})));
        text.push_str(&json_line(token_count("2026-03-14T01:00:05.000Z", 300, 0, 30, 0, 330, Some((50, 0, 5, 0, 55)))));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:00:06.000Z","type":"turn_context","payload":{"model":"m","current_date":"2026-03-14"}})));
        text.push_str(&json_line(token_count("2026-03-14T01:00:07.000Z", 350, 0, 35, 0, 385, Some((50, 0, 5, 0, 55)))));
        let path = temp_log(&text, "rollout-2026-03-14T01-00-00-33333333-3333-4333-8333-333333333333.jsonl");
        let parsed = parse_file(&path).unwrap();
        assert_eq!(parsed.buckets.len(), 1);
        let budget = &parsed.buckets[0];
        assert_eq!(budget.model, "m");
        assert_eq!((budget.totals.total_tokens, budget.totals.conversation_count), (220, 3));
        cleanup(&path);
    }

    #[test]
    fn detail_scan_hashes_ids_and_counts_tools_skills_and_active_seconds() {
        let command = r#"Get-Content "C:\skills\review\SKILL.md""#;
        let arguments = serde_json::to_string(&json!({"cmd": command})).unwrap();
        let mut text = String::new();
        text.push_str(&json_line(json!({
            "timestamp":"2026-03-14T01:29:40.000Z","type":"session_meta",
            "payload":{"id":"raw-detail-id","cwd":"C:\\Work\\Demo\\","title":"Log title"}
        })));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:29:41.000Z","type":"turn_context","payload":{"model":"gpt-detail","current_date":"2026-03-14","cwd":"C:\\Work\\Demo\\"}})));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:29:40.000Z", 100, 20, 10, 1, 110,
            Some((100, 20, 10, 1, 110)),
        )));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:29:50.000Z", 200, 40, 20, 2, 220,
            Some((100, 20, 10, 1, 110)),
        )));
        let tool = json!({
            "timestamp":"2026-03-14T01:29:45.000Z","type":"response_item",
            "payload":{"type":"function_call","name":"exec_command","call_id":"call-a","arguments":arguments}
        });
        text.push_str(&json_line(tool.clone()));
        text.push_str(&json_line(tool));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:30:10.000Z", 300, 60, 30, 3, 330,
            Some((100, 20, 10, 1, 110)),
        )));
        text.push_str(&json_line(token_count(
            "2026-03-14T01:40:00.000Z", 400, 80, 40, 4, 440,
            Some((100, 20, 10, 1, 110)),
        )));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:40:01.000Z","type":"event_msg","payload":{"type":"thread_name_updated","thread_name":"Live title"}})));
        text.push_str(&json_line(json!({"timestamp":"2026-03-14T01:40:02.000Z","type":"event_msg","payload":{"type":"task_complete"}})));

        let path = temp_log(&text, "rollout-2026-03-14T01-29-00-raw-detail-id.jsonl");
        let parsed = parse_file(&path).unwrap();
        assert_eq!(parsed.sessions.len(), 2);
        let h_0100 = to_utc_half_hour_start("2026-03-14T01:00:00.000Z").unwrap();
        let h_0130 = to_utc_half_hour_start("2026-03-14T01:30:00.000Z").unwrap();
        let hashed = session_id("raw-detail-id");
        let project = stable_id("project", "c:/work/demo");
        for row in &parsed.sessions {
            assert_eq!(row.source, Source::Codex);
            assert_eq!(row.session, hashed);
            assert_eq!(row.project, project);
            assert_eq!(row.project_name, "Demo");
            assert_eq!(row.title, "Live title");
            assert_eq!(row.model, "gpt-detail");
        }
        let first = parsed.sessions.iter().find(|r| r.hour_start == h_0100).unwrap();
        let second = parsed.sessions.iter().find(|r| r.hour_start == h_0130).unwrap();
        assert_eq!((first.totals.total_tokens, first.totals.conversation_count, first.totals.input_tokens, first.totals.cached_input_tokens), (220, 2, 160, 40));
        assert_eq!((second.totals.total_tokens, second.totals.conversation_count), (220, 2));
        assert!((first.active_seconds - 10.0).abs() < 1e-9, "first active {}", first.active_seconds);
        assert!((second.active_seconds - 20.0).abs() < 1e-9, "second active {}", second.active_seconds);
        assert_eq!(first.first_at, parse_iso_time_ms("2026-03-14T01:29:40.000Z").unwrap() / 1000);
        assert_eq!(second.last_at, parse_iso_time_ms("2026-03-14T01:40:00.000Z").unwrap() / 1000);
        assert_eq!(parsed.activities.len(), 2);
        let tool_row = parsed.activities.iter().find(|row| row.kind == "tool").unwrap();
        assert_eq!((tool_row.name.as_str(), tool_row.calls, tool_row.session.as_str(), tool_row.project.as_str()), ("exec_command", 1, hashed.as_str(), project.as_str()));
        let skill_row = parsed.activities.iter().find(|row| row.kind == "skill").unwrap();
        assert_eq!((skill_row.name.as_str(), skill_row.calls), ("review", 1));
        let debug = format!("{parsed:?}");
        assert!(!debug.contains("raw-detail-id"));
        assert!(!debug.contains("C:\\Work"));
        cleanup(&path);
    }

    #[test]
    fn read_titles_maps_raw_ids_to_hashed_session_ids() {
        let dir = std::env::temp_dir().join(format!("highlighter-codex-titles-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session_index.jsonl");
        let content = [
            json!({"id":"raw-1","thread_name":"  Title \u{0007} One  "}).to_string(),
            "not-json".to_owned(),
            json!({"id":"raw-2","thread_name":"Title Two"}).to_string(),
            json!({"id":"raw-1","thread_name":"Replacement"}).to_string(),
        ].join("\n") + "\n";
        fs::write(&path, content).unwrap();
        let titles = read_titles(&path).unwrap();
        assert_eq!(titles.len(), 2);
        assert_eq!(titles.get(&session_id("raw-1")).map(String::as_str), Some("Replacement"));
        assert_eq!(titles.get(&session_id("raw-2")).map(String::as_str), Some("Title Two"));
        cleanup(&path);
    }
}
