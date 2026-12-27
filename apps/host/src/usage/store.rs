//! Native-managed usage data under `<data root>/usage/`. The ledger, per-file
//! parser cache, source status and detail index are one atomically replaced
//! document; imported snapshots live in a separate file.
use super::details::{ActivityRow, DetailStatus, DetailsIndex, SessionBucket};
use super::time;
use super::types::{Bucket, PriceVersion, Source, SourceState, SourceStatus, Totals};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(super) const DATA_FILE: &str = "usage.json";
pub(super) const BACKUP_FILE: &str = "usage.json.bak";
pub(super) const SNAPSHOT_FILE: &str = "snapshots.json";
const DATA_VERSION: u32 = 1;
const MAX_DATA_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;

// The ledger lock also tracks the currently authorized scan per directory.
// A clear or a newer scan revokes an in-flight result, even on the very
// first scan when no on-disk revision exists yet.
static LOCK: Mutex<BTreeMap<PathBuf, Arc<()>>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Io,
    Corrupt,
    TooLarge,
    Changed,
}

impl StoreError {
    pub fn message(self) -> &'static str {
        match self {
            StoreError::Io => "无法写入用量数据，请检查软件数据目录权限。",
            StoreError::Corrupt => "本地用量数据库损坏，无法读取。",
            StoreError::TooLarge => "本地用量数据超过大小上限。",
            StoreError::Changed => "用量数据已更改，本次扫描结果已丢弃。",
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(_: std::io::Error) -> Self { StoreError::Io }
}

/// Incremental parser cursor for one append-only plain-text source log.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FileCursor {
    /// Consumed newline-terminated prefix length in bytes.
    pub offset: u64,
    /// Digests of the head, middle and tail verification windows of the prefix.
    pub head: String,
    pub mid: String,
    pub tail: String,
    /// Source-specific parser continuation state.
    pub state: Option<serde_json::Value>,
}

/// Per-file parser cache. A file is reparsed only when its size or mtime
/// changes, and its contribution is replaced (never added twice). Append-only
/// plain JSONL sources also keep a cursor so only appended bytes are parsed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CachedFile {
    pub stamp: String,
    pub buckets: Vec<Bucket>,
    pub sessions: Vec<SessionBucket>,
    pub activities: Vec<ActivityRow>,
    pub partial: bool,
    pub cursor: Option<FileCursor>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceCache {
    /// Keyed by a digest of the absolute path, never by the raw path.
    pub files: BTreeMap<String, CachedFile>,
    /// Hashed session id -> title discovered outside the log (Codex index).
    pub titles: BTreeMap<String, String>,
    pub titles_stamp: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageData {
    pub version: u32,
    pub buckets: Vec<Bucket>,
    pub sources: BTreeMap<Source, SourceStatus>,
    pub cache: BTreeMap<Source, SourceCache>,
    pub details: DetailsIndex,
    pub prices: Vec<PriceVersion>,
    pub last_scan_at: Option<i64>,
    pub detail_scan_at: Option<i64>,
}

impl Default for UsageData {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            buckets: Vec::new(),
            sources: BTreeMap::new(),
            cache: BTreeMap::new(),
            details: DetailsIndex::default(),
            prices: Vec::new(),
            last_scan_at: None,
            detail_scan_at: None,
        }
    }
}

impl UsageData {
    pub fn totals(&self) -> Totals {
        let mut out = Totals::default();
        for bucket in &self.buckets { out.add(&bucket.totals); }
        out
    }

    /// Rebuild the canonical ledger in hour, source and model order.
    fn rebuild_buckets(&mut self) {
        let mut merged: BTreeMap<(i64, Source, &str), Bucket> = BTreeMap::new();
        for (&source, cache) in &self.cache {
            for bucket in cache.files.values().flat_map(|file| &file.buckets) {
                if bucket.source != source { continue; }
                merged.entry((bucket.hour_start, source, &bucket.model))
                    .and_modify(|existing| {
                        existing.totals.add(&bucket.totals);
                        if existing.usage_precision.as_deref() != Some("exact") {
                            existing.usage_precision.clone_from(&bucket.usage_precision);
                        }
                    })
                    .or_insert_with(|| bucket.clone());
            }
        }
        self.buckets = merged.into_values().collect();
    }

