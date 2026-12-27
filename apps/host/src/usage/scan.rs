//! Source discovery and incremental scan orchestration. The files are only ever
//! opened for reading; every byte of mutable state lives under the Native data
//! directory.
use super::codex;
use super::details::{ActivityRow, SessionBucket, stable_id};
use super::dsh;
use super::opencode;
use super::store::{CachedFile, FileCursor, SourceCache, Store, StoreError, UsageData};
use super::time;
use super::types::{Bucket, Source, SourceState, SourceStatus};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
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

/// Full-file parse result plus an optional incremental continuation state
/// (plain newline-terminated Codex/DSH logs only).
pub(crate) struct ParsedSource {
    pub parsed: ParsedFile,
    pub state: Option<serde_json::Value>,
    pub offset: Option<u64>,
}

/// Stat and read the same handle. The parser must consume exactly this
/// many bytes, ending at a newline, or the scan falls back to a full parse.
pub(super) fn open_tail(path: &Path, offset: u64, limit: usize) -> Option<(fs::File, usize)> {
    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() <= offset || meta.len() > limit as u64 {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    Some((file, (meta.len() - offset) as usize))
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

fn metadata_stamp(meta: &fs::Metadata) -> Option<String> {
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}:{}:{}", meta.len(), modified.as_secs(), modified.subsec_nanos()))
}

fn file_stamp(source: Source, path: &Path, meta: &fs::Metadata) -> Option<String> {
    let mut value = metadata_stamp(meta)?;
    if source == Source::Opencode {
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = path.as_os_str().to_owned();
            sidecar.push(suffix);
            let stamp = fs::metadata(sidecar).ok().and_then(|m| metadata_stamp(&m));
            value.push('|');
            value.push_str(stamp.as_deref().unwrap_or("0"));
        }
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
    /// Files continued from a stored append cursor instead of re-parsed.
    pub incremental: usize,
    /// Approximate source bytes read by this scan (tail plus cursor windows).
    pub bytes_read: u64,
    pub partial: bool,
    pub error: Option<String>,
}

const CURSOR_WINDOW: u64 = 4096;

fn window_digest(bytes: &[u8]) -> String {
    crate::fingerprint::paired(bytes.iter().copied())
}

fn read_window(path: &Path, start: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut data = vec![0u8; len];
    file.read_exact(&mut data)?;
    Ok(data)
}

fn mid_window_start(offset: u64, window: u64) -> u64 {
    (offset / 2).min(offset - window)
}

fn make_cursor(path: &Path, offset: u64, state: serde_json::Value) -> Option<(FileCursor, u64)> {
    if offset == 0 { return None; }
    let window = offset.min(CURSOR_WINDOW);
    let len = window as usize;
    let head = read_window(path, 0, len).ok()?;
    let mid = read_window(path, mid_window_start(offset, window), len).ok()?;
    let tail = read_window(path, offset - window, len).ok()?;
    let read = (head.len() + mid.len() + tail.len()) as u64;
    Some((
        FileCursor {
            offset,
            head: window_digest(&head),
            mid: window_digest(&mid),
            tail: window_digest(&tail),
            state: Some(state),
        },
        read,
    ))
}

fn verify_cursor(path: &Path, cursor: &FileCursor, len: u64) -> Option<u64> {
    cursor.state.as_ref()?;
    if cursor.offset == 0 || len <= cursor.offset {
        return None;
    }
    let window = cursor.offset.min(CURSOR_WINDOW);
    if window == 0 {
        return None;
    }
    let size = window as usize;
    let head = read_window(path, 0, size).ok()?;
    if window_digest(&head) != cursor.head {
        return None;
    }
    let mid = read_window(path, mid_window_start(cursor.offset, window), size).ok()?;
    if window_digest(&mid) != cursor.mid {
        return None;
    }
    let tail = read_window(path, cursor.offset - window, size).ok()?;
    if window_digest(&tail) != cursor.tail {
        return None;
    }
    Some((head.len() + mid.len() + tail.len()) as u64)
}

pub fn retention_cutoff(now: i64) -> i64 {
    let days = now.div_euclid(time::DAY_SECS);
    let (year, month, _) = time::civil_from_days(days);
    let (cut_year, cut_month) = time::add_months_first(year, month, -time::RETENTION_MONTHS);
    time::days_from_civil(cut_year, cut_month, 1).unwrap_or(0) * time::DAY_SECS
}

fn parse_source_file(source: Source, path: &Path) -> Result<ParsedSource, String> {
    match source {
        Source::Codex => codex::parse_for_scan(path),
        Source::Dsh => dsh::parse_for_scan(path),
        Source::Opencode => opencode::parse_file(path).map(|parsed| ParsedSource {
            parsed,
            state: None,
            offset: None,
        }),
    }
}

fn collect_source(
    data: &mut UsageData,
    source: Source,
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> ScanReport {
    let discovery = discover(source, env);
    let total = discovery.files.len();
    if discovery.state != SourceState::Ok {
        let partial = matches!(discovery.state, SourceState::Unreadable | SourceState::Error);
        if !partial {
            data.cache.insert(source, SourceCache::default());
            data.buckets.retain(|b| b.source != source);
        }
        data.sources.insert(source, SourceStatus {
            state: discovery.state, detected: discovery.detected, readable: discovery.readable,
            files: total as u64, size_bytes: None, last_scan_at: Some(now),
            last_error: discovery.error.clone(), detail: discovery.detail,
            coverage_start_at: discovery.coverage_start_at,
        });
        return ScanReport { source, state: discovery.state, partial, error: discovery.error, ..Default::default() };
    }

    let mut cache = data.cache.remove(&source).unwrap_or_default();
    let mut source_bytes = 0u64;
    let mut files = BTreeMap::new();
    let mut parsed_count = 0usize;
    let mut reused_count = 0usize;
    let mut incremental_count = 0usize;
    let mut bytes_read_total = 0u64;
    let mut partial = false;
    let mut error_summary = None;
    for (index, path) in discovery.files.iter().enumerate() {
        progress(ScanProgress { source: Some(source), done: index, total });
        let key = file_key(path);
        let meta = fs::metadata(path).ok();
        let size = meta.as_ref().map_or(0, fs::Metadata::len);
        source_bytes = source_bytes.saturating_add(size);
        let stamp = meta.as_ref().and_then(|m| file_stamp(source, path, m)).unwrap_or_default();
        let previous = match cache.files.remove(&key) {
            Some(file) if !stamp.is_empty() && file.stamp == stamp => {
                partial |= file.partial;
                files.insert(key, file);
                reused_count += 1;
                continue;
            }
            previous => previous,
        };
        let mut file_read = 0u64;
        let mut outcome: Option<(ParsedFile, Option<FileCursor>, usize)> = None;
        if matches!(source, Source::Codex | Source::Dsh)
            && let Some(prev) = &previous
            && let Some(cursor) = &prev.cursor
            && let Some(state) = &cursor.state
            && let Some(meta) = &meta
            && meta.is_file()
            && let Some(window_read) = verify_cursor(path, cursor, meta.len())
        {
            let continued = match source {
                Source::Codex => codex::continue_file(path, cursor.offset, state, &prev.buckets),
                Source::Dsh => dsh::continue_file(path, cursor.offset, state),
                _ => None,
            };
            if let Some((parsed, new_state, new_offset)) = continued {
                file_read += window_read + new_offset.saturating_sub(cursor.offset);
                let new_cursor = make_cursor(path, new_offset, new_state).map(|(cursor, read)| {
                    file_read += read;
                    cursor
                });
                outcome = Some((parsed, new_cursor, 1));
            }
        }
        if outcome.is_none() {
            match parse_source_file(source, path) {
                Ok(source_file) => {
                    let parsed = source_file.parsed;
                    let mut cursor = None;
                    if let (Some(state), Some(offset)) = (source_file.state, source_file.offset) {
                        cursor = make_cursor(path, offset, state).map(|(cursor, read)| {
                            file_read += read;
                            cursor
                        });
                    }
                    file_read += size;
                    outcome = Some((parsed, cursor, 0));
                }
                Err(error) => {
                    partial = true;
                    error_summary.get_or_insert(error);
                    if let Some(mut previous) = previous {
                        previous.partial = true;
                        previous.cursor = None;
                        previous.stamp.clear();
                        files.insert(key, previous);
                    }
                    continue;
                }
            }
        }
        if let Some((parsed, cursor, incremental)) = outcome {
            parsed_count += 1;
            incremental_count += incremental;
            bytes_read_total += file_read;
            if parsed.partial { partial = true; }
            files.insert(key, CachedFile {
                stamp, buckets: parsed.buckets, sessions: parsed.sessions,
                activities: parsed.activities, partial: parsed.partial, cursor,
            });
        }
    }
    progress(ScanProgress { source: Some(source), done: total, total });
    cache.files = files;
    if source == Source::Codex {
        let index = layout(env).codex_root.join("session_index.jsonl");
        match fs::metadata(&index) {
            Ok(meta) => {
                let stamp = metadata_stamp(&meta);
                if stamp.is_none() || cache.titles_stamp != stamp {
                    match codex::read_titles(&index) {
                        Ok(titles) => {
                            cache.titles = titles;
                            cache.titles_stamp = stamp;
                        }
                        Err(error) => {
                            partial = true;
                            error_summary.get_or_insert(error);
                        }
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                cache.titles.clear();
                cache.titles_stamp = None;
            }
            Err(_) => {
                partial = true;
                error_summary.get_or_insert_with(|| "无法读取 Codex 会话索引".to_owned());
            }
        }
    }
    let state = discovery.state;
    data.cache.insert(source, cache);
    data.sources.insert(source, SourceStatus {
        state, detected: true, readable: true, files: total as u64, size_bytes: Some(source_bytes),
        last_scan_at: Some(now), last_error: error_summary.clone(),
        detail: partial.then(|| "partial".to_owned()), coverage_start_at: discovery.coverage_start_at,
    });
    ScanReport {
        source, state, files: total, parsed: parsed_count, reused: reused_count,
        incremental: incremental_count, bytes_read: bytes_read_total, partial, error: error_summary,
    }
}

fn scan_sources(
    store: &Store,
    sources: &[Source],
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<Vec<ScanReport>, StoreError> {
    store.scan(|data| {
        let reports: Vec<_> = sources.iter()
            .map(|&source| collect_source(data, source, env, now, progress))
            .collect();
        if reports.iter().any(|r| r.state == SourceState::Ok) {
            data.prune_before(retention_cutoff(now));
        } else if reports.iter().any(|r| !r.partial) {
            data.rebuild_details();
        } else {
            data.restore_detail_failures();
        }
        data.last_scan_at = Some(now);
        reports
    })
}

pub fn scan_source(
    store: &Store,
    source: Source,
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanReport, StoreError> {
    scan_sources(store, &[source], env, now, progress).map(|mut reports| reports.remove(0))
}

/// Collect all sources serially, then publish one consistent dashboard.
/// A failed source keeps its last readable contribution and reports partial.
pub fn scan_all(
    store: &Store,
    env: &ScanEnv,
    now: i64,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<Vec<ScanReport>, StoreError> {
    scan_sources(store, &Source::ALL, env, now, progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::query;
    use crate::usage::{DetailStatus, Period, QuerySpec, RangeError, TimeZone};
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
    fn both_append_readers_reject_short_or_unterminated_tails_and_count_multiline_bytes() {
        let root = temp_root();
        let path = root.join("fixture.jsonl");
        let prefix = b"{}\n";
        fs::write(&path, prefix).unwrap();
        let first = codex::parse_for_scan(&path).unwrap();
        let second = dsh::parse_for_scan(&path).unwrap();
        let offset = prefix.len() as u64;
        for tail in ["", "{}", "{}\n{}", "{}\r\n\n{}\n"] {
            let full = [prefix.as_slice(), tail.as_bytes()].concat();
            fs::write(&path, &full).unwrap();
            let expected = tail.ends_with('\n').then_some(full.len() as u64);
            let codex = codex::continue_file(&path, offset, first.state.as_ref().unwrap(), &[]);
            let dsh = dsh::continue_file(&path, offset, second.state.as_ref().unwrap());
            assert_eq!(codex.map(|v| v.2), expected);
            assert_eq!(dsh.map(|v| v.2), expected);
        }
        assert!(open_tail(&path, 0, 2).is_none());
        assert!(open_tail(&path, u64::MAX, 64).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scan_publishes_once_and_keeps_concurrent_prices() {
        let root = temp_root();
        let store = Store::at(root.join("usage"));
        let env = ScanEnv::sample(&root);
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS;
        let dir = root.join(".codex/sessions");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("rollout-fixture.jsonl"), b"{}").unwrap();
        scan_all(&store, &env, now, &mut |_| {}).unwrap();
        assert!(!store.dir().join("usage.json.bak").exists());
        let first = fs::read(store.dir().join("usage.json")).unwrap();
        scan_all(&store, &env, now + 1, &mut |_| {}).unwrap();
        assert_eq!(fs::read(store.dir().join("usage.json.bak")).unwrap(), first);
        let mut changed = false;
        scan_all(&store, &env, now + 2, &mut |_| {
            if changed { return; }
            changed = true;
            store.update(|data| {
                data.prices.push(crate::usage::PriceVersion { model: "fixture".into(), ..Default::default() });
                Ok(())
            }).unwrap();
        }).unwrap();
        let data = store.load().unwrap();
        assert_eq!(data.prices[0].model, "fixture");
        assert_eq!(data.last_scan_at, Some(now + 2));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_scans_cannot_undo_a_clear_or_replace_a_newer_scan() {
        let root = temp_root();
        let env = ScanEnv::sample(&root);
        let store = Store::at(root.join("usage"));
        let other = Store::at(store.dir().to_owned());
        let dir = root.join(".codex/sessions");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("rollout-fixture.jsonl"), b"{}").unwrap();
        for had_ledger in [false, true] {
            if had_ledger { scan_all(&store, &env, 100, &mut |_| {}).unwrap(); }
            let result = scan_all(&store, &env, 200, &mut |progress| {
                if progress.done == 0 { other.clear_usage().unwrap(); }
            });
            assert!(matches!(result, Err(StoreError::Changed)));
            let data = store.load().unwrap();
            assert!(data.sources.is_empty() && data.cache.is_empty());
            assert!(!store.dir().join("usage.json.bak").exists());
        }
        let result = scan_all(&store, &env, 300, &mut |progress| {
            if progress.done == 0 { scan_all(&other, &env, 400, &mut |_| {}).unwrap(); }
        });
        assert!(matches!(result, Err(StoreError::Changed)));
        assert_eq!(store.load().unwrap().last_scan_at, Some(400));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn later_sources_keep_partial_details_until_the_failure_is_resolved() {
        let root = temp_root();
        let dir = root.join(".codex/sessions");
        fs::create_dir_all(&dir).unwrap();
        let lines = [
            json!({"timestamp":"2026-03-14T01:15:00Z","type":"session_meta","payload":{"id":"test","cwd":"C:/fixtures"}}),
            json!({"timestamp":"2026-03-14T01:15:01Z","type":"turn_context","payload":{"model":"demo","current_date":"2026-03-14"}}),
            token_count("2026-03-14T01:15:10Z", 100, 50, 20, 0, 120, (100, 50, 20, 0, 120)),
        ].map(|v| v.to_string()).join("\n") + "\n";
        fs::write(dir.join("rollout-2026-03-14-synthetic.jsonl"), &lines).unwrap();
        let broken = dir.join("rollout-broken.jsonl.zst");
        fs::write(&broken, b"invalid compressed frame").unwrap();
        let env = ScanEnv::sample(&root);
        let store = Store::at(root.join("usage"));
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS;
        let mut spec = QuerySpec::all(TimeZone::Utc, now);
        spec.sources = vec![Source::Codex];
        let details = || query::summary(&store.load().unwrap(), &spec).unwrap().details.unwrap();
        assert!(scan_source(&store, Source::Codex, &env, now, &mut |_| {}).unwrap().partial);
        assert_eq!(details().status, DetailStatus::Partial);
        let reports = scan_all(&store, &env, now, &mut |_| {}).unwrap();
        assert!(reports[0].partial && reports[0].error.is_some());
        assert_eq!(details().session_count, 1);
        assert_eq!(details().status, DetailStatus::Partial);
        fs::remove_file(broken).unwrap();
        scan_all(&store, &env, now, &mut |_| {}).unwrap();
        assert_eq!(details().status, DetailStatus::Ready);
        fs::write(root.join(".dsh"), b"not a directory").unwrap();
        scan_all(&store, &env, now, &mut |_| {}).unwrap();
        let data = store.load().unwrap();
        assert_eq!(data.details.status[&Source::Dsh], DetailStatus::Partial);
        assert_eq!(details().status, DetailStatus::Ready);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cached_rollout_survives_failed_reparse_and_retries_after_repair() {
        let root = temp_root();
        let dir = root.join(".codex/sessions");
        fs::create_dir_all(&dir).unwrap();
        let index = root.join(".codex/session_index.jsonl");
        fs::write(&index, r#"{"id":"cached","thread_name":"Fixture title"}"#).unwrap();
        let path = dir.join("rollout-2026-03-14-cached.jsonl.zst");
        let lines = [
            json!({"timestamp":"2026-03-14T01:15:00Z","type":"session_meta","payload":{"id":"cached"}}),
            token_count("2026-03-14T01:15:10Z", 100, 50, 20, 0, 120, (100, 50, 20, 0, 120)),
        ].map(|v| v.to_string()).join("\n") + "\n";
        let bytes = zstd::encode_all(lines.as_bytes(), 1).unwrap();
        fs::write(&path, &bytes).unwrap();
        let env = ScanEnv::sample(&root);
        let store = Store::at(root.join("usage"));
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS;
        let scan = || scan_source(&store, Source::Codex, &env, now, &mut |_| {}).unwrap();
        assert_eq!(scan().parsed, 1);
        assert_eq!(store.load().unwrap().details.sessions[0].title, "Fixture title");
        fs::remove_file(index).unwrap();
        assert_eq!(scan().reused, 1);
        assert_ne!(store.load().unwrap().details.sessions[0].title, "Fixture title");
        fs::write(&path, b"broken").unwrap();
        assert!(scan().partial);
        let data = store.load().unwrap();
        assert_eq!(data.totals().total_tokens, 120);
        assert!(data.cache[&Source::Codex].files.values().next().unwrap().stamp.is_empty());
        fs::write(path, bytes).unwrap();
        assert_eq!(scan().parsed, 1);
        let data = store.load().unwrap();
        assert_eq!(data.details.status[&Source::Codex], DetailStatus::Ready);
        assert_eq!(data.totals().total_tokens, 120);
        fs::remove_dir_all(root).unwrap();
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

    fn codex_pad_line(size: usize) -> String {
        json!({"type":"event_msg","payload":{"type":"noop","pad":"x".repeat(size)}}).to_string()
    }

    fn dsh_line(value: serde_json::Value) -> String {
        serde_json::to_string(&value).unwrap() + "\n"
    }

    #[test]
    fn codex_cursor_reads_appended_bytes_and_rebuilds_after_truncate_or_replace() {
        let root = temp_root();
        let dir = root.join(".codex").join("sessions").join("2026").join("03").join("14");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-2026-03-14T01-15-00-00000000-0000-4000-8000-000000000002.jsonl");
        let tool = |timestamp: &str, call_id: &str| {
            json!({
                "timestamp": timestamp, "type": "response_item",
                "payload": {"type": "function_call", "name": "exec_command", "call_id": call_id, "arguments": "{}"}
            }).to_string()
        };
        let prefix = [
            json!({"timestamp":"2026-03-14T01:15:00.000Z","type":"session_meta","payload":{"id":"cursor-session","cwd":"C:\\fixtures\\codex-project"}}).to_string(),
            json!({"timestamp":"2026-03-14T01:15:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4-codex","current_date":"2026-03-14"}}).to_string(),
            tool("2026-03-14T01:15:05.000Z", "call-a"),
            codex_pad_line(40_000),
            token_count("2026-03-14T01:15:10.000Z", 12000, 8000, 300, 100, 12300, (12000, 8000, 300, 100, 12300)).to_string(),
        ].join("\n") + "\n";
        fs::write(&path, &prefix).unwrap();
        let store = Store::at(root.join("usage"));
        let env = ScanEnv::sample(&root);
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS + 3600;
        let spec = QuerySpec {
            period: Period::Custom, from: Some("2026-03-14".into()), to: Some("2026-03-14".into()),
            tz: TimeZone::Utc, sources: Vec::new(), model: None, project: None, now,
        };
        let first = scan_source(&store, Source::Codex, &env, now, &mut |_| {}).unwrap();
        assert_eq!((first.parsed, first.reused, first.incremental), (1, 0, 0));
        let cached = store.load().unwrap().cache.get(&Source::Codex).unwrap().files.values().next().unwrap().clone();
        assert_eq!(cached.cursor.as_ref().unwrap().offset, prefix.len() as u64);
        assert_eq!(query::summary(&store.load().unwrap(), &spec).unwrap().totals.totals.total_tokens, 12300);

        let token_append = token_count("2026-03-14T01:15:40.000Z", 16000, 9000, 550, 150, 16550, (4000, 1000, 250, 50, 4250)).to_string();
        let tool_append = tool("2026-03-14T01:15:45.000Z", "call-b");
        let append = format!("{token_append}\n{tool_append}\n");
        let full = format!("{prefix}{append}");
        fs::write(&path, &full).unwrap();
        let second = scan_source(&store, Source::Codex, &env, now + 60, &mut |_| {}).unwrap();
        assert_eq!((second.parsed, second.reused, second.incremental), (1, 0, 1));
        assert!(second.bytes_read < full.len() as u64, "read {} of {}", second.bytes_read, full.len());
        let data = store.load().unwrap();
        let cached = data.cache.get(&Source::Codex).unwrap().files.values().next().unwrap();
        assert_eq!(cached.cursor.as_ref().unwrap().offset, full.len() as u64);
        let summary = query::summary(&data, &spec).unwrap();
        assert_eq!(summary.totals.totals.total_tokens, 16550);
        assert_eq!(summary.totals.totals.input_tokens, 7000);
        assert_eq!(summary.totals.totals.conversation_count, 2);
        assert_eq!(data.details.activities.iter().map(|row| row.calls).sum::<u64>(), 2);
        let active: f64 = data.details.sessions.iter().map(|row| row.active_seconds).sum();
        assert!((active - 30.0).abs() < 1e-9, "active {active}");

        let third = scan_source(&store, Source::Codex, &env, now + 120, &mut |_| {}).unwrap();
        assert_eq!((third.parsed, third.reused, third.incremental), (0, 1, 0));
        assert_eq!(third.bytes_read, 0);
        assert_eq!(query::summary(&store.load().unwrap(), &spec).unwrap().totals.totals.total_tokens, 16550);

        // Replayed trailing lines keep the checkpoint dedup and do not bill twice.
        let duplicate = format!("{full}{token_append}\n{tool_append}\n");
        fs::write(&path, &duplicate).unwrap();
        let duplicated = scan_source(&store, Source::Codex, &env, now + 150, &mut |_| {}).unwrap();
        assert_eq!(duplicated.incremental, 1);
        let data = store.load().unwrap();
        let summary = query::summary(&data, &spec).unwrap();
        assert_eq!(summary.totals.totals.total_tokens, 16550);
        assert_eq!(summary.totals.totals.conversation_count, 2);
        assert_eq!(data.details.activities.iter().map(|row| row.calls).sum::<u64>(), 2);
        let active: f64 = data.details.sessions.iter().map(|row| row.active_seconds).sum();
        assert!((active - 30.0).abs() < 1e-9, "active {active}");

        // Truncation falls back to a full rebuild and replaces the contribution.
        fs::write(&path, &prefix).unwrap();
        let truncated = scan_source(&store, Source::Codex, &env, now + 180, &mut |_| {}).unwrap();
        assert_eq!((truncated.parsed, truncated.reused, truncated.incremental), (1, 0, 0));
        assert_eq!(query::summary(&store.load().unwrap(), &spec).unwrap().totals.totals.total_tokens, 12300);
        let new_append = format!(
            "{}\n",
            token_count("2026-03-14T01:15:50.000Z", 14000, 8500, 400, 120, 14420, (2000, 500, 100, 20, 2120))
        );
        fs::write(&path, format!("{prefix}{new_append}")).unwrap();
        let resumed = scan_source(&store, Source::Codex, &env, now + 240, &mut |_| {}).unwrap();
        assert_eq!(resumed.incremental, 1);
        let data = store.load().unwrap();
        let summary = query::summary(&data, &spec).unwrap();
        assert_eq!(summary.totals.totals.total_tokens, 14420);
        assert_eq!(summary.totals.totals.input_tokens, 5500);

        // Replacement (larger, different prefix) also rebuilds rather than merging.
        let replacement = [
            json!({"timestamp":"2026-03-14T01:15:00.000Z","type":"session_meta","payload":{"id":"replacement-session","cwd":"C:\\fixtures\\other"}}).to_string(),
            json!({"timestamp":"2026-03-14T01:15:01.000Z","type":"turn_context","payload":{"model":"gpt-replaced","current_date":"2026-03-14"}}).to_string(),
            codex_pad_line(60_000),
            token_count("2026-03-14T01:15:10.000Z", 5000, 0, 100, 0, 5100, (5000, 0, 100, 0, 5100)).to_string(),
        ].join("\n") + "\n";
        assert!(replacement.len() as u64 > fs::metadata(&path).unwrap().len());
        fs::write(&path, &replacement).unwrap();
        let replaced = scan_source(&store, Source::Codex, &env, now + 300, &mut |_| {}).unwrap();
        assert_eq!((replaced.parsed, replaced.reused, replaced.incremental), (1, 0, 0));
        let data = store.load().unwrap();
        let cached = data.cache.get(&Source::Codex).unwrap().files.values().next().unwrap();
        assert_eq!(cached.cursor.as_ref().unwrap().offset, replacement.len() as u64);
        assert_eq!(query::summary(&data, &spec).unwrap().totals.totals.total_tokens, 5100);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn dsh_seq_cursor_reads_appended_lines_and_skips_duplicate_seq() {
        let root = temp_root();
        let dir = root.join(".dsh").join("sessions").join("proj").join("sess");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.v2.jsonl");
        let base = 1_773_457_200_000i64;
        let header = serde_json::json!({"type":"session","version":2,"id":"s-inc","cwd":"F:/Work/Inc","isSeeded":false});
        let model = serde_json::json!({"type":"request/header","seq":1,"time":base-1000,"data":{"header":{"config":{"model":"vendor/dsh-model"}}}});
        let pad = serde_json::json!({"type":"noop","seq":0,"pad":"x".repeat(30_000)});
        let first_msg = serde_json::json!({"type":"assistant/message","seq":2,"time":base,"data":{"message":{"id":"m1"},"usage":{"inputTokens":100,"outputTokens":20,"cacheReadTokens":30,"cacheWriteTokens":40,"reasoningTokens":50}}});
        let prefix = [header, model, pad, first_msg.clone()].into_iter().map(dsh_line).collect::<String>();
        fs::write(&path, &prefix).unwrap();
        let store = Store::at(root.join("usage"));
        let env = ScanEnv::sample(&root);
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS + 3600;
        let first = scan_source(&store, Source::Dsh, &env, now, &mut |_| {}).unwrap();
        assert_eq!((first.parsed, first.reused, first.incremental), (1, 0, 0));
        let cached = store.load().unwrap().cache.get(&Source::Dsh).unwrap().files.values().next().unwrap().clone();
        assert_eq!(cached.cursor.as_ref().unwrap().offset, prefix.len() as u64);
        let data = store.load().unwrap();
        assert_eq!(data.buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 240);
        assert_eq!(data.details.sessions.iter().map(|r| r.totals.total_tokens).sum::<u64>(), 240);

        // Duplicate seq 2 must not be counted again; seq 4 is a live event 60s later.
        let second_msg = serde_json::json!({"type":"assistant/message","seq":4,"time":base+60_000,"data":{"message":{"id":"m2"},"usage":{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}});
        let append = format!("{}{}", dsh_line(first_msg), dsh_line(second_msg));
        let full = format!("{prefix}{append}");
        fs::write(&path, &full).unwrap();
        let second = scan_source(&store, Source::Dsh, &env, now + 60, &mut |_| {}).unwrap();
        assert_eq!((second.parsed, second.reused, second.incremental), (1, 0, 1));
        assert!(second.bytes_read < full.len() as u64, "read {} of {}", second.bytes_read, full.len());
        let data = store.load().unwrap();
        let cached = data.cache.get(&Source::Dsh).unwrap().files.values().next().unwrap();
        assert_eq!(cached.cursor.as_ref().unwrap().offset, full.len() as u64);
        assert_eq!(data.buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 255);
        assert_eq!(data.buckets.iter().map(|b| b.totals.conversation_count).sum::<u64>(), 2);
        assert_eq!(data.details.sessions.iter().map(|r| r.totals.total_tokens).sum::<u64>(), 255);
        let active: f64 = data.details.sessions.iter().map(|r| r.active_seconds).sum();
        assert!((active - 60.0).abs() < 1e-9, "active {active}");

        let third = scan_source(&store, Source::Dsh, &env, now + 120, &mut |_| {}).unwrap();
        assert_eq!((third.parsed, third.reused, third.incremental), (0, 1, 0));
        assert_eq!(store.load().unwrap().buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 255);

        fs::write(&path, &prefix).unwrap();
        let truncated = scan_source(&store, Source::Dsh, &env, now + 180, &mut |_| {}).unwrap();
        assert_eq!((truncated.parsed, truncated.reused, truncated.incremental), (1, 0, 0));
        let data = store.load().unwrap();
        assert_eq!(data.buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 240);
        assert_eq!(data.details.sessions.iter().map(|r| r.active_seconds).sum::<f64>(), 0.0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn dsh_inherited_seed_excluded_from_totals_and_details_across_appends() {
        let root = temp_root();
        let dir = root.join(".dsh").join("sessions").join("proj").join("seed");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.v2.jsonl");
        let base = 1_773_457_200_000i64;
        let header = serde_json::json!({"type":"session","version":2,"id":"s-seed","cwd":"C:\\Work\\Seed","isSeeded":true,"seedLength":3});
        let seed_tool = serde_json::json!({"type":"tool/call","seq":1,"time":base,"data":{"name":"inherited_tool","callId":"x0"}});
        let seed_msg = serde_json::json!({"type":"assistant/message","seq":2,"time":base,"data":{"model":"vendor/parent-model","usage":{"inputTokens":999,"outputTokens":1}}});
        let prefix = [header, seed_tool, seed_msg].into_iter().map(dsh_line).collect::<String>();
        fs::write(&path, &prefix).unwrap();
        let store = Store::at(root.join("usage"));
        let env = ScanEnv::sample(&root);
        let now = time::days_from_civil(2026, 3, 16).unwrap() * time::DAY_SECS + 3600;
        let first = scan_source(&store, Source::Dsh, &env, now, &mut |_| {}).unwrap();
        assert_eq!((first.parsed, first.incremental), (1, 0));
        let data = store.load().unwrap();
        assert_eq!(data.buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 0);
        assert!(data.details.sessions.is_empty());
        assert!(data.details.activities.is_empty());
        assert!(data.cache.get(&Source::Dsh).unwrap().files.values().next().unwrap().cursor.is_some());

        let end_seed = serde_json::json!({"type":"session/end-seed","seq":3,"time":base+1,"data":{"inherited":true}});
        let live = serde_json::json!({"type":"assistant/message","seq":5,"time":base+4,"data":{"message":{"id":"ok"},"model":"vendor/current-model","usage":{"inputTokens":11,"outputTokens":2,"cacheReadTokens":3,"cacheWriteTokens":4,"reasoningTokens":5}}});
        let tool = serde_json::json!({"type":"tool/call","seq":6,"time":base+4,"data":{"name":"read","callId":"oktool"}});
        let append = [end_seed, live, tool].into_iter().map(dsh_line).collect::<String>();
        fs::write(&path, format!("{prefix}{append}")).unwrap();
        let second = scan_source(&store, Source::Dsh, &env, now + 60, &mut |_| {}).unwrap();
        assert_eq!((second.parsed, second.incremental), (1, 1));
        let data = store.load().unwrap();
        let bucket_total: u64 = data.buckets.iter().map(|b| b.totals.total_tokens).sum();
        let detail_total: u64 = data.details.sessions.iter().map(|r| r.totals.total_tokens).sum();
        assert_eq!(bucket_total, 25);
        assert_eq!(detail_total, 25);
        assert_eq!(data.details.activities.len(), 1);
        assert_eq!(data.details.activities[0].name, "read");
        assert_eq!(data.details.activities[0].project_name, "Seed");
        assert_eq!(data.details.sessions[0].project_name, "Seed");

        let inherited_flag = serde_json::json!({"type":"assistant/message","seq":7,"time":base+5,"data":{"inherited":true,"usage":{"inputTokens":777,"outputTokens":1}}});
        fs::write(&path, format!("{prefix}{append}{}", dsh_line(inherited_flag))).unwrap();
        let third = scan_source(&store, Source::Dsh, &env, now + 120, &mut |_| {}).unwrap();
        assert_eq!((third.parsed, third.incremental), (1, 1));
        let data = store.load().unwrap();
        assert_eq!(data.buckets.iter().map(|b| b.totals.total_tokens).sum::<u64>(), 25);
        assert_eq!(data.details.sessions.iter().map(|r| r.totals.total_tokens).sum::<u64>(), 25);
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
