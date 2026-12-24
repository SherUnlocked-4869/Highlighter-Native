//! Serialized under the project mutex. The index is the only commit point.
//! A history file is immutable and addressed by the hash of its project ID
//! and edits. Never infer the latest draft by enumerating the directory.
use super::*;
use crate::sha256::Sha256;
use std::{collections::HashSet, os::windows::fs::MetadataExt};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) const FULL: &str = "录制项目已达容量上限，请归档已移除的项目后重试";
pub(super) const SAVE: &str = "无法保存录制项目记录";
pub(super) const BROKEN: &str = "录制项目记录损坏，已保留原文件";
pub(super) const HISTORY_ERROR: &str = "剪辑历史损坏或缺失，已保留原文件";
pub(super) const EDITS: &str = "RecordingEdits";
pub(super) const ARCHIVES: &str = "RecordingArchive";
pub(super) const LEGACY_LIMIT: &str = "单个项目超出旧版容量，无法完整导出";

#[derive(Default, Debug, Clone, Copy)]
pub struct ProjectCapacity {
    pub count: usize,
    pub bytes: usize,
    pub full: bool,
    pub warning: bool,
    pub split: bool,
    pub discovery_failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRef {
    digest: String,
    count: usize,
}

#[derive(Default, Debug)]
pub(super) struct Source {
    count: usize,
    bytes: usize,
    legacy: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct Split {
    format: u8,
    // Old readers require an array here. An object deliberately makes them
    // fail closed instead of silently saving projects without their edits.
    projects: Metadata,
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    items: Vec<Project>,
}

#[derive(Serialize, Deserialize)]
struct History {
    project: String,
    edits: Vec<ProjectEdit>,
}

impl ProjectStore {
    pub(super) fn capacity(&self, refused: bool) -> ProjectCapacity {
        let count = self.projects.len();
        let bytes = self.source.bytes;
        let full = refused || count >= MAX_PROJECTS || bytes >= STORE_MAX_BYTES;
        ProjectCapacity {
            count,
            bytes,
            full,
            warning: full || count * 5 >= MAX_PROJECTS * 4 || bytes * 5 >= STORE_MAX_BYTES * 4,
            split: bytes > 0 && self.source.legacy.is_none(),
            discovery_failed: false,
        }
    }

    pub(super) fn insert(&mut self, project: Project) -> Result<&mut Project, &'static str> {
        if self.projects.len() >= MAX_PROJECTS {
            return Err(FULL);
        }
        self.projects.push(project);
        Ok(self.projects.last_mut().unwrap())
    }
}

impl Project {
    // Inline libraries remain untouched on a read. Return the same version
    // token to the list and the editor even if another process migrates in
    // between. This token is only attached to the copy leaving the store.
    pub(super) fn describe_inline(&mut self) -> Result<(), &'static str> {
        if self.history.is_none() && !self.edits.is_empty() {
            let bytes = serde_json::to_vec(&History {
                project: self.id.clone(),
                edits: self.edits.clone(),
            })
            .map_err(|_| HISTORY_ERROR)?;
            self.history = Some(HistoryRef {
                count: self.edits.len(),
                digest: digest(&bytes)?,
            });
        }
        Ok(())
    }

    pub fn edit_count(&self) -> usize {
        if self.edits.is_empty() {
            self.history.as_ref().map_or(0, |h| h.count)
        } else {
            self.edits.len()
        }
    }

    pub fn same_edit_version(&self, other: &Project) -> bool {
        self.target().matches(other)
            && self.history == other.history
            && (self.history.is_some() || self.edits == other.edits)
    }

    pub(super) fn hydrate(&mut self, index: &Path) -> Result<(), &'static str> {
        if let Some(reference) = &self.history
            && self.edits.is_empty()
        {
            self.edits = reference.read(index, &self.id)?;
        }
        Ok(())
    }
}