    /// Enforce the 24-month retention boundary on cached contributions and the
    /// derived ledger/details. The boundary is the first day of the UTC month
    /// 24 months before the current UTC month, matching the original store.
    pub fn prune_before(&mut self, cutoff: i64) {
        for cache in self.cache.values_mut() {
            for file in cache.files.values_mut() {
                file.buckets.retain(|b| b.hour_start >= cutoff);
                file.sessions.retain(|r| r.hour_start >= cutoff);
                file.activities.retain(|r| r.hour_start >= cutoff);
            }
        }
        self.rebuild_buckets();
        self.rebuild_details();
    }

    /// Rebuild the detail index from the cached per-file detail rows.
    pub(super) fn rebuild_details(&mut self) {
        // Keep keys borrowed from the cache and copy only the first occurrence.
        // File order determines the winning display labels when sessions overlap.
        let mut sessions = BTreeMap::new();
        let mut activities = BTreeMap::new();
        let mut status = BTreeMap::new();
        for (&source, cache) in &self.cache {
            let mut state = DetailStatus::Ready;
            for file in cache.files.values() {
                if file.partial { state = DetailStatus::Partial; }
                for row in &file.sessions {
                    let key = (row.source, &row.session, &row.project, &row.model, row.hour_start);
                    let indexed = cache.titles.get(&row.session);
                    sessions.entry(key).and_modify(|existing: &mut SessionBucket| {
                        existing.totals.add(&row.totals);
                        existing.first_at = if existing.first_at == 0 { row.first_at } else { existing.first_at.min(row.first_at) };
                        existing.last_at = existing.last_at.max(row.last_at);
                        existing.active_seconds += row.active_seconds;
                        let title = indexed.unwrap_or(&row.title);
                        if !title.is_empty() { existing.title.clone_from(title); }
                        if !row.project_name.is_empty() { existing.project_name.clone_from(&row.project_name); }
                    }).or_insert_with(|| {
                        let mut result = row.clone();
                        if let Some(title) = indexed { result.title.clone_from(title); }
                        result
                    });
                }
                for row in &file.activities {
                    let key = (row.source, &row.session, &row.project, &row.model, row.hour_start, &row.kind, &row.name);
                    activities.entry(key).and_modify(|existing: &mut ActivityRow| {
                        existing.calls = existing.calls.saturating_add(row.calls);
                        existing.last_at = existing.last_at.max(row.last_at);
                        if existing.project_name.is_empty() { existing.project_name.clone_from(&row.project_name); }
                    }).or_insert_with(|| row.clone());
                }
            }
            status.insert(source, state);
        }
        self.details = DetailsIndex {
            sessions: sessions.into_values().collect(),
            activities: activities.into_values().collect(),
            status,
        };
        self.restore_detail_failures();
        self.detail_scan_at = Some(time::now_epoch());
    }

