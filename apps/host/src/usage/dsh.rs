#![allow(dead_code)]
//! Passive DeepSeek Harness session-log reader. It never modifies the source
//! log. Buckets and detail rows are absolute per-file contributions for the
//! full-file cache in scan.rs.
use super::details::{stable_id, ActivityRow, SessionBucket};
use super::scan::{ParsedFile, ParsedSource};
use super::types::{Bucket, Source, Totals};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_LOG_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 128 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;
const ROW_LIMIT: usize = 12_000;
const RECORD_LIMIT: usize = 60_000;
const MAX_SAFE_INT: u64 = 9_007_199_254_740_991;

fn label(raw: Option<&str>, limit: usize) -> String {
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

fn normalize_model(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() { return None; }
    let name = trimmed.rsplit('/').next().unwrap_or("");
    (!name.is_empty()).then(|| name.to_owned())
}

fn first_string<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    values.into_iter().flatten().find(|s| !s.is_empty())
}

fn project_of(directory: Option<&str>) -> (String, String) {
    let Some(raw) = directory.map(str::trim).filter(|s| !s.is_empty()) else {
        return (String::new(), String::new());
    };
    let mut normalized = raw.replace('\\', "/");
    while normalized.ends_with('/') { normalized.pop(); }
    let name = label(normalized.rsplit('/').next(), 120);
    if name.is_empty() { return (String::new(), String::new()); }
    (stable_id("project", &normalized.to_lowercase()), name)
}

fn normalize_epoch_ms(value: f64) -> Option<i64> {
    if !value.is_finite() || value <= 0.0 { return None; }
    // DSH detail isoTime treats values below 1e11 as seconds; normal logs carry
    // epoch milliseconds. Output fields are UTC seconds while active time keeps
    // millisecond precision internally.
    let ms = if value < 1e11 { value * 1000.0 } else { value };
    if !ms.is_finite() || ms < 0.0 || ms >= 253_402_300_800_000.0 { return None; }
    Some(ms.trunc() as i64)
}

fn half_hour(secs: i64) -> i64 { secs - secs.rem_euclid(1800) }

fn strict_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn nonnegative_u64(value: Option<&Value>) -> u64 {
    match strict_number(value) {
        Some(n) if n >= 0.0 => n.floor() as u64,
        _ => 0,
    }
}

fn safe_count(value: u64) -> u64 {
    if value > 0 && value <= MAX_SAFE_INT { value } else { 0 }
}

fn positive_safe_int(value: Option<&Value>) -> u64 {
    let Some(n) = value.and_then(Value::as_f64) else { return 0; };
    if n.is_finite() && n > 0.0 && n.fract() == 0.0 && n <= MAX_SAFE_INT as f64 {
        n as u64
    } else { 0 }
}

fn integer_seq(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && n.abs() <= MAX_SAFE_INT as f64).then(|| n as i64)
}

fn js_truthy_string(value: Option<&Value>) -> Option<String> {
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

fn dsh_usage(data: Option<&Map<String, Value>>, line: &Map<String, Value>) -> Option<Totals> {
    let usage = data.and_then(|d| d.get("usage")).or_else(|| line.get("usage"));
    let usage = usage.and_then(Value::as_object)?;
    let input = nonnegative_u64(usage.get("inputTokens"));
    let output = nonnegative_u64(usage.get("outputTokens"));
    let cached = nonnegative_u64(usage.get("cacheReadTokens"));
    let cache_write = nonnegative_u64(usage.get("cacheWriteTokens"));
    let reasoning = nonnegative_u64(usage.get("reasoningTokens"));
    if input == 0 && output == 0 && cached == 0 && cache_write == 0 && reasoning == 0 {
        return None;
    }
    let total = input.saturating_add(output).saturating_add(cached)
        .saturating_add(cache_write).saturating_add(reasoning);
    Some(Totals {
        input_tokens: input,
        cached_input_tokens: cached,
        cache_creation_input_tokens: cache_write,
        output_tokens: output,
        reasoning_output_tokens: reasoning,
        total_tokens: total,
        billable_total_tokens: total,
        conversation_count: 1,
    })
}

fn dsh_time_ms(line: &Map<String, Value>, data: Option<&Map<String, Value>>) -> Option<i64> {
    let mut chosen = None;
    let candidates = [
        line.get("time"),
        line.get("timestamp"),
        data.and_then(|d| d.get("time")),
        data.and_then(|d| d.get("timestamp")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(n) = candidate.as_f64() {
            if n.is_finite() && n != 0.0 { chosen = Some(n); break; }
        }
    }
    normalize_epoch_ms(chosen?)
}

fn dsh_top_time_ms(line: &Map<String, Value>) -> Option<i64> {
    let n = strict_number(line.get("time"))?;
    if n == 0.0 { return None; }
    normalize_epoch_ms(n)
}

fn json_arguments(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::Object(_) => value.cloned(),
        Value::String(raw) => serde_json::from_str::<Value>(raw).ok().filter(Value::is_object),
        _ => None,
    }
}

fn inherited_count(line: &Map<String, Value>) -> u64 {
    let raw = line.get("seedLength").filter(|v| !v.is_null())
        .or_else(|| line.get("inheritedEventCount").filter(|v| !v.is_null()))
        .or_else(|| line.get("fork").and_then(|f| f.get("inheritedEventCount")).filter(|v| !v.is_null()));
    positive_safe_int(raw)
}

fn is_zstd_name(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".zstd"))
}