pub(super) fn digest(bytes: &[u8]) -> Result<String, &'static str> {
    let mut hash = Sha256::new()?;
    hash.update(bytes)?;
    Ok(hash
        .finish()?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(super) fn is_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn directory(root: &Path, folder: &str, create: bool) -> Result<PathBuf, &'static str> {
    let dir = root.join(folder);
    if create
        && let Err(e) = fs::create_dir(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(SAVE);
    }
    let meta = fs::symlink_metadata(&dir).map_err(|_| SAVE)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(SAVE);
    }
    Ok(dir)
}

pub(super) fn bounded(path: &Path) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(meta.len().min(STORE_MAX_BYTES as u64) as usize);
    fs::File::open(path)?
        .take(STORE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl HistoryRef {
    pub(super) fn filename(&self) -> String {
        format!("{}.json", self.digest)
    }

    fn read(&self, index: &Path, id: &str) -> Result<Vec<ProjectEdit>, &'static str> {
        if !is_digest(&self.digest) || !(1..=MAX_EDITS).contains(&self.count) {
            return Err(HISTORY_ERROR);
        }
        let dir = directory(index.parent().ok_or(HISTORY_ERROR)?, EDITS, false)
            .map_err(|_| HISTORY_ERROR)?;
        let bytes = bounded(&dir.join(self.filename())).map_err(|_| HISTORY_ERROR)?;
        if bytes.len() > STORE_MAX_BYTES || digest(&bytes)? != self.digest {
            return Err(HISTORY_ERROR);
        }
        let history: History = serde_json::from_slice(&bytes).map_err(|_| HISTORY_ERROR)?;
        if history.project != id || history.edits.len() != self.count {
            return Err(HISTORY_ERROR);
        }
        Ok(history.edits)
    }
}

pub(super) fn read_store(path: &Path) -> Result<ProjectStore, &'static str> {
    let bytes = match bounded(path) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ProjectStore::default()),
        Err(_) => return Err("无法读取录制项目记录"),
    };
    if bytes.len() > STORE_MAX_BYTES {
        return Err("录制项目记录过大，未保存");
    }
    let len = bytes.len();
    let (projects, legacy) = if let Ok(split) = serde_json::from_slice::<Split>(&bytes) {
        if split.format != 2 || split.projects.items.iter().any(|p| !p.edits.is_empty()) {
            return Err(BROKEN);
        }
        (split.projects.items, None)
    } else {
        let old: ProjectStore = serde_json::from_slice(&bytes).map_err(|_| BROKEN)?;
        if old.projects.iter().any(|p| p.history.is_some()) {
            return Err(BROKEN);
        }
        (old.projects, Some(bytes))
    };
    let mut ids = HashSet::new();
    if projects.iter().any(|p| {
        p.id.is_empty()
            || !ids.insert(&p.id)
            || !markers::valid(&p.markers_ms)
            || p.edits.len() > MAX_EDITS
            || p.history
                .as_ref()
                .is_some_and(|r| !is_digest(&r.digest) || !(1..=MAX_EDITS).contains(&r.count))
    }) {
        return Err(BROKEN);
    }
    Ok(ProjectStore {
        source: Source {
            count: projects.len(),
            bytes: len,
            legacy,
        },
        projects,
    })
}

// On migration or retry a complete, byte-identical file can be reused.
// An unrelated or damaged file is never overwritten.
pub(super) fn put_once(path: &Path, bytes: &[u8]) -> Result<bool, &'static str> {
    let fresh = !path.try_exists().map_err(|_| SAVE)?;
    if fresh {
        publication::atomic_write(path, bytes, false).map_err(|_| SAVE)?;
    }
    if bounded(path).map_err(|_| SAVE)? != bytes {
        return Err(SAVE);
    }
    Ok(fresh)
}