    // A failed discovery, a new unreadable log or a broken title index
    // has no cached file to carry its partial bit. Older ledgers may have
    // lost this status during a subsequent source rebuild.
    pub(super) fn restore_detail_failures(&mut self) {
        for (&source, status) in &self.sources {
            if matches!(status.state, SourceState::Unreadable | SourceState::Error)
                || status.last_error.is_some() || status.detail.as_deref() == Some("partial")
            {
                self.details.status.insert(source, DetailStatus::Partial);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

fn safe_dir(path: &Path) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        match fs::create_dir_all(parent) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn read_limited(path: &Path, max: u64) -> Result<Option<Vec<u8>>, StoreError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let size = file.metadata()?.len();
    read_payload(file, size, max).map(Some)
}

fn read_payload(input: impl Read, size: u64, max: u64) -> Result<Vec<u8>, StoreError> {
    if size > max { return Err(StoreError::TooLarge); }
    // The file may grow after the metadata read. Probe one byte beyond the
    // budget on the same handle before decoding it or rotating a backup.
    let mut bytes = Vec::with_capacity(size as usize + 1);
    input.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max { return Err(StoreError::TooLarge); }
    Ok(bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = path.with_added_extension("tmp");
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(Into::into)
}

impl Store {
    pub fn at(dir: PathBuf) -> Self { Self { dir } }

    /// Size of the Native-managed usage files (ledger, fallback copy and
    /// imported snapshots). Source CLI logs are never included.
    pub fn data_size_bytes(&self) -> u64 {
        ["usage.json", "usage.json.bak", "snapshots.json"]
            .iter()
            .filter_map(|name| fs::metadata(self.dir.join(name)).ok())
            .map(|meta| meta.len())
            .sum()
    }

    pub fn default_store() -> Result<Self, StoreError> {
        let root = crate::settings::data_root().map_err(|_| StoreError::Io)?;
        Ok(Self { dir: root.join("usage") })
    }

    pub fn dir(&self) -> &Path { &self.dir }

    pub fn load(&self) -> Result<UsageData, StoreError> {
        let _guard = LOCK.lock().map_err(|_| StoreError::Io)?;
        self.load_unlocked().map(|(data, _)| data)
    }

    // Only a validated primary may become the next backup. Keep the exact
    // bytes we decoded instead of reopening a possibly changed file.
    fn load_unlocked(&self) -> Result<(UsageData, Option<Vec<u8>>), StoreError> {
        let mut present = false;
        for name in [DATA_FILE, BACKUP_FILE] {
            let Some(bytes) = read_limited(&self.dir.join(name), MAX_DATA_BYTES)? else { continue };
            present = true;
            let Ok(mut data) = serde_json::from_slice::<UsageData>(&bytes) else { continue };
            if data.version > DATA_VERSION { return Err(StoreError::Corrupt); }
            data.version = DATA_VERSION;
            data.restore_detail_failures();
            return Ok((data, (name == DATA_FILE).then_some(bytes)));
        }
        if present { Err(StoreError::Corrupt) } else { Ok((UsageData::default(), None)) }
    }

    pub fn save(&self, data: &UsageData) -> Result<(), StoreError> {
        let mut scans = LOCK.lock().map_err(|_| StoreError::Io)?;
        let (_, primary) = self.load_unlocked()?;
        self.save_unlocked(data, primary)?;
        scans.remove(&self.dir);
        Ok(())
    }

    fn save_unlocked(&self, data: &UsageData, primary: Option<Vec<u8>>) -> Result<(), StoreError> {
        if data.version > DATA_VERSION { return Err(StoreError::Corrupt); }
        safe_dir(&self.dir)?;
        let bytes = serde_json::to_vec(data).map_err(|_| StoreError::Io)?;
        if bytes.len() as u64 > MAX_DATA_BYTES { return Err(StoreError::TooLarge); }
        if let Some(previous) = primary {
            write_atomic(&self.dir.join(BACKUP_FILE), &previous)?;
        }
        write_atomic(&self.dir.join(DATA_FILE), &bytes)
    }

    pub fn update<R>(&self, f: impl FnOnce(&mut UsageData) -> Result<R, StoreError>) -> Result<R, StoreError> {
        let _guard = LOCK.lock().map_err(|_| StoreError::Io)?;
        let (mut data, primary) = self.load_unlocked()?;
        let result = f(&mut data)?;
        self.save_unlocked(&data, primary)?;
        Ok(result)
    }

    // Discovery, parsing, pruning and aggregation all run outside LOCK.
    // Reuse the validated bytes for backup when the identity is unchanged.
    pub(super) fn scan<R>(&self, collect: impl FnOnce(&mut UsageData) -> R) -> Result<R, StoreError> {
        let ticket = Arc::new(());
        let (mut data, mut primary, revision) = {
            let mut scans = LOCK.lock().map_err(|_| StoreError::Io)?;
            let revision = self.revision();
            let (data, primary) = self.load_unlocked()?;
            scans.insert(self.dir.clone(), ticket.clone());
            (data, primary, revision)
        };
        let original = (data.sources.clone(), data.last_scan_at, data.detail_scan_at);
        let report = collect(&mut data);
        let mut scans = LOCK.lock().map_err(|_| StoreError::Io)?;
        if !scans.get(&self.dir).is_some_and(|active| Arc::ptr_eq(active, &ticket)) {
            return Err(StoreError::Changed);
        }
        scans.remove(&self.dir);
        if revision.is_none() || self.revision() != revision {
            // A price edit can commit during discovery. A different scan
            // or externally cleared ledger cannot be merged safely.
            let (latest, bytes) = self.load_unlocked()?;
            if (latest.sources, latest.last_scan_at, latest.detail_scan_at) != original {
                return Err(StoreError::Changed);
            }
            data.prices = latest.prices;
            primary = bytes;
        }
        self.save_unlocked(&data, primary)?;
        Ok(report)
    }

    pub fn clear_usage(&self) -> Result<(), StoreError> {
        let mut scans = LOCK.lock().map_err(|_| StoreError::Io)?;
        let (data, _) = self.load_unlocked()?;
        // Do not rotate the very data we are clearing. Keep the lock until
        // the old backup and imported snapshots have also been removed.
        self.save_unlocked(&UsageData { prices: data.prices, ..Default::default() }, None)?;
        scans.remove(&self.dir);
        for name in [BACKUP_FILE, SNAPSHOT_FILE] {
            match fs::remove_file(self.dir.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub fn snapshots_raw(&self) -> Result<Option<Vec<u8>>, StoreError> {
        let _guard = LOCK.lock().map_err(|_| StoreError::Io)?;
        read_limited(&self.dir.join(SNAPSHOT_FILE), MAX_SNAPSHOT_BYTES)
    }

    /// Check the latest snapshot list and publish its replacement under one
    /// lock. Returning None skips the write for an idempotent import.
    pub(super) fn update_snapshots<R, E: From<StoreError>>(
        &self, change: impl FnOnce(Option<Vec<u8>>) -> Result<(R, Option<Vec<u8>>), E>,
    ) -> Result<R, E> {
        let _guard = LOCK.lock().map_err(|_| StoreError::Io)?;
        let path = self.dir.join(SNAPSHOT_FILE);
        let (result, replacement) = change(read_limited(&path, MAX_SNAPSHOT_BYTES)?)?;
        if let Some(bytes) = replacement {
            if bytes.len() as u64 > MAX_SNAPSHOT_BYTES { return Err(StoreError::TooLarge.into()); }
            safe_dir(&self.dir)?;
            write_atomic(&path, &bytes)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::types::Bucket;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("highlighter-store-test-{}-{serial}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_rebuild_prunes_cached_rows_and_merges_only_matching_source_and_hour() {
        let mut data = UsageData::default();
        for source in [Source::Dsh, Source::Codex] {
            for id in ["a", "b"] {
                let mut file = CachedFile::default();
                for hour_start in [0, 1800, 3600] {
                    let totals = Totals { total_tokens: 3, ..Default::default() };
                    file.buckets.push(Bucket {
                        source, model: "fixture".into(), hour_start, totals,
                        usage_precision: (id == "a").then(|| "exact".to_owned()),
                    });
                    file.sessions.push(SessionBucket {
                        source, session: "same".into(), hour_start, totals, ..Default::default()
                    });
                    file.activities.push(ActivityRow {
                        source, session: "same".into(), hour_start, calls: 1, ..Default::default()
                    });
                }
                data.cache.entry(source).or_default().files.insert(id.into(), file);
            }
        }
        for _ in 0..2 {
            data.prune_before(1800);
            assert_eq!(data.buckets.len(), 4);
            assert_eq!(data.buckets[0].source, Source::Codex);
            assert_eq!(data.buckets[1].source, Source::Dsh);
            assert_eq!(data.buckets[2].hour_start, 3600);
            assert!(data.buckets.iter().all(|b| b.hour_start >= 1800 && b.totals.total_tokens == 6
                && b.usage_precision.as_deref() == Some("exact")));
            assert_eq!(data.details.sessions.len(), 4);
            assert!(data.details.sessions.iter().all(|r| r.totals.total_tokens == 6));
            assert_eq!(data.details.activities.len(), 4);
            assert!(data.details.activities.iter().all(|r| r.calls == 2));
            for file in data.cache.values().flat_map(|s| s.files.values()) {
                assert_eq!((file.buckets.len(), file.sessions.len(), file.activities.len()), (2, 2, 2));
            }
        }
    }

    #[test]
    fn overlapping_files_keep_title_precedence_and_activity_identity() {
        let mut data = UsageData::default();
        let source = Source::Codex;
        let cache = data.cache.entry(source).or_default();
        cache.titles.insert("indexed".into(), "Index".into());
        for (i, name) in ["A", "B", ""].into_iter().enumerate() {
            let file = cache.files.entry(i.to_string()).or_default();
            for session in ["indexed", "plain"] {
                file.sessions.push(SessionBucket {
                    source, session: session.into(), title: name.into(), project_name: name.into(),
                    first_at: [0, 8, 6][i], last_at: [2, 14, 9][i], active_seconds: 1.5,
                    ..Default::default()
                });
            }
            for (kind, action) in [("tool", "x"), ("tool", "y"), ("skill", "x")] {
                file.activities.push(ActivityRow {
                    source, session: "plain".into(), project_name: name.into(),
                    kind: kind.into(), name: action.into(), calls: [u64::MAX - 1, 1, 3][i],
                    last_at: [2, 14, 9][i], ..Default::default()
                });
            }
        }
        data.rebuild_details();
        let rows = &data.details.sessions;
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].title.as_str(), rows[1].title.as_str()), ("Index", "B"));
        assert!(rows.iter().all(|r| r.project_name == "B"
            && (r.first_at, r.last_at, r.active_seconds) == (6, 14, 4.5)));
        assert_eq!(data.details.activities.len(), 3);
        assert!(data.details.activities.iter().all(|r| r.project_name == "A"
            && r.last_at == 14 && r.calls == u64::MAX));
        assert_eq!(data.cache[&source].files["0"].sessions[0].title, "A");
    }

    #[test]
    fn ledger_and_snapshot_reads_bound_growth_after_stat() {
        let mut input = std::io::repeat(1).take(128);
        assert_eq!(read_payload(&mut input, 17, 16), Err(StoreError::TooLarge));
        assert_eq!(input.limit(), 128);
        assert_eq!(read_payload(&mut input, 3, 16), Err(StoreError::TooLarge));
        assert_eq!(input.limit(), 128 - 17);
        assert_eq!(read_payload(&b"xxxx"[..], 1, 4).unwrap(), b"xxxx");
        assert_eq!(read_payload(&b"x"[..], 4, 4).unwrap(), b"x");
    }

    #[test]
    fn failed_update_after_recovery_preserves_last_readable_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir();
        let store = Store::at(dir.clone());
        let good = UsageData { last_scan_at: Some(100), ..Default::default() };
        store.save(&good).unwrap();
        store.save(&good).unwrap();
        let main = dir.join(DATA_FILE);
        let backup = dir.join(BACKUP_FILE);
        let prior = fs::read(&backup).unwrap();
        fs::write(&main, b"damaged").unwrap();
        assert_eq!(store.load().unwrap().last_scan_at, Some(100));
        let guard = fs::File::options().read(true).share_mode(1).open(&main).unwrap();
        let change = |data: &mut UsageData| { data.last_scan_at = Some(200); Ok(()) };
        assert_eq!(store.update(change), Err(StoreError::Io));
        drop(guard);
        assert_eq!(fs::read(&backup).unwrap(), prior);
        assert_eq!(store.load().unwrap().last_scan_at, Some(100));
        store.update(change).unwrap();
        assert_eq!(store.load().unwrap().last_scan_at, Some(200));
        assert_eq!(fs::read(&backup).unwrap(), prior);
        fs::write(&main, b"damaged again").unwrap();
        store.save(&good).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), prior);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_backup_rotation_leaves_both_generations_intact() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir();
        let store = Store::at(dir.clone());
        for value in [100, 200] {
            store.save(&UsageData { last_scan_at: Some(value), ..Default::default() }).unwrap();
        }
        let backup = dir.join(BACKUP_FILE);
        let prior = fs::read(&backup).unwrap();
        let guard = fs::File::options().read(true).share_mode(1).open(&backup).unwrap();
        assert_eq!(store.update(|data| { data.last_scan_at = Some(300); Ok(()) }), Err(StoreError::Io));
        drop(guard);
        assert_eq!(fs::read(&backup).unwrap(), prior);
        assert_eq!(store.load().unwrap().last_scan_at, Some(200));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clear_removes_ledger_backup_and_snapshots() {
        let dir = temp_dir();
        let store = Store::at(dir.clone());
        let data = UsageData {
            buckets: vec![Bucket { source: Source::Codex, model: "m".into(), hour_start: 1_700_000_000, totals: Totals { total_tokens: 7, ..Default::default() }, usage_precision: None }],
            ..Default::default()
        };
        store.save(&data).unwrap();
        store.save(&data).unwrap();
        assert!(dir.join("usage.json.bak").exists());
        store.update_snapshots(|_| Ok::<_, StoreError>(((), Some(b"[]".to_vec())))).unwrap();
        assert!(dir.join("snapshots.json").exists());
        store.clear_usage().unwrap();
        assert!(!dir.join("usage.json.bak").exists());
        assert!(!dir.join("snapshots.json").exists());
        assert!(store.load().unwrap().buckets.is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
