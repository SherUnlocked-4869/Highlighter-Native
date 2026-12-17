#![allow(dead_code)]
//! Read-only OpenCode SQLite reader. It produces the absolute per-DB bucket and
//! detail contribution used by the full-file cache. No raw ids/paths leave this
//! module; only stable hashes and the user-visible project basename are kept.
use super::details::{stable_id, ActivityRow, SessionBucket};
use super::scan::ParsedFile;
use super::types::{Bucket, Source, Totals};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

const MAX_DETAIL_DATA_BYTES: usize = 8 * 1024 * 1024;
const DETAIL_SQL_LIMIT: usize = 25_000;
const DETAIL_BYTE_LIMIT: usize = 32 * 1024 * 1024;
const ROW_LIMIT: usize = 12_000;
const RECORD_LIMIT: usize = 60_000;
const MAX_SAFE_INT: u64 = 9_007_199_254_740_991;

#[derive(Clone, Default)]
struct RawRow {
    id: Option<String>,
    session_id: Option<String>,
    time_created: Option<i64>,
    time_updated: Option<i64>,
    kind: Option<String>,
    message_id: Option<String>,
    data: Option<String>,
}

#[derive(Clone, Default)]
struct SessionMeta {
    title: Option<String>,
    directory: Option<String>,
}

struct Loaded {
    message: Option<Vec<RawRow>>,
    session_message: Option<Vec<RawRow>>,
    part: Option<Vec<RawRow>>,
    sessions_v1: HashMap<String, SessionMeta>,
    sessions_v2: HashMap<String, SessionMeta>,
}

enum LoadError { Busy, Failed }

fn is_busy(err: &rusqlite::Error) -> bool {
    let message = err.to_string().to_ascii_lowercase();
    message.contains("sqlite_busy") || message.contains("database is locked")
        || message.contains("database table is locked")
}

fn classify(err: rusqlite::Error) -> LoadError {
    if is_busy(&err) { LoadError::Busy } else { LoadError::Failed }
}

fn sql_text(value: &SqlValue) -> Option<String> {
    match value {
        SqlValue::Text(s) => Some(s.clone()),
        SqlValue::Integer(i) => Some(i.to_string()),
        SqlValue::Real(f) => Some(f.to_string()),
        _ => None,
    }
}

fn sql_i64(value: &SqlValue) -> Option<i64> {
    match value {
        SqlValue::Integer(i) => Some(*i),
        SqlValue::Real(f) if f.is_finite() => Some(f.trunc() as i64),
        SqlValue::Text(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut out = HashSet::new();
    for name in rows { out.insert(name?); }
    Ok(out)
}

fn read_rows(conn: &Connection, table: &str, columns: &HashSet<String>, kind_column: bool) -> rusqlite::Result<Vec<RawRow>> {
    let expr = |name: &str| if columns.contains(name) { format!("\"{name}\"") } else { "NULL".to_owned() };
    let kind = if kind_column && columns.contains("type") { "\"type\"".to_owned() } else { "NULL".to_owned() };
    let sql = format!(
        "SELECT {}, {}, {}, {}, {}, {}, {} FROM \"{}\"",
        expr("id"), expr("session_id"), expr("time_created"), expr("time_updated"),
        kind, expr("message_id"), expr("data"), table,
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let id_v: SqlValue = row.get(0)?;
        let session_v: SqlValue = row.get(1)?;
        let created_v: SqlValue = row.get(2)?;
        let updated_v: SqlValue = row.get(3)?;
        let kind_v: SqlValue = row.get(4)?;
        let message_v: SqlValue = row.get(5)?;
        let data_v: SqlValue = row.get(6)?;
        out.push(RawRow {
            id: sql_text(&id_v),
            session_id: sql_text(&session_v),
            time_created: sql_i64(&created_v),
            time_updated: sql_i64(&updated_v),
            kind: sql_text(&kind_v),
            message_id: sql_text(&message_v),
            data: match data_v { SqlValue::Text(s) => Some(s), _ => None },
        });
    }
    Ok(out)
}

fn read_sessions(conn: &Connection, table: &str, columns: &HashSet<String>) -> rusqlite::Result<HashMap<String, SessionMeta>> {
    let expr = |name: &str| if columns.contains(name) { format!("\"{name}\"") } else { "NULL".to_owned() };
    let sql = format!("SELECT {}, {}, {} FROM \"{}\"", expr("id"), expr("title"), expr("directory"), table);
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let id_v: SqlValue = row.get(0)?;
        let title_v: SqlValue = row.get(1)?;
        let dir_v: SqlValue = row.get(2)?;
        if let Some(id) = sql_text(&id_v) {
            out.insert(id, SessionMeta { title: sql_text(&title_v), directory: sql_text(&dir_v) });
        }
    }
    Ok(out)
}

fn read_db_once(path: &Path) -> Result<Loaded, LoadError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(classify)?;
    conn.busy_timeout(Duration::from_millis(250)).map_err(classify)?;
    let tables = {
        let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type='table'").map_err(classify)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(classify)?;
        let mut set = HashSet::new();
        for name in rows { set.insert(name.map_err(classify)?); }
        set
    };
    let message = if tables.contains("message") {
        let columns = table_columns(&conn, "message").map_err(classify)?;
        Some(read_rows(&conn, "message", &columns, false).map_err(classify)?)
    } else { None };
    let session_message = if tables.contains("session_message") {
        let columns = table_columns(&conn, "session_message").map_err(classify)?;
        Some(read_rows(&conn, "session_message", &columns, true).map_err(classify)?)
    } else { None };
    let part = if tables.contains("part") {
        let columns = table_columns(&conn, "part").map_err(classify)?;
        Some(read_rows(&conn, "part", &columns, false).map_err(classify)?)
    } else { None };
    if message.is_none() && session_message.is_none() { return Err(LoadError::Failed); }
    let sessions_v1 = if tables.contains("session") {
        let columns = table_columns(&conn, "session").map_err(classify)?;
        read_sessions(&conn, "session", &columns).map_err(classify)?
    } else { HashMap::new() };
    let sessions_v2 = if tables.contains("session_v2") {
        let columns = table_columns(&conn, "session_v2").map_err(classify)?;
        read_sessions(&conn, "session_v2", &columns).map_err(classify)?
    } else { HashMap::new() };
    Ok(Loaded { message, session_message, part, sessions_v1, sessions_v2 })
}

