//! Source discovery and incremental scan orchestration. The files are only ever
//! opened for reading; every byte of mutable state lives under the Native data
//! directory.
use super::codex;
use super::details::{ActivityRow, DetailStatus, SessionBucket, stable_id};
use super::dsh;
use super::opencode;
use super::store::{CachedFile, SourceCache, Store, StoreError};
use super::time;
use super::types::{Bucket, Source, SourceState, SourceStatus};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A parser contribution for one source file. Buckets and detail rows are
/// absolute values for the file; changing it replaces the previous contribution.
#[derive(Clone, Debug, Default)]
pub struct ParsedFile {
    pub buckets: Vec<Bucket>,
    pub sessions: Vec<SessionBucket>,
    pub activities: Vec<ActivityRow>,
    pub partial: bool,
}

#[derive(Clone, Debug)]
pub struct ScanEnv {
    pub home: PathBuf,
    /// True for an injected sample root: all environment overrides are ignored.
    pub explicit_home: bool,
    pub codex_home: Option<PathBuf>,
    pub dsh_home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    (!value.to_string_lossy().trim().is_empty()).then(|| PathBuf::from(value))
}

impl ScanEnv {
    pub fn sample(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into(), explicit_home: true, codex_home: None, dsh_home: None, xdg_data_home: None }
    }

    /// Resolve process environment exactly once per scan. An explicit
    /// HIGHLIGHTER_USAGE_HOME wins and suppresses all tool-specific overrides.
    pub fn from_process() -> Self {
        let injected = env_path("HIGHLIGHTER_USAGE_HOME");
        let explicit_home = injected.is_some();
        let home = injected
            .or_else(|| env_path("USERPROFILE"))
            .or_else(|| env_path("HOME"))
            .unwrap_or_default();
        if explicit_home {
            return Self { home, explicit_home: true, codex_home: None, dsh_home: None, xdg_data_home: None };
        }
        let dsh_home = env_path("DSH_HOME").or_else(|| env_path("TOKENTRACKER_DSH_HOME"));
        Self {
            home, explicit_home: false,
            codex_home: env_path("CODEX_HOME"),
            dsh_home,
            xdg_data_home: env_path("XDG_DATA_HOME"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub codex_root: PathBuf,
    pub dsh_root: PathBuf,
    pub opencode_db: PathBuf,
}

pub fn layout(env: &ScanEnv) -> Layout {
    let codex_root = if !env.explicit_home { env.codex_home.clone().filter(|p| !p.as_os_str().is_empty()) } else { None }
        .unwrap_or_else(|| env.home.join(".codex"));
    let dsh_root = if !env.explicit_home { env.dsh_home.clone().filter(|p| !p.as_os_str().is_empty()) } else { None }
        .unwrap_or_else(|| env.home.join(".dsh"));
    let opencode_db = if !env.explicit_home { env.xdg_data_home.clone().filter(|p| !p.as_os_str().is_empty()) } else { None }
        .unwrap_or_else(|| env.home.join(".local").join("share").join("opencode"))
        .join("opencode.db");
    Layout { codex_root, dsh_root, opencode_db }
}

#[derive(Clone, Debug)]
pub struct Discovery {
    pub state: SourceState,
    pub detected: bool,
    pub readable: bool,
    pub files: Vec<PathBuf>,
    pub coverage_start_at: Option<i64>,
    pub error: Option<String>,
    pub detail: Option<String>,
}

impl Discovery {
    fn absent() -> Self { Self { state: SourceState::Absent, detected: false, readable: false, files: Vec::new(), coverage_start_at: None, error: None, detail: None } }
    fn empty() -> Self { Self { state: SourceState::Empty, detected: true, readable: true, files: Vec::new(), coverage_start_at: None, error: None, detail: None } }
    fn unreadable(error: impl Into<String>) -> Self { Self { state: SourceState::Unreadable, detected: true, readable: false, files: Vec::new(), coverage_start_at: None, error: Some(error.into()), detail: None } }
    fn error(error: impl Into<String>) -> Self { Self { state: SourceState::Error, detected: true, readable: true, files: Vec::new(), coverage_start_at: None, error: Some(error.into()), detail: None } }
}

fn read_dir_sorted(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    Ok(entries)
}

fn walk_files(dir: &Path, depth: usize, want: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if depth > 8 { return Ok(()); }
    for entry in read_dir_sorted(dir)? {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue; };
        if kind.is_dir() {
            walk_files(&path, depth + 1, want, out)?;
        } else if kind.is_file() {
            if entry.file_name().to_str().is_some_and(|name| want(name)) { out.push(path); }
        }
    }
    Ok(())
}

fn rollout_name(name: &str) -> bool {
    name.starts_with("rollout-") && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zstd") || name.ends_with(".jsonl.zst"))
}

fn dsh_log_name(name: &str) -> bool {
    if !name.starts_with("session") || !(name.ends_with(".jsonl") || name.ends_with(".jsonl.zstd")) { return false; }
    let stem = name.trim_end_matches(".zstd");
    let Some(stem) = stem.strip_suffix(".jsonl") else { return false; };
    stem == "session" || stem.strip_prefix("session.v").is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
}

fn dsh_version(name: &str) -> u32 {
    name.find(".v").and_then(|i| name[i + 2..].split('.').next()).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn coverage_from_rollout_names(files: &[PathBuf]) -> Option<i64> {
    let mut earliest: Option<i64> = None;
    for file in files {
        let name = file.file_name()?.to_str()?;
        let rest = name.strip_prefix("rollout-")?;
        let date = rest.get(..10)?;
        let days = time::parse_day(date)?;
        let epoch = days * time::DAY_SECS;
        earliest = Some(earliest.map_or(epoch, |old| old.min(epoch)));
    }
    earliest
}

fn file_mtime(path: &Path) -> Option<i64> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

fn coverage_from_mtimes(files: &[PathBuf]) -> Option<i64> {
    files.iter().filter_map(|p| file_mtime(p)).min().map(|t| t - t.rem_euclid(time::DAY_SECS))
}

pub fn discover(source: Source, env: &ScanEnv) -> Discovery {
    let layout = layout(env);
    match source {
        Source::Codex => {
            let root = &layout.codex_root;
            if env.home.as_os_str().is_empty() && root.as_os_str().is_empty() { return Discovery::absent(); }
            let root_meta = match fs::metadata(root) {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Discovery::absent(),
                Err(_) => return Discovery::unreadable("Codex 目录不可读"),
            };
            if !root_meta.is_dir() { return Discovery::unreadable("Codex 目录不可读"); }
            let sessions = root.join("sessions");
            match fs::metadata(&sessions) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Discovery::unreadable("Codex 会话目录不可读"),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Discovery::empty(),
                Err(_) => return Discovery::unreadable("Codex 会话目录不可读"),
            }
            let mut files = Vec::new();
            if walk_files(&sessions, 0, &rollout_name, &mut files).is_err() {
                return Discovery::error("无法枚举 Codex 会话文件");
            }
            files.sort();
            if files.is_empty() { return Discovery::empty(); }
            let coverage = coverage_from_rollout_names(&files);
            Discovery { state: SourceState::Ok, detected: true, readable: true, files, coverage_start_at: coverage, error: None, detail: None }
        }
        Source::Dsh => {
            let root = &layout.dsh_root;
            let root_meta = match fs::metadata(root) {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Discovery::absent(),
                Err(_) => return Discovery::unreadable("DeepSeek Harness 目录不可读"),
            };
            if !root_meta.is_dir() { return Discovery::unreadable("DeepSeek Harness 目录不可读"); }
            let sessions = root.join("sessions");
            let projects = match read_dir_sorted(&sessions) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Discovery::empty(),
                Err(_) => return Discovery::unreadable("DeepSeek Harness 会话目录不可读"),
            };
            let mut files = Vec::new();
            for project in projects {
                if !project.file_type().map(|t| t.is_dir()).unwrap_or(false) { continue; }
                let Ok(session_dirs) = read_dir_sorted(&project.path()) else { return Discovery::error("无法枚举 DeepSeek Harness 会话文件"); };
                for session in session_dirs {
                    if !session.file_type().map(|t| t.is_dir()).unwrap_or(false) { continue; }
                    let Ok(artifacts) = read_dir_sorted(&session.path()) else { return Discovery::error("无法枚举 DeepSeek Harness 会话文件"); };
                    let mut transcripts: Vec<(PathBuf, String, i64)> = artifacts.into_iter().filter_map(|entry| {
                        let name = entry.file_name().to_str()?.to_owned();
                        if !dsh_log_name(&name) || !entry.file_type().ok().is_some_and(|t| t.is_file()) { return None; }
                        let path = entry.path();
                        let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
                        Some((path, name, mtime))
                    }).collect();
                    transcripts.sort_by(|a, b| b.2.cmp(&a.2)
                        .then_with(|| dsh_version(&b.1).cmp(&dsh_version(&a.1)))
                        .then_with(|| b.1.ends_with(".zstd").cmp(&a.1.ends_with(".zstd"))));
                    if let Some((path, ..)) = transcripts.into_iter().next() { files.push(path); }
                }
            }
            files.sort();
            if files.is_empty() { return Discovery::empty(); }
            let coverage = coverage_from_mtimes(&files);
            Discovery { state: SourceState::Ok, detected: true, readable: true, files, coverage_start_at: coverage, error: None, detail: None }
        }
        Source::Opencode => {
            let db = &layout.opencode_db;
            match fs::metadata(db) {
                Ok(meta) if meta.is_file() => {}
                Ok(_) => return Discovery::absent(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Discovery::absent(),
                Err(_) => return Discovery::unreadable("OpenCode 数据库不可读"),
            }
            Discovery { state: SourceState::Ok, detected: true, readable: true, files: vec![db.clone()], coverage_start_at: None, error: None, detail: None }
        }
    }
}

pub fn file_stamp(source: Source, path: &Path) -> Option<String> {
    let stamp = |p: &Path| -> Option<String> {
        let meta = fs::metadata(p).ok()?;
        let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(format!("{}:{}:{}", meta.len(), modified.as_secs(), modified.subsec_nanos()))
    };
    let mut value = stamp(path)?;
    if source == Source::Opencode {
        let wal = PathBuf::from(format!("{}-wal", path.to_string_lossy()));
        let shm = PathBuf::from(format!("{}-shm", path.to_string_lossy()));
        value.push('|'); value.push_str(stamp(&wal).as_deref().unwrap_or("0"));
        value.push('|'); value.push_str(stamp(&shm).as_deref().unwrap_or("0"));
    }
    Some(value)
}

pub fn file_key(path: &Path) -> String {
    stable_id("usage-file", &path.to_string_lossy().to_lowercase())
}

#[derive(Clone, Debug, Default)]
pub struct ScanProgress { pub source: Option<Source>, pub done: usize, pub total: usize }

#[derive(Clone, Debug, Default)]
pub struct ScanReport {
    pub source: Source,
    pub state: SourceState,
    pub files: usize,
    pub parsed: usize,
    pub reused: usize,
    pub partial: bool,
    pub error: Option<String>,
}

pub fn retention_cutoff(now: i64) -> i64 {
    let days = now.div_euclid(time::DAY_SECS);
    let (year, month, _) = time::civil_from_days(days);
    let (cut_year, cut_month) = time::add_months_first(year, month, -time::RETENTION_MONTHS);
    time::days_from_civil(cut_year, cut_month, 1).unwrap_or(0) * time::DAY_SECS
}

fn parse_source_file(source: Source, path: &Path) -> Result<ParsedFile, String> {
    match source {
        Source::Codex => codex::parse_file(path),
        Source::Dsh => dsh::parse_file(path),
        Source::Opencode => opencode::parse_db(path),
    }
}

/// Scan one source. File I/O happens outside the store lock; the final merge is
/// a single load/update/save so concurrent price edits are not overwritten.
pub fn scan_source(
    store: &Store,
    source: Source,
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanReport, StoreError> {
    let snapshot = store.load()?;
    let discovery = discover(source, env);
    let total = discovery.files.len();
    let discovery_status = |last_error: Option<String>| SourceStatus {
        state: discovery.state, detected: discovery.detected, readable: discovery.readable,
        files: total as u64, last_scan_at: Some(now),
        last_error: last_error.or_else(|| discovery.error.clone()),
        detail: discovery.detail.clone(),
        coverage_start_at: discovery.coverage_start_at,
    };
    if matches!(discovery.state, SourceState::Absent | SourceState::Empty) {
        store.update(|data| {
            data.cache.insert(source, SourceCache::default());
            data.sources.insert(source, discovery_status(None));
            data.rebuild_source_buckets(source);
            data.rebuild_details();
            data.details.status.insert(source, DetailStatus::Ready);
            data.last_scan_at = Some(now);
            Ok(())
        })?;
        return Ok(ScanReport { source, state: discovery.state, files: 0, parsed: 0, reused: 0, partial: false, error: discovery.error });
    }
    if matches!(discovery.state, SourceState::Unreadable | SourceState::Error) {
        store.update(|data| {
            data.sources.insert(source, discovery_status(None));
            data.last_scan_at = Some(now);
            Ok(())
        })?;
        return Ok(ScanReport { source, state: discovery.state, files: 0, parsed: 0, reused: 0, partial: true, error: discovery.error });
    }
    let cache = snapshot.cache.get(&source).cloned().unwrap_or_default();
    let mut files = BTreeMap::new();
    let mut parsed_count = 0usize;
    let mut reused_count = 0usize;
    let mut partial = false;
    let mut errors: Vec<String> = Vec::new();
    let mut saw_meta = false;
    for (index, path) in discovery.files.iter().enumerate() {
        progress(ScanProgress { source: Some(source), done: index, total });
        let key = file_key(path);
        let stamp = file_stamp(source, path).unwrap_or_default();
        let previous = cache.files.get(&key).cloned();
        if let Some(previous) = &previous && !previous.stamp.is_empty() && previous.stamp == stamp {
            if previous.partial { partial = true; }
            files.insert(key, previous.clone());
            reused_count += 1;
            continue;
        }
        match parse_source_file(source, path) {
            Ok(parsed) => {
                parsed_count += 1;
                if parsed.partial { partial = true; }
                if !parsed.sessions.is_empty() || !parsed.activities.is_empty() { saw_meta = true; }
                files.insert(key, CachedFile {
                    stamp, buckets: parsed.buckets, sessions: parsed.sessions,
                    activities: parsed.activities, partial: parsed.partial,
                });
            }
            Err(error) => {
                partial = true;
                errors.push(error);
                if let Some(mut previous) = previous {
                    previous.partial = true;
                    files.insert(key, previous);
                }
            }
        }
    }
    progress(ScanProgress { source: Some(source), done: total, total });
    let mut next_cache = SourceCache { files, titles: cache.titles.clone(), titles_stamp: cache.titles_stamp.clone() };
    if source == Source::Codex {
        let index_path = layout(env).codex_root.join("session_index.jsonl");
        let index_stamp = file_stamp(Source::Codex, &index_path);
        if index_stamp.is_some() && index_stamp != next_cache.titles_stamp {
            match codex::read_titles(&index_path) {
                Ok(titles) => {
                    next_cache.titles = titles;
                    next_cache.titles_stamp = index_stamp;
                }
                Err(error) => { partial = true; errors.push(error); }
            }
        }
    }
    let _ = saw_meta;
    let cutoff = retention_cutoff(now);
    let error_summary = if errors.is_empty() { None } else { Some(errors[0].clone()) };
    let state = discovery.state;
    let report = ScanReport { source, state, files: total, parsed: parsed_count, reused: reused_count, partial, error: error_summary.clone() };
    let coverage = discovery.coverage_start_at;
    store.update(|data| {
        data.cache.insert(source, next_cache);
        data.sources.insert(source, SourceStatus {
            state, detected: true, readable: true, files: total as u64, last_scan_at: Some(now),
            last_error: error_summary, detail: if partial { Some("partial".to_owned()) } else { None },
            coverage_start_at: coverage,
        });
        if partial { data.details.status.insert(source, DetailStatus::Partial); }
        data.prune_before(cutoff);
        if partial { data.details.status.insert(source, DetailStatus::Partial); }
        data.last_scan_at = Some(now);
        Ok(())
    })?;
    Ok(report)
}

/// Scan all sources serially (the caller runs this off the UI thread).
pub fn scan_all(
    store: &Store,
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<Vec<ScanReport>, StoreError> {
    let mut out = Vec::new();
    for source in Source::ALL {
        out.push(scan_source(store, source, env, now, progress)?);
    }
    Ok(out)
}

/// A tiny helper used by callers that must not enumerate logs before consent.
pub fn scanning_allowed() -> bool { crate::settings::enabled(crate::settings::USAGE) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::query;
    use crate::usage::{Period, QuerySpec, RangeError, TimeZone};
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_root() -> PathBuf {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("highlighter-scan-test-{}-{serial}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn token_count(timestamp: &str, input: u64, cached: u64, output: u64, reasoning: u64, total: u64, last: (u64, u64, u64, u64, u64)) -> serde_json::Value {
        json!({
            "timestamp": timestamp, "type": "event_msg",
            "payload": { "type": "token_count", "info": {
                "total_token_usage": { "input_tokens": input, "cached_input_tokens": cached, "cache_creation_input_tokens": 0, "output_tokens": output, "reasoning_output_tokens": reasoning, "total_tokens": total },
                "last_token_usage": { "input_tokens": last.0, "cached_input_tokens": last.1, "cache_creation_input_tokens": 0, "output_tokens": last.2, "reasoning_output_tokens": last.3, "total_tokens": last.4 }
            } }
        })
    }

    #[test]
    fn scan_source_is_incremental_builds_details_and_keeps_absent_sources() {
        let root = temp_root();
        let dir = root.join(".codex").join("sessions").join("2026").join("03").join("14");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-2026-03-14T01-15-00-00000000-0000-4000-8000-000000000001.jsonl");
        let lines = [
            json!({"timestamp":"2026-03-14T01:15:00.000Z","type":"session_meta","payload":{"id":"scan-session","cwd":"C:\\fixtures\\codex-project"}}),
            json!({"timestamp":"2026-03-14T01:15:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4-codex","current_date":"2026-03-14"}}),
            token_count("2026-03-14T01:15:10.000Z", 12000, 8000, 300, 100, 12300, (12000, 8000, 300, 100, 12300)),
            token_count("2026-03-14T01:15:40.000Z", 16000, 9000, 550, 150, 16550, (4000, 1000, 250, 50, 4250)),
        ].iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n") + "\n";
        fs::write(&path, &lines).unwrap();
        let store = Store::at(root.join("usage"));
        let env = ScanEnv::sample(&root);
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS + 3600;
        let reports = scan_all(&store, &env, now, &mut |_| {}).unwrap();
        assert_eq!(reports[0].state, SourceState::Ok);
        assert_eq!(reports[0].parsed, 1);
        assert_eq!(reports[1].state, SourceState::Absent);
        assert_eq!(reports[2].state, SourceState::Absent);
        let data = store.load().unwrap();
        assert_eq!(data.sources.get(&Source::Dsh).unwrap().state, SourceState::Absent);
        let spec = QuerySpec {
            period: Period::Custom, from: Some("2026-03-14".into()), to: Some("2026-03-14".into()),
            tz: TimeZone::Utc, sources: Vec::new(), model: None, project: None, now,
        };
        let summary = query::summary(&data, &spec).unwrap();
        assert_eq!(summary.totals.totals.input_tokens, 7000);
        assert_eq!(summary.totals.totals.cached_input_tokens, 9000);
        assert_eq!(summary.totals.totals.output_tokens, 550);
        assert_eq!(summary.totals.totals.total_tokens, 16550);
        assert_eq!(summary.totals.totals.conversation_count, 2);
        let details = summary.details.expect("detail index built");
        assert_eq!(details.session_count, 1);
        assert_eq!(details.project_count, 1);
        assert_eq!(details.projects[0].name, "codex-project");
        assert_eq!(details.session_ranks[0].models, vec!["gpt-5.4-codex".to_owned()]);

        let again = scan_all(&store, &env, now, &mut |_| {}).unwrap();
        assert_eq!(again[0].parsed, 0);
        assert_eq!(again[0].reused, 1);
        assert_eq!(query::summary(&store.load().unwrap(), &spec).unwrap().totals.totals.total_tokens, 16550);

        std::thread::sleep(std::time::Duration::from_millis(10));
        let next = token_count("2026-03-14T02:05:00.000Z", 20000, 9500, 700, 200, 20700, (4000, 500, 150, 50, 4150));
        fs::write(&path, format!("{lines}{}\n", next)).unwrap();
        let appended = scan_all(&store, &env, now + 60, &mut |_| {}).unwrap();
        assert_eq!(appended[0].parsed, 1);
        let data = store.load().unwrap();
        let summary = query::summary(&data, &spec).unwrap();
        assert_eq!(summary.totals.totals.total_tokens, 20700);
        assert_eq!(summary.totals.totals.input_tokens, 10500);
        assert_eq!(summary.totals.totals.conversation_count, 3);
        assert_eq!(summary.details.unwrap().session_count, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn range_span_uses_original_800_day_difference_and_rejects_greater() {
        let now = time::days_from_civil(2026, 12, 17).unwrap() * time::DAY_SECS + 3600;
        let tz = TimeZone::Utc;
        assert!(time::resolve_period(Period::Custom, Some("2024-01-01"), Some("2026-03-11"), tz, now).is_ok());
        let bad = time::resolve_period(Period::Custom, Some("2024-01-01"), Some("2026-03-12"), tz, now);
        assert_eq!(bad.unwrap_err(), RangeError::Span);
        let future = time::resolve_period(Period::Custom, Some("2026-12-18"), Some("2026-12-18"), tz, now);
        assert_eq!(future.unwrap_err(), RangeError::Future);
    }
}