fn read_capped(path: &Path, limit: usize) -> Result<(Vec<u8>, bool), String> {
    let file = File::open(path).map_err(|_| "DSH 会话日志无法读取".to_owned())?;
    let mut limited = file.take(limit as u64 + 1);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes).map_err(|_| "DSH 会话日志无法读取".to_owned())?;
    if bytes.len() > limit {
        bytes.truncate(limit);
        Ok((bytes, true))
    } else {
        Ok((bytes, false))
    }
}

/// zstd Decoder keeps decoding concatenated frames until EOF by default
/// (unlike single_frame()). Reading incrementally also preserves complete
/// leading frames when a trailing frame is truncated.
fn decode_multiframe(data: &[u8], limit: usize, partial: &mut bool) -> Vec<u8> {
    if data.is_empty() { return Vec::new(); }
    let mut decoder = match zstd::stream::read::Decoder::new(data) {
        Ok(d) => d,
        Err(_) => { *partial = true; return Vec::new(); }
    };
    let mut out = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        match decoder.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let room = limit.saturating_sub(out.len());
                if n > room {
                    out.extend_from_slice(&chunk[..room]);
                    *partial = true;
                    break;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(_) => { *partial = true; break; }
        }
    }
    out
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Context {
    session_id: String,
    current_title: String,
    project: String,
    project_name: String,
    model: String,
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

struct Builder {
    partial: bool,
    buckets: BTreeMap<(String, i64), Totals>,
    sessions: BTreeMap<SessionKey, SessionAcc>,
    activities: BTreeMap<ActivityKey, ActivityAcc>,
    titles: BTreeMap<String, String>,
    token_records: usize,
    token_ids: HashSet<(String, String)>,
    call_ids: HashSet<String>,
    detail_events: Vec<(String, i64, SessionKey)>,
}

impl Builder {
    fn new(partial: bool) -> Self {
        Self {
            partial, buckets: BTreeMap::new(), sessions: BTreeMap::new(), activities: BTreeMap::new(),
            titles: BTreeMap::new(), token_records: 0, token_ids: HashSet::new(),
            call_ids: HashSet::new(), detail_events: Vec::new(),
        }
    }

    fn add_bucket(&mut self, model: &str, time_ms: i64, delta: &Totals) {
        let hour = half_hour(time_ms.div_euclid(1000));
        self.buckets.entry((model.to_owned(), hour)).or_default().add(delta);
    }

    fn add_token(&mut self, ctx: &Context, time_ms: i64, source: &Totals, identity: &str) {
        if self.token_records >= RECORD_LIMIT { self.partial = true; return; }
        let dedup = (ctx.session_id.clone(), identity.to_owned());
        if !self.token_ids.insert(dedup) { return; }
        self.token_records += 1;
        let fields = [
            safe_count(source.input_tokens), safe_count(source.cached_input_tokens),
            safe_count(source.cache_creation_input_tokens), safe_count(source.output_tokens),
            safe_count(source.reasoning_output_tokens),
        ];
        let total = fields.iter().copied().fold(0u64, u64::saturating_add);
        if total == 0 { return; }
        if !ctx.current_title.is_empty() {
            self.titles.insert(ctx.session_id.clone(), ctx.current_title.clone());
        }
        let sec = time_ms.div_euclid(1000);
        let hour = half_hour(sec);
        let key = (ctx.session_id.clone(), ctx.project.clone(), ctx.model.clone(), hour);
        if !self.sessions.contains_key(&key) && self.sessions.len() >= ROW_LIMIT {
            self.partial = true;
            return;
        }
        let delta = Totals {
            input_tokens: fields[0], cached_input_tokens: fields[1],
            cache_creation_input_tokens: fields[2], output_tokens: fields[3],
            reasoning_output_tokens: fields[4], total_tokens: total,
            billable_total_tokens: total, conversation_count: 1,
        };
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
    }

    fn remember(&mut self, ctx: &Context) {
        if !ctx.current_title.is_empty() {
            self.titles.insert(ctx.session_id.clone(), ctx.current_title.clone());
        }
    }

    fn add_call(&mut self, ctx: &Context, time_ms: i64, kind: &str, name: &str, identity: &str) {
        if name.is_empty() { return; }
        let ident = stable_id("dsh-call", &format!("{}\0{}\0{}\0{}", ctx.session_id, kind, name, identity));
        if !self.call_ids.insert(ident) { return; }
        if self.call_ids.len() > ROW_LIMIT * 5 { self.partial = true; return; }
        self.remember(ctx);
        let sec = time_ms.div_euclid(1000);
        let hour = half_hour(sec);
        let key = (ctx.session_id.clone(), ctx.project.clone(), ctx.model.clone(), hour, kind.to_owned(), name.to_owned());
        let acc = self.activities.entry(key).or_insert_with(|| ActivityAcc {
            project_name: ctx.project_name.clone(), calls: 0, last_at: sec,
        });
        acc.calls = acc.calls.saturating_add(1);
        acc.last_at = acc.last_at.max(sec);
        if acc.project_name.is_empty() { acc.project_name = ctx.project_name.clone(); }
    }

    fn finish(self, partial_io: bool) -> ParsedFile {
        let partial = partial_io || self.partial;
        let mut active: BTreeMap<SessionKey, f64> = BTreeMap::new();
        let mut events = self.detail_events;
        events.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut prev: Option<(String, i64)> = None;
        for (session, time_ms, key) in &events {
            if let Some((prev_session, prev_time)) = &prev {
                if prev_session == session {
                    let gap = time_ms.saturating_sub(*prev_time);
                    if gap > 0 && gap < 300_000 {
                        *active.entry(key.clone()).or_default() += gap as f64 / 1000.0;
                    }
                }
            }
            prev = Some((session.clone(), *time_ms));
        }
        let mut sessions: Vec<SessionBucket> = self.sessions.into_iter().map(|(key, acc)| {
            let title = self.titles.get(&key.0).filter(|s| !s.is_empty()).cloned().unwrap_or(acc.title);
            let active_seconds = active.get(&key).copied().unwrap_or(0.0);
            SessionBucket {
                source: Source::Dsh,
                session: key.0,
                title,
                project: key.1,
                project_name: acc.project_name,
                model: key.2,
                hour_start: key.3,
                first_at: acc.first_ms.div_euclid(1000),
                last_at: acc.last_ms.div_euclid(1000),
                active_seconds,
                totals: acc.totals,
            }
        }).collect();
        sessions.sort_by(|a, b| a.first_at.cmp(&b.first_at).then_with(|| a.hour_start.cmp(&b.hour_start))
            .then_with(|| a.session.cmp(&b.session)).then_with(|| a.model.cmp(&b.model)));
        let activities: Vec<ActivityRow> = self.activities.into_iter().map(|(key, acc)| ActivityRow {
            source: Source::Dsh, session: key.0, project: key.1, project_name: acc.project_name,
            model: key.2, hour_start: key.3, kind: key.4, name: key.5, calls: acc.calls,
            last_at: acc.last_at,
        }).collect();
        let buckets: Vec<Bucket> = self.buckets.into_iter().map(|((model, hour_start), totals)| Bucket {
            source: Source::Dsh, model, hour_start, totals, usage_precision: None,
        }).collect();
        ParsedFile { buckets, sessions, activities, partial }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct BuilderState {
    partial: bool,
    buckets: Vec<((String, i64), Totals)>,
    sessions: Vec<(SessionKey, SessionAcc)>,
    activities: Vec<(ActivityKey, ActivityAcc)>,
    titles: BTreeMap<String, String>,
    token_records: usize,
    token_ids: Vec<(String, String)>,
    call_ids: Vec<String>,
    detail_events: Vec<(String, i64, SessionKey)>,
}

impl Builder {
    fn checkpoint(&self) -> BuilderState {
        BuilderState {
            partial: self.partial,
            buckets: self.buckets.iter().map(|(key, value)| (key.clone(), *value)).collect(),
            sessions: self.sessions.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
            activities: self.activities.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
            titles: self.titles.clone(),
            token_records: self.token_records,
            token_ids: self.token_ids.iter().cloned().collect(),
            call_ids: self.call_ids.iter().cloned().collect(),
            detail_events: self.detail_events.clone(),
        }
    }

    fn from_checkpoint(state: BuilderState) -> Self {
        Self {
            partial: state.partial,
            buckets: state.buckets.into_iter().collect(),
            sessions: state.sessions.into_iter().collect(),
            activities: state.activities.into_iter().collect(),
            titles: state.titles,
            token_records: state.token_records,
            token_ids: state.token_ids.into_iter().collect(),
            call_ids: state.call_ids.into_iter().collect(),
            detail_events: state.detail_events,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Checkpoint {
    ctx: Context,
    header_model: Option<String>,
    inherited: u64,
    waiting_for_seed: bool,
    seen_header: bool,
    lines: u64,
    last_seq: Option<i64>,
    io_partial: bool,
    builder: BuilderState,
}

struct Parser {
    ctx: Context,
    header_model: Option<String>,
    inherited: u64,
    waiting_for_seed: bool,
    seen_header: bool,
    lines: u64,
    last_seq: Option<i64>,
    io_partial: bool,
    incremental: bool,
    builder: Builder,
}

impl Parser {
    fn new(path: &Path, io_partial: bool) -> Self {
        let fallback_session = stable_id("dsh-session", &path.to_string_lossy());
        Self {
            ctx: Context {
                session_id: fallback_session,
                current_title: String::new(),
                project: String::new(),
                project_name: String::new(),
                model: "unknown".to_owned(),
            },
            header_model: None,
            inherited: 0,
            waiting_for_seed: false,
            seen_header: false,
            lines: 0,
            last_seq: None,
            io_partial,
            incremental: false,
            builder: Builder::new(false),
        }
    }

    fn from_checkpoint(state: Checkpoint) -> Self {
        Self {
            ctx: state.ctx,
            header_model: state.header_model,
            inherited: state.inherited,
            waiting_for_seed: state.waiting_for_seed,
            seen_header: state.seen_header,
            lines: state.lines,
            last_seq: state.last_seq,
            io_partial: state.io_partial,
            incremental: true,
            builder: Builder::from_checkpoint(state.builder),
        }
    }

    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            ctx: self.ctx.clone(),
            header_model: self.header_model.clone(),
            inherited: self.inherited,
            waiting_for_seed: self.waiting_for_seed,
            seen_header: self.seen_header,
            lines: self.lines,
            last_seq: self.last_seq,
            io_partial: self.io_partial,
            builder: self.builder.checkpoint(),
        }
    }

    fn finish(self) -> ParsedFile {
        self.builder.finish(self.io_partial)
    }

    fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() { return; }
        let segments = bytes.split(|b| *b == b'\n').count();
        let real = segments - usize::from(bytes.ends_with(b"\n"));
        for (index, raw_line) in bytes.split(|b| *b == b'\n').take(real).enumerate() {
            let line_number = self.lines + index as u64 + 1;
            if raw_line.is_empty() { continue; }
            if raw_line.len() > MAX_RECORD_BYTES { self.builder.partial = true; continue; }
            let Ok(text) = std::str::from_utf8(raw_line) else { self.builder.partial = true; continue; };
            let text = text.strip_prefix('\u{feff}').unwrap_or(text).trim();
            if text.is_empty() { continue; }
            let line: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(_) => { self.builder.partial = true; continue; }
            };
            let Some(obj) = line.as_object() else { self.builder.partial = true; continue; };
            let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
            if typ.is_empty() { continue; }
            if let Some(seq) = integer_seq(obj.get("seq")) {
                if self.incremental && self.last_seq.is_some_and(|last| seq <= last) {
                    continue;
                }
                self.last_seq = Some(self.last_seq.map_or(seq, |last| last.max(seq)));
            }
            let data_obj = obj.get("data").and_then(Value::as_object);

            if !self.seen_header && (typ == "session" || typ == "session/start") {
                let raw_id = first_string([
                    data_obj.and_then(|d| d.get("id")).and_then(Value::as_str),
                    data_obj.and_then(|d| d.get("sessionId")).and_then(Value::as_str),
                    obj.get("id").and_then(Value::as_str),
                ]).map(str::to_owned);
                if let Some(raw_id) = &raw_id {
                    self.ctx.session_id = stable_id("dsh-session", raw_id);
                }
                let directory = first_string([
                    data_obj.and_then(|d| d.get("cwd")).and_then(Value::as_str),
                    obj.get("cwd").and_then(Value::as_str),
                    obj.get("workingDirectory").and_then(Value::as_str),
                    data_obj.and_then(|d| d.get("workingDirectory")).and_then(Value::as_str),
                ]);
                let (project, project_name) = project_of(directory);
                self.ctx.project = project;
                self.ctx.project_name = project_name;
                let title_raw = first_string([
                    data_obj.and_then(|d| d.get("title")).and_then(Value::as_str),
                    obj.get("title").and_then(Value::as_str),
                ]);
                self.ctx.current_title = label(title_raw, 160);
                self.inherited = inherited_count(obj);
                let version_ok = obj.get("version").and_then(Value::as_f64).is_some_and(|v| v >= 2.0)
                    || obj.get("version").and_then(Value::as_str).and_then(|s| s.trim().parse::<f64>().ok()).is_some_and(|v| v >= 2.0);
                self.waiting_for_seed = version_ok && obj.get("isSeeded") == Some(&Value::Bool(true));
                self.seen_header = true;
                continue;
            }

            if self.waiting_for_seed {
                if typ == "session/end-seed" && data_obj.and_then(|d| d.get("inherited")) == Some(&Value::Bool(true)) {
                    self.waiting_for_seed = false;
                }
                continue;
            }
            let inherited_flag = data_obj.and_then(|d| d.get("inherited")) == Some(&Value::Bool(true));
            let low_seq = integer_seq(obj.get("seq")).is_some_and(|s| s < 0 || (s as u64) < self.inherited);
            if inherited_flag || low_seq { continue; }

            if typ == "request/header" {
                let model_raw = data_obj
                    .and_then(|d| d.get("header")).and_then(Value::as_object)
                    .and_then(|h| h.get("config")).and_then(Value::as_object)
                    .and_then(|c| c.get("model")).and_then(Value::as_str);
                if let Some(model) = normalize_model(model_raw) {
                    self.header_model = Some(model.clone());
                    let label_model = label(Some(&model), 256);
                    if !label_model.is_empty() { self.ctx.model = label_model; }
                }
                continue;
            }

            if typ == "session/title" {
                let title = label(data_obj.and_then(|d| d.get("title")).and_then(Value::as_str), 160);
                self.ctx.current_title = title;
                if !self.ctx.current_title.is_empty() {
                    self.builder.titles.insert(self.ctx.session_id.clone(), self.ctx.current_title.clone());
                }
                continue;
            }

            if typ == "assistant/message" || typ == "message/assistant" {
                let Some(data) = data_obj else { continue; };
                let source_model = data.get("message").and_then(Value::as_object)
                    .and_then(|m| m.get("source")).and_then(Value::as_object)
                    .and_then(|s| s.get("model")).and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let data_model = data.get("model").and_then(Value::as_str).filter(|s| !s.is_empty());
                let selected_model = source_model.or(data_model);
                let normalized = normalize_model(selected_model);
                let bucket_model = normalized.clone().or_else(|| self.header_model.clone());
                if let Some(model) = normalized {
                    let label_model = label(Some(&model), 256);
                    if !label_model.is_empty() { self.ctx.model = label_model; }
                }
                let Some(usage) = dsh_usage(Some(data), obj) else { continue; };
                let Some(time_ms) = dsh_time_ms(obj, Some(data)) else { continue; };
                if let Some(model) = bucket_model {
                    self.builder.add_bucket(&model, time_ms, &usage);
                }
                let message_id = data.get("message").and_then(Value::as_object)
                    .and_then(|m| m.get("id")).and_then(Value::as_str).filter(|s| !s.is_empty());
                let detail_id = message_id.map(str::to_owned)
                    .or_else(|| js_truthy_string(obj.get("seq")))
                    .unwrap_or_else(|| line_number.to_string());
                self.builder.add_token(&self.ctx, time_ms, &usage, &detail_id);
                continue;
            }

            if typ == "tool/call" {
                let Some(data) = data_obj else { continue; };
                let Some(time_ms) = dsh_top_time_ms(obj) else { continue; };
                let name = label(data.get("name").and_then(Value::as_str), 160);
                if name.is_empty() { continue; }
                let identity = js_truthy_string(data.get("callId"))
                    .or_else(|| js_truthy_string(data.get("toolCallId")))
                    .or_else(|| js_truthy_string(obj.get("seq")))
                    .unwrap_or_else(|| line_number.to_string());
                self.builder.add_call(&self.ctx, time_ms, "tool", &name, &identity);
                if name == "skill" {
                    let args = json_arguments(data.get("arguments"));
                    let skill_name = args.as_ref().and_then(Value::as_object)
                        .and_then(|a| a.get("name")).and_then(Value::as_str);
                    let skill_name = label(skill_name, 160);
                    if !skill_name.is_empty() {
                        self.builder.add_call(&self.ctx, time_ms, "skill", &skill_name, &identity);
                    }
                }
                continue;
            }

            if typ == "user/message" {
                let Some(data) = data_obj else { continue; };
                let Some(source) = data.get("source").and_then(Value::as_object) else { continue; };
                if source.get("kind").and_then(Value::as_str) != Some("skill-invocation") { continue; }
                let Some(time_ms) = dsh_top_time_ms(obj) else { continue; };
                let name = label(source.get("name").and_then(Value::as_str), 160);
                if name.is_empty() { continue; }
                let identity = obj.get("seq").filter(|v| !v.is_null())
                    .map(|v| match v {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_else(|| line_number.to_string());
                self.builder.add_call(&self.ctx, time_ms, "skill", &name, &identity);
            }
        }
        self.lines += real as u64;
    }
}

/// Parse one DSH session log (plain JSONL or concatenated-frame zstd) into its
/// absolute bucket/detail contribution. Seed inheritance follows the detail
/// scanner rule: seeded blocks, events marked inherited, and seq below the
/// header's inherited count are excluded from both buckets and details.
pub(crate) fn parse_for_scan(path: &Path) -> Result<ParsedSource, String> {
    let (raw, io_partial) = read_capped(path, MAX_LOG_BYTES)?;
    let zstd = is_zstd_name(path);
    let mut decoded_partial = io_partial;
    let bytes = if zstd {
        decode_multiframe(&raw, MAX_TEXT_BYTES, &mut decoded_partial)
    } else {
        raw
    };
    let mut parser = Parser::new(path, decoded_partial);
    parser.feed(&bytes);
    let eligible = !zstd && !decoded_partial && !bytes.is_empty() && bytes.last() == Some(&b'\n');
    let state = eligible
        .then(|| serde_json::to_value(parser.checkpoint()).ok())
        .flatten();
    let offset = eligible.then_some(bytes.len() as u64);
    let parsed = parser.finish();
    Ok(ParsedSource { parsed, state, offset })
}

/// Continue a plain DSH JSONL log after the previously consumed prefix. The
/// sequence cursor skips repeated seq records; None falls back to a full parse.
pub(crate) fn continue_file(path: &Path, offset: u64, state: &Value) -> Option<(ParsedFile, Value, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() <= offset || meta.len() > MAX_LOG_BYTES as u64 {
        return None;
    }
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    if tail.is_empty()
        || tail.last() != Some(&b'\n')
        || offset.checked_add(tail.len() as u64)? != meta.len()
    {
        return None;
    }
    let saved: Checkpoint = serde_json::from_value(state.clone()).ok()?;
    let mut parser = Parser::from_checkpoint(saved);
    parser.feed(&tail);
    let new_offset = offset + tail.len() as u64;
    let next = serde_json::to_value(parser.checkpoint()).ok()?;
    let parsed = parser.finish();
    Some((parsed, next, new_offset))
}

pub fn parse_file(path: &Path) -> Result<ParsedFile, String> {
    parse_for_scan(path).map(|source| source.parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("hl-dsh-test-{}-{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn temp_cleanup(path: &Path) {
        if let Some(parent) = path.parent() { let _ = fs::remove_dir_all(parent); }
    }

    fn line(value: Value) -> String { serde_json::to_string(&value).unwrap() + "\n" }

    #[test]
    fn zstd_multiframe_and_cross_hour_active_time() {
        let path = temp_file("session.v4.jsonl.zstd");
        let t1 = 1_773_458_940_000i64; // 2026-03-14T03:29:00Z
        let t2 = 1_773_459_060_000i64; // 2026-03-14T03:31:00Z
        let rows = vec![
            line(serde_json::json!({"type":"session","version":4,"id":"s-zstd","cwd":"F:/Work/Demo","isSeeded":false})),
            line(serde_json::json!({"type":"request/header","seq":1,"time":t1-1000,"data":{"header":{"config":{"model":"vendor/deepseek-v4.1-flash"}}}})),
            line(serde_json::json!({"type":"assistant/message","seq":2,"time":t1,"data":{"message":{"id":"m1","source":{"model":"deepseek-v4.1-flash"}},"usage":{"inputTokens":100,"outputTokens":20,"cacheReadTokens":30,"cacheWriteTokens":40,"reasoningTokens":50}}})),
            line(serde_json::json!({"type":"session/title","seq":3,"time":t1,"data":{"title":"Demo"}})),
            line(serde_json::json!({"type":"assistant/message","seq":4,"time":t2,"data":{"usage":{"inputTokens":1,"outputTokens":2,"cacheReadTokens":3,"cacheWriteTokens":4,"reasoningTokens":5}}})),
            line(serde_json::json!({"type":"tool/call","seq":5,"time":t2,"data":{"name":"read","callId":"c1"}})),
            line(serde_json::json!({"type":"tool/call","seq":6,"time":t2,"data":{"name":"read","callId":"c1"}})),
            line(serde_json::json!({"type":"user/message","seq":7,"time":t1+1000,"data":{"source":{"kind":"skill-invocation","name":"review"}}})),
        ];
        let mut compressed = Vec::new();
        for row in &rows {
            let frame = zstd::stream::encode_all(row.as_bytes(), 3).unwrap();
            compressed.extend_from_slice(&frame);
        }
        fs::write(&path, compressed).unwrap();
        let parsed = parse_file(&path).unwrap();
        assert!(!parsed.partial);
        assert_eq!(parsed.buckets.len(), 2);
        let first = parsed.buckets.iter().find(|b| b.hour_start == 1_773_457_200).unwrap();
        assert_eq!(first.source, Source::Dsh);
        assert_eq!(first.model, "deepseek-v4.1-flash");
        assert_eq!(first.totals.input_tokens, 100);
        assert_eq!(first.totals.cached_input_tokens, 30);
        assert_eq!(first.totals.cache_creation_input_tokens, 40);
        assert_eq!(first.totals.output_tokens, 20);
        assert_eq!(first.totals.reasoning_output_tokens, 50);
        assert_eq!(first.totals.total_tokens, 240);
        assert_eq!(first.totals.billable_total_tokens, 240);
        assert_eq!(first.totals.conversation_count, 1);
        let second = parsed.buckets.iter().find(|b| b.hour_start == 1_773_459_000).unwrap();
        assert_eq!(second.totals.input_tokens, 1);
        assert_eq!(second.totals.total_tokens, 15);
        assert_eq!(parsed.sessions.len(), 2);
        assert_eq!(parsed.sessions[0].active_seconds, 0.0);
        assert_eq!(parsed.sessions[1].active_seconds, 120.0);
        assert_eq!(parsed.sessions[0].title, "Demo");
        assert_eq!(parsed.sessions[0].project_name, "Demo");
        assert_eq!(parsed.activities.iter().filter(|a| a.kind == "tool").count(), 1);
        assert_eq!(parsed.activities.iter().find(|a| a.kind == "tool").unwrap().calls, 1);
        assert_eq!(parsed.activities.iter().find(|a| a.kind == "skill").unwrap().name, "review");
        temp_cleanup(&path);
    }

    #[test]
    fn plain_seeded_inheritance_is_excluded() {
        let path = temp_file("session.v2.jsonl");
        let base = 1_773_457_200_000i64;
        let rows = vec![
            line(serde_json::json!({"type":"session","version":2,"id":"s-seed","cwd":"C:\\Work\\Seed","isSeeded":true,"seedLength":3})),
            line(serde_json::json!({"type":"tool/call","seq":1,"time":base,"data":{"name":"inherited_tool","callId":"x0"}})),
            line(serde_json::json!({"type":"assistant/message","seq":2,"time":base,"data":{"model":"vendor/parent-model","usage":{"inputTokens":999,"outputTokens":1}}})),
            line(serde_json::json!({"type":"session/end-seed","seq":3,"time":base+1,"data":{"inherited":true}})),
            line(serde_json::json!({"type":"assistant/message","seq":1,"time":base+2,"data":{"model":"vendor/too-low","usage":{"inputTokens":888,"outputTokens":1}}})),
            line(serde_json::json!({"type":"assistant/message","seq":4,"time":base+3,"data":{"inherited":true,"usage":{"inputTokens":777,"outputTokens":1}}})),
            line(serde_json::json!({"type":"assistant/message","seq":5,"time":base+4,"data":{"message":{"id":"ok"},"model":"vendor/current-model","usage":{"inputTokens":11,"outputTokens":2,"cacheReadTokens":3,"cacheWriteTokens":4,"reasoningTokens":5}}})),
            line(serde_json::json!({"type":"tool/call","seq":6,"time":base+4,"data":{"name":"read","callId":"oktool"}})),
        ];
        fs::write(&path, rows.concat()).unwrap();
        let parsed = parse_file(&path).unwrap();
        assert!(!parsed.partial);
        assert_eq!(parsed.buckets.len(), 1);
        assert_eq!(parsed.buckets[0].model, "current-model");
        assert_eq!(parsed.buckets[0].totals.input_tokens, 11);
        assert_eq!(parsed.buckets[0].totals.total_tokens, 25);
        assert_eq!(parsed.buckets[0].totals.conversation_count, 1);
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].totals.total_tokens, 25);
        assert_eq!(parsed.sessions[0].project_name, "Seed");
        assert_eq!(parsed.activities.len(), 1);
        assert_eq!(parsed.activities[0].name, "read");
        temp_cleanup(&path);
    }

    #[test]
    fn malformed_line_marks_partial_and_valid_records_survive() {
        let path = temp_file("session.v4.jsonl");
        let base = 1_773_457_800_000i64;
        let text = [
            line(serde_json::json!({"type":"session","version":4,"id":"s-part","isSeeded":false})),
            line(serde_json::json!({"type":"assistant/message","seq":1,"time":base,"data":{"model":"m","usage":{"inputTokens":7,"outputTokens":3}}})),
            "{\"type\":\"assistant/message\",\"seq\":2,\"time\":".to_owned() + &base.to_string() + ",\"data\":{\"model\":\"m\",\"usage\":{\"inputTokens\":999}}\n",
            line(serde_json::json!({"type":"assistant/message","seq":3,"time":base+1,"data":{"model":"m","usage":{"inputTokens":5,"outputTokens":1}}})),
        ].concat();
        fs::write(&path, text).unwrap();
        let parsed = parse_file(&path).unwrap();
        assert!(parsed.partial);
        assert_eq!(parsed.buckets.len(), 1);
        assert_eq!(parsed.buckets[0].totals.input_tokens, 12);
        assert_eq!(parsed.buckets[0].totals.output_tokens, 4);
        assert_eq!(parsed.buckets[0].totals.conversation_count, 2);
        temp_cleanup(&path);
    }
}