fn load_with_retry(path: &Path) -> Result<Loaded, String> {
    for attempt in 0..3usize {
        match read_db_once(path) {
            Ok(loaded) => return Ok(loaded),
            Err(LoadError::Busy) => {
                if attempt < 2 { std::thread::sleep(Duration::from_millis(150 * (attempt as u64 + 1))); }
            }
            Err(LoadError::Failed) => return Err("OpenCode 数据库无法读取".to_owned()),
        }
    }
    Err("OpenCode 数据库正被占用".to_owned())
}

fn is_format_char(ch: char) -> bool {
    matches!(ch as u32,
        0x00ad | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x08e2 |
        0x180e | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 |
        0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb)
}

fn label(raw: Option<&str>, limit: usize) -> String {
    let mut out = String::new();
    for ch in raw.unwrap_or("").chars() {
        if ch.is_control() || is_format_char(ch) { continue; }
        out.push(ch);
    }
    out.trim().chars().take(limit).collect()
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

fn half_hour(secs: i64) -> i64 { secs - secs.rem_euclid(1800) }

/// OpenCode coerceEpochMs: numbers below 1e12 are seconds, larger ones are ms.
fn coerce_epoch_ms_value(value: Option<&Value>) -> Option<i64> {
    let n = value.and_then(js_number)?;
    if !n.is_finite() || n <= 0.0 || n > i64::MAX as f64 { return None; }
    let ms = if n < 1e12 { n * 1000.0 } else { n };
    if !ms.is_finite() || ms < 0.0 || ms > i64::MAX as f64 { return None; }
    Some(ms.floor() as i64)
}

fn coerce_epoch_ms_i64(value: Option<i64>) -> Option<i64> {
    let n = value?.max(0) as f64;
    if n <= 0.0 { return None; }
    let ms = if n < 1e12 { n * 1000.0 } else { n };
    (ms <= i64::MAX as f64).then(|| ms.floor() as i64)
}

fn js_number(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { Some(0.0) } else { t.parse::<f64>().ok() }
        }
        _ => None,
    }
}

fn nonnegative(value: Option<&Value>) -> u64 {
    match value.and_then(js_number) {
        Some(n) if n.is_finite() && n >= 0.0 => n.floor() as u64,
        _ => 0,
    }
}

fn detail_count(value: Option<&Value>) -> u64 {
    let Some(n) = value.and_then(Value::as_f64) else { return 0; };
    if n.is_finite() && n > 0.0 && n.fract() == 0.0 && n <= MAX_SAFE_INT as f64 {
        n as u64
    } else { 0 }
}

fn nonempty_string<'a>(value: Option<&'a Value>) -> Option<&'a str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn data_string<'a>(data: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = nonempty_string(data.get(*key)) { return Some(s); }
    }
    None
}

fn js_truthy_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn first_truthy_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().map(|k| obj.get(*k)).flatten().find(|v| js_truthy_value(v))
}