pub(super) fn legacy_row(project: &Project) -> Result<Vec<u8>, &'static str> {
    let mut full = project.clone();
    full.history = None;
    let bytes = serde_json::to_vec(&full).map_err(|_| SAVE)?;
    if bytes.len() + br#"{"projects":[]}"#.len() > STORE_MAX_BYTES {
        return Err(LEGACY_LIMIT);
    }
    Ok(bytes)
}

pub(super) fn prepare(
    store: &ProjectStore,
) -> Result<(Vec<u8>, Vec<(String, Vec<u8>)>), &'static str> {
    // Some previous builds allowed a 1001st entry. Keep existing projects
    // accessible, and permit updates or explicit archival, never further growth.
    if store.projects.len() > MAX_PROJECTS.max(store.source.count) {
        return Err(FULL);
    }
    let mut items = store.projects.clone();
    let mut files = Vec::new();
    for p in &mut items {
        if p.edits.is_empty() {
            continue;
        }
        if p.edits.len() > MAX_EDITS {
            return Err(FULL);
        }
        legacy_row(p)?;
        let history = History {
            project: p.id.clone(),
            edits: std::mem::take(&mut p.edits),
        };
        let bytes = serde_json::to_vec(&history).map_err(|_| SAVE)?;
        if bytes.len() > STORE_MAX_BYTES {
            return Err(FULL);
        }
        let reference = HistoryRef {
            digest: digest(&bytes)?,
            count: history.edits.len(),
        };
        files.push((reference.filename(), bytes));
        p.history = Some(reference);
    }
    let bytes = serde_json::to_vec(&Split {
        format: 2,
        projects: Metadata { items },
    })
    .map_err(|_| SAVE)?;
    if bytes.len() > STORE_MAX_BYTES {
        return Err(FULL);
    }
    Ok((bytes, files))
}

pub(super) fn write_store(path: &Path, store: &ProjectStore) -> Result<(), &'static str> {
    commit(path, store, |bytes| {
        publication::atomic_write(path, bytes, true).map_err(|_| SAVE)
    })
}

pub(super) fn commit(
    path: &Path,
    store: &ProjectStore,
    publish: impl FnOnce(&[u8]) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let root = path.parent().ok_or(SAVE)?;
    let (bytes, files) = prepare(store)?;
    if let Some(original) = &store.source.legacy {
        let dir = directory(root, ARCHIVES, true)?;
        let name = format!("original-{}.json", digest(original)?);
        put_once(&dir.join(name), original)?;
    }
    if files.is_empty() {
        return publish(&bytes);
    }
    let dir = directory(root, EDITS, true)?;
    let mut created = Vec::new();
    let result = (|| {
        for (name, content) in &files {
            let dest = dir.join(name);
            if put_once(&dest, content)? {
                created.push((dest, content));
            }
        }
        publish(&bytes)
    })();
    if result.is_err() {
        for (dest, content) in created {
            if bounded(&dest).is_ok_and(|seen| seen == *content) {
                let _ = fs::remove_file(dest);
            }
        }
    } else {
        // Every reader holds the same mutex until it has loaded its history.
        // Only retire the exact replaced version, after committing its successor.
        for p in &store.projects {
            if !p.edits.is_empty()
                && let Some(old) = &p.history
                && !files.iter().any(|(name, _)| *name == old.filename())
                && old.read(path, &p.id).is_ok()
            {
                let _ = fs::remove_file(dir.join(old.filename()));
            }
        }
    }
    result
}

pub fn load_project_for_edit(target: &ProjectTarget) -> Result<Project, &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    let index = projects_file()?;
    let mut store = read_store(&index)?;
    let project = target.find_mut(&mut store)?;
    if project.removed {
        return Err("项目已变更，请重新打开后编辑");
    }
    project.hydrate(&index)?;
    project.describe_inline()?;
    if project.latest_plan().is_some() && latest_edit_plan(project).is_none() {
        return Err(HISTORY_ERROR);
    }
    Ok(project.clone())
}
