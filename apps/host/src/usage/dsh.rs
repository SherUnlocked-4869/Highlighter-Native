//! Passive DeepSeek Harness session-log reader. It never modifies the source
//! log. Buckets and detail rows are absolute per-file contributions for the
//! full-file cache in scan.rs.
use super::aggregate::{
    Context, DetailRows, MAX_SAFE_INT, RECORD_LIMIT, ROW_LIMIT, half_hour, js_truthy_string,
    label, message_tokens, pairs, positive_safe_int, project_of,
};
use super::details::stable_id;
use super::scan::{ParsedFile, ParsedSource};
use super::types::{Bucket, Source, Totals};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

const MAX_LOG_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 128 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;

fn normalize_model(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() { return None; }
    let name = trimmed.rsplit('/').next().unwrap_or("");
    (!name.is_empty()).then(|| name.to_owned())
}

fn first_string<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    values.into_iter().flatten().find(|s| !s.is_empty())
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

fn integer_seq(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && n.abs() <= MAX_SAFE_INT as f64).then_some(n as i64)
}

fn dsh_usage(data: Option<&Map<String, Value>>, line: &Map<String, Value>) -> Option<Totals> {
    let usage = data.and_then(|d| d.get("usage")).or_else(|| line.get("usage"));
    let usage = usage.and_then(Value::as_object)?;
    message_tokens([
        nonnegative_u64(usage.get("inputTokens")),
        nonnegative_u64(usage.get("cacheReadTokens")),
        nonnegative_u64(usage.get("cacheWriteTokens")),
        nonnegative_u64(usage.get("outputTokens")),
        nonnegative_u64(usage.get("reasoningTokens")),
    ])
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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Builder {
    partial: bool,
    #[serde(with = "pairs")]
    buckets: BTreeMap<(String, i64), Totals>,
    // Preserve the original flat checkpoint keys (sessions, activities,
    // titles, detail_events) when reusing the OpenCode aggregation logic.
    #[serde(flatten)]
    rows: DetailRows,
    token_records: usize,
    token_ids: HashSet<(String, String)>,
    call_ids: HashSet<String>,
}

impl Builder {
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
        if let Some(delta) = message_tokens(fields) {
            if !self.rows.token(ctx, time_ms, delta) { self.partial = true; }
        }
    }

    fn add_call(&mut self, ctx: &Context, time_ms: i64, kind: &str, name: &str, identity: &str) {
        if name.is_empty() { return; }
        let ident = stable_id("dsh-call", &format!("{}\0{}\0{}\0{}", ctx.session_id, kind, name, identity));
        if !self.call_ids.insert(ident) { return; }
        if self.call_ids.len() > ROW_LIMIT * 5 { self.partial = true; return; }
        self.rows.call(ctx, time_ms, kind, name.to_owned());
    }

    fn finish(self, partial_io: bool) -> ParsedFile {
        let partial = partial_io || self.partial;
        let (sessions, activities) = self.rows.finish(Source::Dsh);
        let buckets: Vec<Bucket> = self.buckets.into_iter().map(|((model, hour_start), totals)| Bucket {
            source: Source::Dsh, model, hour_start, totals, usage_precision: None,
        }).collect();
        ParsedFile { buckets, sessions, activities, partial }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Parser {
    ctx: Context,
    header_model: Option<String>,
    inherited: u64,
    waiting_for_seed: bool,
    seen_header: bool,
    lines: u64,
    last_seq: Option<i64>,
    io_partial: bool,
    #[serde(skip)]
    incremental: bool,
    builder: Builder,
}

impl Parser {
    fn new(path: &Path) -> Self {
        let fallback_session = stable_id("dsh-session", &path.to_string_lossy());
        Self {
            ctx: Context {
                session_id: fallback_session,
                model: "unknown".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn finish(self) -> ParsedFile {
        self.builder.finish(self.io_partial)
    }

    // A long line consumes one sequence number even when it spans several
    // reads. Only keep a single record, including for concatenated zstd frames.
    fn feed(&mut self, reader: impl Read, limit: usize, record_limit: usize) -> io::Result<Option<u64>> {
        let mut input = BufReader::with_capacity(limit.clamp(1, 64 * 1024), reader.take(limit as u64));
        let mut line = Vec::new();
        let mut skipping = false;
        let mut terminated = false;
        loop {
            line.clear();
            let result = input.by_ref().take(record_limit as u64 + 1).read_until(b'\n', &mut line);
            if line.is_empty() {
                result?;
                break;
            }
            if !skipping { self.lines += 1; }
            terminated = line.last() == Some(&b'\n');
            if terminated { line.pop(); }
            if skipping || line.len() > record_limit {
                self.builder.partial = true;
                skipping = !terminated;
            } else {
                self.ingest(&line);
            }
            // A truncated frame can still have yielded a valid final record.
            result?;
        }
        let bounded = input.into_inner();
        let bytes = limit as u64 - bounded.limit();
        if bounded.limit() == 0 && bounded.into_inner().read(&mut [0])? != 0 {
            self.io_partial = true;
        }
        Ok((terminated && !self.io_partial).then_some(bytes))
    }

    fn ingest(&mut self, raw_line: &[u8]) {
        let line_number = self.lines;
        if raw_line.is_empty() { return; }
        let Ok(text) = std::str::from_utf8(raw_line) else { self.builder.partial = true; return; };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text).trim();
        if text.is_empty() { return; }
        let line: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => { self.builder.partial = true; return; }
        };
        let Some(obj) = line.as_object() else { self.builder.partial = true; return; };
        let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
        if typ.is_empty() { return; }
        if let Some(seq) = integer_seq(obj.get("seq")) {
            if self.incremental && self.last_seq.is_some_and(|last| seq <= last) {
                return;
            }
            self.last_seq = Some(self.last_seq.map_or(seq, |last| last.max(seq)));
        }
        let data_obj = obj.get("data").and_then(Value::as_object);

        if !self.seen_header && (typ == "session" || typ == "session/start") {
            let raw_id = first_string([
                data_obj.and_then(|d| d.get("id")).and_then(Value::as_str),
                data_obj.and_then(|d| d.get("sessionId")).and_then(Value::as_str),
                obj.get("id").and_then(Value::as_str),
            ]);
            if let Some(raw_id) = raw_id {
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
            return;
        }

        if self.waiting_for_seed {
            if typ == "session/end-seed" && data_obj.and_then(|d| d.get("inherited")) == Some(&Value::Bool(true)) {
                self.waiting_for_seed = false;
            }
            return;
        }
        let inherited_flag = data_obj.and_then(|d| d.get("inherited")) == Some(&Value::Bool(true));
        let low_seq = integer_seq(obj.get("seq")).is_some_and(|s| s < 0 || (s as u64) < self.inherited);
        if inherited_flag || low_seq { return; }

        if typ == "request/header" {
            let model_raw = data_obj
                .and_then(|d| d.get("header")).and_then(Value::as_object)
                .and_then(|h| h.get("config")).and_then(Value::as_object)
                .and_then(|c| c.get("model")).and_then(Value::as_str);
            if let Some(model) = normalize_model(model_raw) {
                let label_model = label(Some(&model), 256);
                self.header_model = Some(model);
                if !label_model.is_empty() { self.ctx.model = label_model; }
            }
            return;
        }

        if typ == "session/title" {
            let title = label(data_obj.and_then(|d| d.get("title")).and_then(Value::as_str), 160);
            self.ctx.current_title = title;
            self.builder.rows.remember(&self.ctx);
            return;
        }

        if typ == "assistant/message" || typ == "message/assistant" {
            let Some(data) = data_obj else { return; };
            let source_model = data.get("message").and_then(Value::as_object)
                .and_then(|m| m.get("source")).and_then(Value::as_object)
                .and_then(|s| s.get("model")).and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let data_model = data.get("model").and_then(Value::as_str).filter(|s| !s.is_empty());
            let selected_model = source_model.or(data_model);
            let normalized = normalize_model(selected_model);
            if let Some(model) = normalized.as_deref() {
                let label_model = label(Some(model), 256);
                if !label_model.is_empty() { self.ctx.model = label_model; }
            }
            let Some(usage) = dsh_usage(Some(data), obj) else { return; };
            let Some(time_ms) = dsh_time_ms(obj, Some(data)) else { return; };
            if let Some(model) = normalized.as_deref().or(self.header_model.as_deref()) {
                self.builder.add_bucket(model, time_ms, &usage);
            }
            let message_id = data.get("message").and_then(Value::as_object)
                .and_then(|m| m.get("id")).and_then(Value::as_str).filter(|s| !s.is_empty());
            let detail_id = message_id.map(str::to_owned)
                .or_else(|| js_truthy_string(obj.get("seq")))
                .unwrap_or_else(|| line_number.to_string());
            self.builder.add_token(&self.ctx, time_ms, &usage, &detail_id);
            return;
        }

        if typ == "tool/call" {
            let Some(data) = data_obj else { return; };
            let Some(time_ms) = dsh_top_time_ms(obj) else { return; };
            let name = label(data.get("name").and_then(Value::as_str), 160);
            if name.is_empty() { return; }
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
            return;
        }

        if typ == "user/message" {
            let Some(data) = data_obj else { return; };
            let Some(source) = data.get("source").and_then(Value::as_object) else { return; };
            if source.get("kind").and_then(Value::as_str) != Some("skill-invocation") { return; }
            let Some(time_ms) = dsh_top_time_ms(obj) else { return; };
            let name = label(source.get("name").and_then(Value::as_str), 160);
            if name.is_empty() { return; }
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
}

/// Parse one DSH session log (plain JSONL or concatenated-frame zstd) into its
/// absolute bucket/detail contribution. Seed inheritance follows the detail
/// scanner rule: seeded blocks, events marked inherited, and seq below the
/// header's inherited count are excluded from both buckets and details.
pub(crate) fn parse_for_scan(path: &Path) -> Result<ParsedSource, String> {
    parse_with_limits(path, MAX_LOG_BYTES, MAX_TEXT_BYTES)
        .map_err(|_| "DSH 会话日志无法读取".to_owned())
}

fn parse_with_limits(path: &Path, raw_limit: usize, text_limit: usize) -> io::Result<ParsedSource> {
    let mut file = File::open(path)?;
    let mut parser = Parser::new(path);
    let offset = if is_zstd_name(path) {
        // Preserve complete records from a broken compressed stream. A file
        // system read failure must still let the scan reuse its last good cache.
        if file.metadata()?.len() > 0 {
            let mut raw = file.by_ref().take(raw_limit as u64);
            let result = zstd::stream::read::Decoder::new(&mut raw)
                .and_then(|reader| parser.feed(reader, text_limit, MAX_RECORD_BYTES));
            if let Err(error) = result {
                if error.raw_os_error().is_some() { return Err(error); }
                parser.io_partial = true;
            }
            if raw.limit() == 0 && file.read(&mut [0])? != 0 { parser.io_partial = true; }
        }
        None
    } else {
        parser.feed(file, raw_limit, MAX_RECORD_BYTES)?
    };
    let state = offset.and_then(|_| serde_json::to_value(&parser).ok());
    Ok(ParsedSource { parsed: parser.finish(), state, offset })
}

/// Continue a plain DSH JSONL log after the previously consumed prefix. The
/// sequence cursor skips repeated seq records; None falls back to a full parse.
pub(crate) fn continue_file(path: &Path, offset: u64, state: &Value) -> Option<(ParsedFile, Value, u64)> {
    let (file, expected) = super::scan::open_tail(path, offset, MAX_LOG_BYTES)?;
    let mut parser = Parser::deserialize(state).ok()?;
    parser.incremental = true;
    let consumed = parser.feed(file, expected, MAX_RECORD_BYTES).ok()??;
    if consumed != expected as u64 { return None; }
    let next = serde_json::to_value(&parser).ok()?;
    let parsed = parser.finish();
    Some((parsed, next, offset + consumed))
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

    fn token_line() -> String {
        line(serde_json::json!({
            "type":"assistant/message", "time":1773457800000i64,
            "data":{"model":"test", "usage":{"inputTokens":7, "outputTokens":3}}
        }))
    }

    #[test]
    fn final_record_bom_and_line_numbers_survive_incremental_reads() {
        let path = temp_file("session.v4.jsonl");
        let row = token_line();
        let text = format!("\n\u{feff}{}\r\n", row.trim_end());
        fs::write(&path, &text).unwrap();
        let parsed = parse_for_scan(&path).unwrap();
        assert_eq!(parsed.offset, Some(text.len() as u64));
        let state = parsed.state.unwrap();
        assert_eq!(state["lines"], 2);
        fs::write(&path, format!("{text}\n{row}")).unwrap();
        let (appended, state, _) = continue_file(&path, text.len() as u64, &state).unwrap();
        assert_eq!(state["lines"], 4);
        assert_eq!(appended.sessions[0].totals.total_tokens, 20);
        fs::write(&path, row.trim_end()).unwrap();
        let parsed = parse_for_scan(&path).unwrap();
        assert!(parsed.offset.is_none() && parsed.state.is_none() && !parsed.parsed.partial);
        assert_eq!(parsed.parsed.buckets[0].totals.total_tokens, 10);
        temp_cleanup(&path);
    }

    #[test]
    fn incomplete_compressed_tail_keeps_earlier_frames_and_empty_inputs_are_complete() {
        let path = temp_file("session.v4.jsonl.zstd");
        fs::write(&path, b"").unwrap();
        assert!(!parse_file(&path).unwrap().partial);
        let row = token_line();
        let mut compressed = zstd::stream::encode_all(row.as_bytes(), 1).unwrap();
        let second = compressed.clone();
        compressed.extend_from_slice(&second[..second.len() / 2]);
        fs::write(&path, compressed).unwrap();
        let result = parse_for_scan(&path).unwrap();
        assert!(result.parsed.partial && result.offset.is_none() && result.state.is_none());
        assert_eq!(result.parsed.buckets[0].totals.total_tokens, 10);
        temp_cleanup(&path);
    }

    #[test]
    fn log_and_decoder_budgets_preserve_exactly_the_allowed_prefix() {
        let plain = temp_file("session.v4.jsonl");
        let compressed = plain.with_extension("jsonl.zstd");
        let row = token_line();
        fs::write(&plain, &row).unwrap();
        let plain_ok = parse_with_limits(&plain, row.len(), 1).unwrap();
        assert_eq!(plain_ok.offset, Some(row.len() as u64));
        assert!(!plain_ok.parsed.partial);
        fs::write(&plain, row.repeat(2)).unwrap();
        let frame = zstd::stream::encode_all(row.as_bytes(), 1).unwrap();
        fs::write(&compressed, &frame).unwrap();
        let exact = parse_with_limits(&compressed, frame.len(), row.len()).unwrap();
        assert!(!exact.parsed.partial && exact.offset.is_none());
        fs::write(&compressed, frame.repeat(2)).unwrap();
        for result in [
            parse_with_limits(&plain, row.len(), 1).unwrap(),
            parse_with_limits(&compressed, frame.len(), row.len() * 3).unwrap(),
            parse_with_limits(&compressed, frame.len() * 2, row.len()).unwrap(),
        ] {
            assert!(result.parsed.partial && result.offset.is_none() && result.state.is_none());
            assert_eq!(result.parsed.sessions[0].totals.total_tokens, 10);
        }
        temp_cleanup(&plain);
    }

    #[test]
    fn oversized_lines_skip_one_record_without_losing_the_next_line_or_cursor() {
        let row = token_line();
        let max = row.len() - 1;
        let text = format!("{}\n\n{row}", "x".repeat(max * 4));
        let mut parser = Parser::new(Path::new("fixture"));
        assert_eq!(parser.feed(text.as_bytes(), text.len(), max).unwrap(), Some(text.len() as u64));
        assert_eq!(parser.lines, 3);
        let parsed = parser.finish();
        assert!(parsed.partial);
        assert_eq!(parsed.buckets[0].totals.total_tokens, 10);
        let mut parser = Parser::new(Path::new("fixture"));
        assert_eq!(parser.feed(&b"long line"[..], 10, 2).unwrap(), None);
        assert_eq!(parser.lines, 1);
    }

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
        let rows = [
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