fn truthy_identity(value: Option<&Value>) -> Option<String> {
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

fn identity_or(values: &[Option<&Value>], fallback: &str) -> String {
    values.iter().find_map(|v| truthy_identity(*v)).unwrap_or_else(|| fallback.to_owned())
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    input: u64,
    cached: u64,
    cache_write: u64,
    output: u64,
    reasoning: u64,
    total: u64,
}

impl Counts {
    fn any_positive(self) -> bool {
        self.input > 0 || self.cached > 0 || self.cache_write > 0 || self.output > 0 || self.reasoning > 0
    }
    fn totals(self) -> Totals {
        Totals {
            input_tokens: self.input,
            cached_input_tokens: self.cached,
            cache_creation_input_tokens: self.cache_write,
            output_tokens: self.output,
            reasoning_output_tokens: self.reasoning,
            total_tokens: self.total,
            billable_total_tokens: self.total,
            conversation_count: 1,
        }
    }
}

fn normalize_tokens(tokens: &Map<String, Value>) -> Counts {
    let input = nonnegative(tokens.get("input"));
    let output = nonnegative(tokens.get("output"));
    let reasoning = nonnegative(tokens.get("reasoning"));
    let cache = tokens.get("cache").and_then(Value::as_object);
    let cached = nonnegative(cache.and_then(|c| c.get("read")));
    let cache_write = nonnegative(cache.and_then(|c| c.get("write")));
    let total = input.saturating_add(output).saturating_add(reasoning)
        .saturating_add(cached).saturating_add(cache_write);
    Counts { input, cached, cache_write, output, reasoning, total }
}

fn detail_fields(tokens: &Map<String, Value>) -> [u64; 5] {
    let cache = tokens.get("cache").and_then(Value::as_object);
    [
        detail_count(tokens.get("input")),
        detail_count(cache.and_then(|c| c.get("read"))),
        detail_count(cache.and_then(|c| c.get("write"))),
        detail_count(tokens.get("output")),
        detail_count(tokens.get("reasoning")),
    ]
}

#[derive(Clone)]
struct ModelFields { model: String, provider: String }

fn trimmed_str(value: Option<&Value>) -> Option<String> {
    let text = value.and_then(Value::as_str)?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn model_fields(data: &Map<String, Value>) -> ModelFields {
    // v1 flat fields win; object model.id is the v2 fallback. Provider is the
    // flat provider field for v1 and nested model.providerID for v2.
    let direct = trimmed_str(data.get("modelID"))
        .or_else(|| match data.get("model") { Some(Value::String(_)) => trimmed_str(data.get("model")), _ => None })
        .or_else(|| trimmed_str(data.get("modelId")));
    if let Some(model) = direct {
        let provider = ["providerID", "provider", "providerId"].iter()
            .find_map(|k| data.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
            .map(str::trim).unwrap_or("").to_owned();
        return ModelFields { model, provider };
    }
    if let Some(obj) = data.get("model").and_then(Value::as_object) {
        return ModelFields {
            model: trimmed_str(obj.get("id")).unwrap_or_else(|| "unknown".to_owned()),
            provider: obj.get("providerID").and_then(Value::as_str).map(str::trim).unwrap_or("").to_owned(),
        };
    }
    ModelFields { model: "unknown".to_owned(), provider: String::new() }
}

fn detail_model(data: &Map<String, Value>) -> String {
    let raw = nonempty_string(data.get("modelID"))
        .or_else(|| nonempty_string(data.get("modelId")))
        .or_else(|| data.get("model").and_then(Value::as_object).and_then(|m| nonempty_string(m.get("id"))));
    let model = label(raw, 256);
    if model.is_empty() { "unknown".to_owned() } else { model }
}

fn session_for_message(row: &RawRow, data: &Map<String, Value>) -> Option<String> {
    nonempty_string(data.get("sessionID")).map(str::to_owned)
        .or_else(|| row.session_id.clone().filter(|s| !s.is_empty()))
        .or_else(|| nonempty_string(data.get("sessionId")).map(str::to_owned))
        .or_else(|| nonempty_string(data.get("session_id")).map(str::to_owned))
}

fn detail_session_for_message(row: &RawRow, data: &Map<String, Value>) -> Option<String> {
    row.session_id.clone().filter(|s| !s.is_empty())
        .or_else(|| nonempty_string(data.get("sessionID")).map(str::to_owned))
}

fn key_session(row: &RawRow, data: &Map<String, Value>) -> Option<String> {
    session_for_message(row, data).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn key_message(row: &RawRow, data: &Map<String, Value>) -> Option<String> {
    let raw = nonempty_string(data.get("id"))
        .or_else(|| row.id.as_deref().filter(|s| !s.is_empty()))
        .or_else(|| nonempty_string(data.get("messageID")))
        .or_else(|| nonempty_string(data.get("messageId")))?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn data_object(raw: Option<&str>) -> Option<Map<String, Value>> {
    let value: Value = serde_json::from_str(raw?).ok()?;
    match value { Value::Object(map) => Some(map), _ => None }
}

fn time_child<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    data.get("time").and_then(Value::as_object).and_then(|t| t.get(key)).filter(|v| !v.is_null())
}

fn created_ms(row: &RawRow, data: &Map<String, Value>) -> Option<i64> {
    if let Some(v) = data.get("time").and_then(Value::as_object).and_then(|t| t.get("created")).filter(|v| !v.is_null()) {
        coerce_epoch_ms_value(Some(v))
    } else {
        coerce_epoch_ms_i64(row.time_created)
    }
}

#[derive(Clone)]
struct BucketCandidate {
    key: String,
    totals: Counts,
    created: Option<i64>,
    completed: Option<i64>,
    time_ms: Option<i64>,
    model: String,
    provider: String,
}

fn bucket_candidate(row: &RawRow, is_v2: bool) -> Option<BucketCandidate> {
    let data = data_object(row.data.as_deref())?;
    if is_v2 {
        if row.kind.as_deref() != Some("assistant") { return None; }
    } else if data.get("role").and_then(Value::as_str) != Some("assistant") { return None; }
    let tokens = data.get("tokens")?.as_object()?;
    let totals = normalize_tokens(tokens);
    if !totals.any_positive() { return None; }
    let session = key_session(row, &data)?;
    let message = key_message(row, &data)?;
    let fields = model_fields(&data);
    let created = coerce_epoch_ms_value(time_child(&data, "created"));
    let completed = coerce_epoch_ms_value(time_child(&data, "completed"));
    let time_ms = completed.or(created);
    Some(BucketCandidate {
        key: format!("{session}|{message}"), totals, created, completed, time_ms,
        model: fields.model, provider: fields.provider,
    })
}

fn fingerprint(candidate: &BucketCandidate) -> Option<String> {
    if !candidate.totals.any_positive() { return None; }
    let created = candidate.created.unwrap_or(0);
    let completed = candidate.completed.unwrap_or(0);
    if created == 0 && completed == 0 { return None; }
    let raw = format!(
        "opencode\0{created}\0{completed}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        candidate.totals.input, candidate.totals.output, candidate.totals.cached,
        candidate.totals.cache_write, candidate.totals.reasoning, candidate.model, candidate.provider,
    );
    Some(stable_id("opencode-fork", &raw))
}

fn is_fork(owners: &BTreeMap<String, BTreeSet<String>>, fingerprint: Option<&str>, key: &str) -> bool {
    let Some(fp) = fingerprint else { return false; };
    let Some(set) = owners.get(fp) else { return false; };
    if set.contains(key) { return false; }
    let session = key.split('|').next().unwrap_or("");
    set.iter().any(|owner| owner.split('|').next().unwrap_or("") != session)
}

#[derive(Clone)]
struct BucketState {
    totals: Counts,
    model: String,
    hour: i64,
    fingerprint: Option<String>,
    deduped: bool,
}

fn remove_owner(owners: &mut BTreeMap<String, BTreeSet<String>>, fp: Option<&str>, key: &str) {
    if let Some(fp) = fp {
        if let Some(set) = owners.get_mut(fp) {
            set.remove(key);
            if set.is_empty() { owners.remove(fp); }
        }
    }
}

fn add_owner(owners: &mut BTreeMap<String, BTreeSet<String>>, fp: Option<&str>, key: &str) {
    if let Some(fp) = fp {
        owners.entry(fp.to_owned()).or_default().insert(key.to_owned());
    }
}

fn build_buckets(loaded: &Loaded) -> Vec<Bucket> {
    let mut ordered: Vec<(&RawRow, bool)> = Vec::new();
    if let Some(rows) = &loaded.message {
        let mut refs: Vec<&RawRow> = rows.iter().collect();
        refs.sort_by_key(|r| r.time_created.unwrap_or(0));
        ordered.extend(refs.into_iter().map(|r| (r, false)));
    }
    if let Some(rows) = &loaded.session_message {
        let mut refs: Vec<&RawRow> = rows.iter().filter(|r| r.kind.as_deref() == Some("assistant")).collect();
        refs.sort_by_key(|r| r.time_created.unwrap_or(0));
        ordered.extend(refs.into_iter().map(|r| (r, true)));
    }
    let mut states: BTreeMap<String, BucketState> = BTreeMap::new();
    let mut owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (row, is_v2) in ordered {
        let Some(candidate) = bucket_candidate(row, is_v2) else { continue; };
        let fp = fingerprint(&candidate);
        if is_fork(&owners, fp.as_deref(), &candidate.key) {
            if let Some(prev) = states.remove(&candidate.key) {
                remove_owner(&mut owners, prev.fingerprint.as_deref(), &candidate.key);
            }
            let hour = candidate.time_ms.map(|ms| half_hour(ms.div_euclid(1000))).unwrap_or(0);
            states.insert(candidate.key.clone(), BucketState {
                totals: candidate.totals, model: candidate.model, hour, fingerprint: fp, deduped: true,
            });
            continue;
        }
        let Some(time_ms) = candidate.time_ms else { continue; };
        let hour = half_hour(time_ms.div_euclid(1000));
        if let Some(prev) = states.get(&candidate.key) {
            if prev.fingerprint != fp || prev.deduped {
                remove_owner(&mut owners, prev.fingerprint.as_deref(), &candidate.key);
            }
        }
        add_owner(&mut owners, fp.as_deref(), &candidate.key);
        states.insert(candidate.key.clone(), BucketState {
            totals: candidate.totals, model: candidate.model, hour, fingerprint: fp, deduped: false,
        });
    }
    let mut merged: BTreeMap<(String, i64), Totals> = BTreeMap::new();
    for state in states.values().filter(|s| !s.deduped) {
        merged.entry((state.model.clone(), state.hour)).or_default().add(&state.totals.totals());
    }
    merged.into_iter().map(|((model, hour_start), totals)| Bucket {
        source: Source::Opencode, model, hour_start, totals, usage_precision: None,
    }).collect()
}

#[derive(Clone)]
struct Context {
    session: String,
    title: String,
    project: String,
    project_name: String,
    model: String,
}

type RowKey = (String, String, String, i64);
type ActKey = (String, String, String, i64, String, String);

struct SessionAcc {
    title: String,
    project_name: String,
    first_ms: i64,
    last_ms: i64,
    totals: Totals,
}

struct ActAcc {
    project_name: String,
    calls: u64,
    last_at: i64,
}

struct DetailBuilder {
    partial: bool,
    sessions: BTreeMap<RowKey, SessionAcc>,
    activities: BTreeMap<ActKey, ActAcc>,
    titles: BTreeMap<String, String>,
    token_ids: HashSet<String>,
    call_ids: HashSet<String>,
    records: usize,
    events: Vec<(String, i64, RowKey)>,
}

impl DetailBuilder {
    fn new(partial: bool) -> Self {
        Self {
            partial, sessions: BTreeMap::new(), activities: BTreeMap::new(),
            titles: BTreeMap::new(), token_ids: HashSet::new(), call_ids: HashSet::new(),
            records: 0, events: Vec::new(),
        }
    }

    fn context(&mut self, raw_session: &str, data: &Value, modern: bool, loaded: &Loaded) -> Context {
        // Model/project fall back to fields on each row. Do not cache the whole
        // context across different rows of one session: a skill row without a
        // model can be ordered before its assistant message and must not poison it.
        let meta = if modern { loaded.sessions_v2.get(raw_session) } else { loaded.sessions_v1.get(raw_session) };
        let title = label(meta.and_then(|m| m.title.as_deref()), 160);
        let meta_dir = meta.and_then(|m| m.directory.as_deref()).map(str::trim).filter(|s| !s.is_empty());
        let path_cwd = data.get("path").and_then(Value::as_object).and_then(|p| p.get("cwd")).and_then(Value::as_str)
            .map(str::trim).filter(|s| !s.is_empty());
        let data_dir = data.get("directory").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let (project, project_name) = project_of(meta_dir.or(path_cwd).or(data_dir));
        let obj = data.as_object();
        let model = obj.map(detail_model).unwrap_or_else(|| "unknown".to_owned());
        let ctx = Context {
            session: stable_id("opencode-session", raw_session), title,
            project, project_name, model,
        };
        ctx
    }

    fn remember(&mut self, ctx: &Context) {
        if !ctx.title.is_empty() { self.titles.insert(ctx.session.clone(), ctx.title.clone()); }
    }

    fn token(&mut self, ctx: &Context, time_ms: Option<i64>, fields: [u64; 5], message_id: &str) {
        let Some(time_ms) = time_ms else { return; };
        let total = fields.iter().copied().fold(0u64, u64::saturating_add);
        if total == 0 { return; }
        if self.records >= RECORD_LIMIT { self.partial = true; return; }
        let ident = stable_id("opencode-token", &format!("{}\0{}", ctx.session, message_id));
        if !self.token_ids.insert(ident) { return; }
        self.records += 1;
        self.remember(ctx);
        let sec = time_ms.div_euclid(1000);
        let hour = half_hour(sec);
        let key = (ctx.session.clone(), ctx.project.clone(), ctx.model.clone(), hour);
        if !self.sessions.contains_key(&key) && self.sessions.len() >= ROW_LIMIT {
            self.partial = true;
            return;
        }
        let mut delta = Totals::default();
        delta.input_tokens = fields[0]; delta.cached_input_tokens = fields[1];
        delta.cache_creation_input_tokens = fields[2]; delta.output_tokens = fields[3];
        delta.reasoning_output_tokens = fields[4]; delta.total_tokens = total;
        delta.billable_total_tokens = total; delta.conversation_count = 1;
        let acc = self.sessions.entry(key.clone()).or_insert_with(|| SessionAcc {
            title: ctx.title.clone(), project_name: ctx.project_name.clone(),
            first_ms: time_ms, last_ms: time_ms, totals: Totals::default(),
        });
        acc.totals.add(&delta);
        acc.first_ms = acc.first_ms.min(time_ms);
        acc.last_ms = acc.last_ms.max(time_ms);
        if acc.title.is_empty() { acc.title = ctx.title.clone(); }
        if acc.project_name.is_empty() { acc.project_name = ctx.project_name.clone(); }
        self.events.push((ctx.session.clone(), time_ms, key));
    }

    fn call(&mut self, ctx: &Context, time_ms: Option<i64>, kind: &str, raw_name: Option<&Value>, identity: &str) {
        let name = label(raw_name.and_then(Value::as_str), 160);
        let Some(time_ms) = time_ms else { return; };
        if name.is_empty() { return; }
        let ident = stable_id("opencode-call", &format!("{}\0{}\0{}\0{}", ctx.session, kind, name, identity));
        if self.call_ids.contains(&ident) { return; }
        if self.call_ids.len() >= ROW_LIMIT * 5 { self.partial = true; return; }
        self.call_ids.insert(ident);
        self.remember(ctx);
        let sec = time_ms.div_euclid(1000);
        let hour = half_hour(sec);
        let key = (ctx.session.clone(), ctx.project.clone(), ctx.model.clone(), hour, kind.to_owned(), name);
        let acc = self.activities.entry(key).or_insert_with(|| ActAcc {
            project_name: ctx.project_name.clone(), calls: 0, last_at: sec,
        });
        acc.calls = acc.calls.saturating_add(1);
        acc.last_at = acc.last_at.max(sec);
        if acc.project_name.is_empty() { acc.project_name = ctx.project_name.clone(); }
    }

    fn part(&mut self, ctx: &Context, data: &Value, fallback_ms: Option<i64>, fallback_id: &str) {
        let Some(obj) = data.as_object() else { return; };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else { return; };
        if kind != "tool" && kind != "skill" { return; }
        let picked_time = obj.get("time").and_then(Value::as_object).and_then(|t| t.get("ran")).filter(|v| !v.is_null())
            .or_else(|| obj.get("state").and_then(Value::as_object).and_then(|s| s.get("time")).and_then(Value::as_object).and_then(|t| t.get("start")).filter(|v| !v.is_null()))
            .or_else(|| obj.get("time").and_then(Value::as_object).and_then(|t| t.get("created")).filter(|v| !v.is_null()));
        let at = match picked_time {
            Some(v) => coerce_epoch_ms_value(Some(v)),
            None => fallback_ms,
        };
        let identity = identity_or(&[
            obj.get("callID"), obj.get("callId"), obj.get("id"),
        ], fallback_id);
        if kind == "skill" {
            let name = first_truthy_field(obj, &["skill", "name"]);
            if let Some(name) = name { self.call(ctx, at, "skill", Some(name), &identity); }
        } else {
            let Some(tool_value) = first_truthy_field(obj, &["tool", "name"]) else { return; };
            self.call(ctx, at, "tool", Some(tool_value), &identity);
            if tool_value.as_str() == Some("skill") {
                if let Some(nested) = obj.get("state").and_then(Value::as_object)
                    .and_then(|s| s.get("input")).and_then(Value::as_object) {
                    if let Some(name) = first_truthy_field(nested, &["name", "id"]) {
                        self.call(ctx, at, "skill", Some(name), &identity);
                    }
                }
            }
        }
    }

    fn finish(self) -> (Vec<SessionBucket>, Vec<ActivityRow>) {
        let mut active: BTreeMap<RowKey, f64> = BTreeMap::new();
        let mut events = self.events;
        events.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut prev: Option<(String, i64)> = None;
        for (session, time_ms, key) in &events {
            if let Some((ps, pt)) = &prev {
                if ps == session {
                    let gap = time_ms.saturating_sub(*pt);
                    if gap > 0 && gap < 300_000 { *active.entry(key.clone()).or_default() += gap as f64 / 1000.0; }
                }
            }
            prev = Some((session.clone(), *time_ms));
        }
        let mut sessions: Vec<SessionBucket> = self.sessions.into_iter().map(|(key, acc)| {
            let title = self.titles.get(&key.0).filter(|s| !s.is_empty()).cloned().unwrap_or(acc.title);
            let active_seconds = active.get(&key).copied().unwrap_or(0.0);
            SessionBucket {
                source: Source::Opencode, session: key.0, title, project: key.1,
                project_name: acc.project_name, model: key.2, hour_start: key.3,
                first_at: acc.first_ms.div_euclid(1000), last_at: acc.last_ms.div_euclid(1000),
                active_seconds, totals: acc.totals,
            }
        }).collect();
        sessions.sort_by(|a, b| a.first_at.cmp(&b.first_at).then_with(|| a.hour_start.cmp(&b.hour_start))
            .then_with(|| a.session.cmp(&b.session)).then_with(|| a.model.cmp(&b.model)));
        let mut activities: Vec<ActivityRow> = self.activities.into_iter().map(|(key, acc)| ActivityRow {
            source: Source::Opencode, session: key.0, project: key.1, project_name: acc.project_name,
            model: key.2, hour_start: key.3, kind: key.4, name: key.5, calls: acc.calls,
            last_at: acc.last_at,
        }).collect();
        activities.sort_by(|a, b| a.hour_start.cmp(&b.hour_start).then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.name.cmp(&b.name)).then_with(|| a.session.cmp(&b.session)));
        (sessions, activities)
    }
}

fn row_time_ms(row: &RawRow) -> Option<i64> { coerce_epoch_ms_i64(row.time_created) }

fn parsed_row(row: &RawRow, partial: &mut bool) -> Option<Map<String, Value>> {
    let Some(raw) = row.data.as_deref() else { *partial = true; return None; };
    if raw.len() > MAX_DETAIL_DATA_BYTES { *partial = true; return None; }
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => { *partial = true; return None; }
    };
    match value {
        Value::Object(map) => Some(map),
        _ => { *partial = true; None }
    }
}

fn process_message_rows(
    rows: &[RawRow], modern: bool, loaded: &Loaded, detail: &mut DetailBuilder,
    sorted_desc: bool,
) {
    let mut refs: Vec<&RawRow> = rows.iter().filter(|r| {
        !modern || matches!(r.kind.as_deref(), Some("assistant" | "user" | "skill"))
    }).collect();
    if sorted_desc { refs.sort_by(|a, b| b.id.cmp(&a.id)); }
    let mut bytes = 0usize;
    for (index, row) in refs.into_iter().enumerate() {
        if index >= DETAIL_SQL_LIMIT { detail.partial = true; break; }
        bytes = bytes.saturating_add(row.data.as_ref().map_or(0, String::len));
        if bytes > DETAIL_BYTE_LIMIT { detail.partial = true; break; }
        let Some(data) = parsed_row(row, &mut detail.partial) else { continue; };
        let value = Value::Object(data.clone());
        let Some(raw_session) = detail_session_for_message(row, &data) else { continue; };
        let ctx = detail.context(&raw_session, &value, modern, loaded);
        let created = created_ms(row, &data);
        let token_time = if let Some(v) = time_child(&data, "completed") {
            coerce_epoch_ms_value(Some(v))
        } else { created };
        let is_assistant = if modern { row.kind.as_deref() == Some("assistant") }
            else { data.get("role").and_then(Value::as_str) == Some("assistant") || data.get("tokens").and_then(Value::as_object).is_some() };
        if is_assistant {
            if let Some(tokens) = data.get("tokens").and_then(Value::as_object) {
                let fields = detail_fields(tokens);
                let message_id = row.id.as_deref().filter(|s| !s.is_empty())
                    .or_else(|| data.get("id").and_then(Value::as_str)).unwrap_or("");
                detail.token(&ctx, token_time, fields, message_id);
            }
            if let Some(items) = data.get("content").and_then(Value::as_array) {
                for (idx, item) in items.iter().enumerate() {
                    let base_id = row.id.as_deref().unwrap_or("undefined");
                    let fallback = format!("{base_id}:{idx}");
                    detail.part(&ctx, item, created, &fallback);
                }
            }
        }
        if modern && row.kind.as_deref() == Some("skill") {
            let name = data.get("skill");
            detail.call(&ctx, created, "skill", name, row.id.as_deref().unwrap_or(""));
        }
        if let Some(items) = data.get("skills").and_then(Value::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else { continue; };
                let name_val = obj.get("id").filter(|v| nonempty_string(Some(v)).is_some())
                    .or_else(|| obj.get("name"));
                detail.call(&ctx, created, "skill", name_val, row.id.as_deref().unwrap_or(""));
            }
        }
    }
}

fn process_parts(rows: &[RawRow], loaded: &Loaded, parents: &HashMap<String, Map<String, Value>>, detail: &mut DetailBuilder) {
    let mut refs: Vec<&RawRow> = rows.iter().collect();
    refs.sort_by(|a, b| b.id.cmp(&a.id));
    let mut bytes = 0usize;
    for (index, row) in refs.into_iter().enumerate() {
        if index >= DETAIL_SQL_LIMIT { detail.partial = true; break; }
        bytes = bytes.saturating_add(row.data.as_ref().map_or(0, String::len));
        if bytes > DETAIL_BYTE_LIMIT { detail.partial = true; break; }
        let Some(data) = parsed_row(row, &mut detail.partial) else { continue; };
        let value = Value::Object(data.clone());
        let raw_session = row.session_id.clone().filter(|s| !s.is_empty())
            .or_else(|| nonempty_string(data.get("sessionID")).map(str::to_owned));
        let Some(raw_session) = raw_session else { continue; };
        let parent = row.message_id.as_deref().and_then(|id| parents.get(id));
        let parent_value = parent.map(|m| Value::Object(m.clone())).unwrap_or(Value::Null);
        let ctx = detail.context(&raw_session, &parent_value, false, loaded);
        let fallback = if let Some(parent) = parent {
            if let Some(v) = parent.get("time").and_then(Value::as_object).and_then(|t| t.get("created")).filter(|v| !v.is_null()) {
                coerce_epoch_ms_value(Some(v))
            } else { row_time_ms(row) }
        } else { row_time_ms(row) };
        detail.part(&ctx, &value, fallback, row.id.as_deref().unwrap_or(""));
    }
}

fn parse_loaded(loaded: &Loaded) -> ParsedFile {
    let buckets = build_buckets(loaded);
    let mut detail = DetailBuilder::new(false);
    if let Some(rows) = &loaded.session_message { process_message_rows(rows, true, loaded, &mut detail, true); }
    if let Some(rows) = &loaded.message { process_message_rows(rows, false, loaded, &mut detail, true); }
    let mut parents: HashMap<String, Map<String, Value>> = HashMap::new();
    if let Some(rows) = &loaded.message {
        for row in rows {
            if let Some(id) = row.id.as_deref() {
                if let Some(map) = data_object(row.data.as_deref()) {
                    parents.insert(id.to_owned(), map);
                }
            }
        }
    }
    if let Some(rows) = &loaded.part { process_parts(rows, loaded, &parents, &mut detail); }
    if loaded.message.is_none() && loaded.session_message.is_none() { detail.partial = true; }
    let partial = detail.partial;
    let (sessions, activities) = detail.finish();
    ParsedFile { buckets, sessions, activities, partial }
}

pub fn parse_file(path: &Path) -> Result<ParsedFile, String> {
    let loaded = load_with_retry(path)?;
    Ok(parse_loaded(&loaded))
}

/// Compatibility name used by the current scan dispatcher until it is switched
/// to parse_file alongside the other two parsers.
pub fn parse_db(path: &Path) -> Result<ParsedFile, String> { parse_file(path) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db() -> (std::path::PathBuf, Connection) {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("hl-opencode-test-{}-{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("opencode.db");
        let conn = Connection::open(&path).unwrap();
        (path, conn)
    }

    fn cleanup(path: &Path) {
        if let Some(parent) = path.parent() { let _ = fs::remove_dir_all(parent); }
    }

    #[test]
    fn v1_v2_union_dedups_message_and_records_active_time() {
        let (path, db) = temp_db();
        let t1 = 1_773_461_100_000i64; // 2026-03-14T04:05:00Z
        let t2 = t1 + 120_000; // 04:07:00Z, same UTC half-hour bucket
        db.execute_batch("CREATE TABLE session_v2(id TEXT PRIMARY KEY,title TEXT,directory TEXT);
            CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,time_created INTEGER,time_updated INTEGER,data TEXT);
            CREATE TABLE session_message(id TEXT PRIMARY KEY,session_id TEXT,type TEXT,seq INTEGER,time_created INTEGER,time_updated INTEGER,data TEXT);
            CREATE TABLE part(id TEXT PRIMARY KEY,session_id TEXT,message_id TEXT,time_created INTEGER,time_updated INTEGER,data TEXT);").unwrap();
        db.execute("INSERT INTO session_v2 VALUES (?1,?2,?3)", rusqlite::params!["ses1", "Demo", "F:/Work/OpenCode"]).unwrap();
        let msg = serde_json::json!({
            "id":"m1","sessionID":"ses1","role":"assistant","time":{"created":t1},
            "modelID":"glm-5","tokens":{"input":1000,"output":200,"reasoning":50,"cache":{"read":300,"write":100}},
            "content":[{"type":"tool","tool":"read","callID":"call-1"}]
        });
        db.execute("INSERT INTO message VALUES (?1,?2,?3,?4,?5)", rusqlite::params!["m1","ses1",t1,t1,msg.to_string()]).unwrap();
        // A v2 duplicate of the same message has a nested model and the same totals.
        let mut msg2 = msg.clone();
        msg2["modelID"] = Value::Null;
        msg2["model"] = serde_json::json!({"id":"glm-5","providerID":"fixture-provider"});
        db.execute("INSERT INTO session_message VALUES (?1,?2,?3,?4,?5,?6,?7)", rusqlite::params!["m1","ses1","assistant",1,t1,t1,msg2.to_string()]).unwrap();
        db.execute("INSERT INTO session_message VALUES (?1,?2,?3,?4,?5,?6,?7)", rusqlite::params!["m2","ses1","assistant",7,t2,t2,serde_json::json!({"id":"m2","sessionID":"ses1","role":"assistant","time":{"created":t2},"model":{"id":"glm-5","providerID":"fixture-provider"},"tokens":{"input":10,"output":2}}).to_string()]).unwrap();
        db.execute("INSERT INTO part VALUES (?1,?2,?3,?4,?5,?6)", rusqlite::params!["p1","ses1","m1",t1,t1,serde_json::json!({"type":"tool","tool":"read","callID":"call-1"}).to_string()]).unwrap();
        db.execute("INSERT INTO session_message VALUES (?1,?2,?3,?4,?5,?6,?7)", rusqlite::params!["s1","ses1","skill",2,t1,t1,serde_json::json!({"skill":"open-skill","time":{"created":t1}}).to_string()]).unwrap();
        // A user row without tokens must not contribute.
        db.execute("INSERT INTO message VALUES (?1,?2,?3,?4,?5)", rusqlite::params!["u1","ses1",t1,t1,serde_json::json!({"id":"u1","sessionID":"ses1","role":"user","time":{"created":t1}}).to_string()]).unwrap();
        drop(db);
        let parsed = parse_file(&path).unwrap();
        assert!(!parsed.partial);
        assert_eq!(parsed.buckets.len(), 1);
        let bucket = &parsed.buckets[0];
        assert_eq!(bucket.source, Source::Opencode);
        assert_eq!(bucket.model, "glm-5");
        assert_eq!(bucket.hour_start, 1_773_460_800); // 04:00Z
        assert_eq!(bucket.totals.input_tokens, 1010);
        assert_eq!(bucket.totals.cached_input_tokens, 300);
        assert_eq!(bucket.totals.cache_creation_input_tokens, 100);
        assert_eq!(bucket.totals.output_tokens, 202);
        assert_eq!(bucket.totals.reasoning_output_tokens, 50);
        assert_eq!(bucket.totals.total_tokens, 1662);
        assert_eq!(bucket.totals.conversation_count, 2);
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].totals.conversation_count, 2);
        assert_eq!(parsed.sessions[0].totals.total_tokens, 1662);
        assert_eq!(parsed.sessions[0].project_name, "OpenCode");
        assert_eq!(parsed.sessions[0].model, "glm-5");
        assert_eq!(parsed.sessions[0].active_seconds, 120.0);
        assert_eq!(parsed.activities.iter().filter(|a| a.kind == "tool" && a.name == "read").map(|a| a.calls).sum::<u64>(), 1);
        assert_eq!(parsed.activities.iter().filter(|a| a.kind == "skill").map(|a| a.calls).sum::<u64>(), 1);
        // A second full parse yields the same absolute contribution (idempotent).
        let again = parse_file(&path).unwrap();
        assert_eq!(again.buckets, parsed.buckets);
        assert_eq!(again.sessions.len(), parsed.sessions.len());
        cleanup(&path);
    }

    #[test]
    fn invalid_json_marks_partial_and_missing_file_is_error() {
        let (path, db) = temp_db();
        db.execute_batch("CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,time_created INTEGER,time_updated INTEGER,data TEXT);").unwrap();
        db.execute("INSERT INTO message VALUES (?1,?2,?3,?4,?5)", rusqlite::params!["m1","s1",1_773_457_800_000i64,1_773_457_800_000i64,"{bad"]).unwrap();
        db.execute("INSERT INTO message VALUES (?1,?2,?3,?4,?5)", rusqlite::params!["m2","s1",1_773_457_800_000i64,1_773_457_800_000i64,serde_json::json!({"id":"m2","sessionID":"s1","role":"assistant","modelID":"m","time":{"created":1_773_457_800_000i64},"tokens":{"input":5}}).to_string()]).unwrap();
        drop(db);
        let parsed = parse_file(&path).unwrap();
        assert!(parsed.partial);
        assert_eq!(parsed.buckets.len(), 1);
        assert_eq!(parsed.buckets[0].totals.input_tokens, 5);
        cleanup(&path);
        assert!(parse_file(&path).is_err());
    }
}
