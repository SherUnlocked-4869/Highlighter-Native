//! Persistent recording project history, media probing, thumbnails and the
//! frame-streaming player session used by the built-in preview.
use super::*;
use serde::{Deserialize, Serialize};
#[cfg(test)]
mod audio_tests;
#[cfg(test)]
mod storage_tests;
mod store;
mod frames;
mod steps;
pub use steps::{StepExport, StepProof, StepSpec};
pub use frames::{FramePoint, FrameSource};
mod archive;
mod relocate;
pub(crate) use relocate::preserve_projects;
pub use store::{HistoryRef, ProjectCapacity, load_project_for_edit};
pub use archive::{archive_removed_project, export_legacy_projects};
use store::{read_store, write_store};
mod deletion;
pub use deletion::{Deletion, delete_project_media};
use std::{
    io::Read,
    process::Child,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const STORE_FILE: &str = "recording-projects.json";
const STORE_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PROJECTS: usize = 1000;
const MAX_EDITS: usize = 200;
const PROJECT_LOCK_MS: u32 = 3000;
pub const MIX_CONFIRMATION: &str = tracks::CONFIRM;
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
static NEXT_PROJECT_ID: AtomicU64 = AtomicU64::new(1);
static FFMPEG_CACHE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEdit {
    pub id: String,
    pub kind: String,
    pub created_at: u64,
    pub note: String,
    #[serde(default)]
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextAnnotation {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdleSuggestion {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportAudio {
    pub expected_tracks: u8,
    pub mixed_audio: bool,
    pub allow_original: bool,
    pub mute: bool,
    pub volume_percent: u32,
    pub system_mute: bool,
    pub system_volume_percent: u32,
    pub microphone_mute: bool,
    pub microphone_volume_percent: u32,
    pub system_track: String,
    pub microphone_track: String,
}

fn default_volume() -> u32 {
    100
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditData {
    #[serde(default)]
    pub clips: Option<Vec<Clip>>,
    #[serde(default)]
    pub options: ExportOptions,
    pub trim_start_ms: u64,
    pub trim_end_ms: u64,
    pub mute: bool,
    pub volume_percent: u32,
    #[serde(default)]
    pub system_mute: bool,
    #[serde(default = "default_volume")]
    pub system_volume_percent: u32,
    #[serde(default)]
    pub microphone_mute: bool,
    #[serde(default = "default_volume")]
    pub microphone_volume_percent: u32,
    #[serde(default)]
    pub annotations: Vec<TextAnnotation>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub last_export: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub modified_at: u64,
    #[serde(default)]
    pub duration_ms: u64,
    /// Ordered source times, independent of edit history and export options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers_ms: Vec<u64>,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub tracks: Vec<String>,
    #[serde(default)]
    pub system_track: String,
    #[serde(default)]
    pub microphone_track: String,
    #[serde(default = "default_project_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_tracks: Option<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub track_warning: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_errors: Option<[Option<String>; 2]>,
    #[serde(default)]
    pub pending_track_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<HistoryRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<ProjectEdit>,
    #[serde(default)]
    pub removed: bool,
    #[serde(skip)]
    pub missing: bool,
    #[serde(skip)]
    pub bytes: u64,
}

/// Recovery can reuse an interrupted project's ID for a different media file.
/// Check the target again under the index lock before applying a queued write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectTarget {
    pub id: String,
    pub path: String,
    pub session_id: String,
}

impl ProjectTarget {
    pub fn matches(&self, project: &Project) -> bool {
        self.id == project.id && self.path == project.path && self.session_id == project.session_id
    }

    fn find_mut<'a>(&self, store: &'a mut ProjectStore) -> Result<&'a mut Project, &'static str> {
        store.projects.iter_mut().find(|p| self.matches(p))
            .ok_or("项目已变更，请重新打开后编辑")
    }
}

impl Project {
    pub fn target(&self) -> ProjectTarget {
        ProjectTarget {
            id: self.id.clone(),
            path: self.path.clone(),
            session_id: self.session_id.clone(),
        }
    }

    fn record_recovery(&mut self, now: u64) {
        self.push_edit(ProjectEdit {
            id: unique_id(&[]),
            kind: "recovered".to_owned(),
            created_at: now,
            note: self.name.clone(),
            data: String::new(),
        });
    }

    pub fn latest_plan(&self) -> Option<&ProjectEdit> {
        self.edits.iter().rev().find(|edit| edit.kind == "trim-audio")
    }

    /// Also used by the editor after the write commits, so its bounded cache
    /// and the on-disk history coalesce a draft in exactly the same way.
    pub fn apply_saved_plan(&mut self, edit: ProjectEdit, draft: bool) {
        if self.latest_plan().is_some_and(|e| e.id == edit.id) {
            return;
        }
        if draft && self.edits.last().is_some_and(|e| e.kind == "trim-audio") {
            self.edits.pop();
        }
        self.push_edit(edit);
    }

    fn push_edit(&mut self, edit: ProjectEdit) {
        self.modified_at = edit.created_at;
        self.edits.push(edit);
        // A long run of export/recovery events must not evict the only
        // saved edit plan (including its mute choices).
        while self.edits.len() > MAX_EDITS {
            let keep_first = self.edits.iter().rposition(|e| e.kind == "trim-audio") == Some(0);
            self.edits.remove(usize::from(keep_first));
        }
    }

    fn check_baseline(&self, baseline: Option<&str>) -> Result<(), &'static str> {
        if self.latest_plan().map(|edit| edit.id.as_str()) != baseline || self.removed {
            return Err("项目已变更，请重新打开后编辑");
        }
        Ok(())
    }
}

fn default_project_status() -> String {
    "saved".to_owned()
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectStore {
    projects: Vec<Project>,
    #[serde(skip)]
    source: store::Source,
}

struct ProjectLock(windows_sys::Win32::Foundation::HANDLE);
impl Drop for ProjectLock {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
fn lock_with_timeout(timeout: u32) -> Result<ProjectLock, &'static str> {
    lock_named("Local\\Highlighter.Native.RecordingProjects", timeout)
}
fn lock_named(name: &str, timeout: u32) -> Result<ProjectLock, &'static str> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let handle = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(null_mut(), 0, name.as_ptr())
    };
    if handle.is_null() {
        return Err("无法锁定录制项目记录");
    }
    let wait =
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(handle, timeout) };
    if wait != 0 && wait != 0x80 {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
        return Err("录制项目记录正忙，请稍后再试");
    }
    Ok(ProjectLock(handle))
}
fn now_ms() -> u64 {
    system_time_ms(SystemTime::now())
}
fn system_time_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}
fn projects_file() -> Result<PathBuf, &'static str> {
    let root = crate::settings::data_root().map_err(|_| "无法访问软件数据目录")?;
    fs::create_dir_all(&root).map_err(|_| "无法创建软件数据目录")?;
    Ok(root.join(STORE_FILE))
}
pub(super) fn unique_id(existing: &[Project]) -> String {
    loop {
        let counter = NEXT_PROJECT_ID.fetch_add(1, Ordering::Relaxed);
        let id = format!("rec-{:x}-{:x}-{:x}", now_ms(), std::process::id(), counter);
        if existing.iter().all(|project| project.id != id) {
            return id;
        }
    }
}
fn legacy_id(path: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_lowercase().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("legacy-{hash:016x}")
}
pub fn tracks_from_mask(mask: u8) -> Vec<String> {
    let mut tracks = Vec::new();
    if mask & 1 != 0 {
        tracks.push("system".to_owned());
    }
    if mask & 2 != 0 {
        tracks.push("microphone".to_owned());
    }
    tracks
}
fn parse_hms_ms(text: &str) -> Option<u64> {
    let mut parts = text.trim().split(':');
    let hours: u64 = parts.next()?.trim().parse().ok()?;
    let minutes: u64 = parts.next()?.trim().parse().ok()?;
    let seconds: f64 = parts.next()?.trim().parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some(((hours * 3600 + minutes * 60) as f64 * 1000.0 + seconds * 1000.0).round() as u64)
}
fn parse_ffmpeg_info(stderr: &str) -> (u64, Vec<String>) {
    let mut duration_ms = 0u64;
    let mut audio_streams = 0usize;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Duration:") {
            let time = rest.trim().split(',').next().unwrap_or("").trim();
            if let Some(ms) = parse_hms_ms(time) {
                duration_ms = ms;
            }
        }
        if trimmed.contains("Stream #") && trimmed.contains("Audio:") {
            audio_streams += 1;
        }
    }
    let tracks = if audio_streams > 0 {
        vec!["audio".to_owned()]
    } else {
        Vec::new()
    };
    (duration_ms, tracks)
}
pub(super) fn media_ffmpeg() -> Result<PathBuf, &'static str> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("HIGHLIGHTER_TEST_FFMPEG") {
        return Ok(path.into());
    }
    let cache = FFMPEG_CACHE.get_or_init(|| Mutex::new(None));
    if let Some(path) = cache.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(path);
    }
    let path = find_ffmpeg(None).map_err(error_key)?;
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
    Ok(path)
}
fn probe_media(ffmpeg: Option<&Path>, path: &Path) -> (u64, Vec<String>) {
    let Some(ffmpeg) = ffmpeg else {
        return (0, Vec::new());
    };
    let bytes = media_output(
        Command::new(ffmpeg).args(["-hide_banner", "-i"]).arg(path),
        true,
        5,
        512 * 1024,
    )
    .unwrap_or_default();
    parse_ffmpeg_info(&String::from_utf8_lossy(&bytes))
}
fn valid_media_path(target: &str) -> Result<PathBuf, &'static str> {
    let value = target.trim();
    if value.is_empty() || value.contains('\0') {
        return Err("无效的文件路径");
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err("无效的文件路径");
    }
    if !path.is_file() {
        return Err("录制文件已缺失");
    }
    Ok(path)
}
fn visible_recording_files(settings: &RecordingSettings) -> Vec<(PathBuf, SystemTime)> {
    let dir = output_dir(settings);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if !visible_recording_name(path.file_name()?.to_str()?) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || meta.len() == 0 {
                return None;
            }
            Some((path, meta.modified().ok()?))
        })
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.truncate(200);
    files
}

/// List project history, adding untracked MP4 and WebM recordings in the current
/// output folder as stable legacy projects. Missing media is flagged at read
/// time so a deleted or moved file is visible without losing the project id.
pub fn list_projects(settings: &RecordingSettings) -> Result<Vec<Project>, &'static str> {
    list_projects_with_capacity(settings).map(|(items, _)| items)
}

#[cfg(test)]
pub(super) fn read_test_projects(path: &Path) -> Vec<Project> {
    let mut store = read_store(path).unwrap();
    for project in &mut store.projects {
        project.hydrate(path).unwrap();
        project.history = None;
    }
    store.projects
}

pub fn pending_published_outputs(settings: &RecordingSettings) -> Vec<String> {
    let dir = output_dir(settings);
    [RECOVERY_DIR, RECORDING_TMP_DIR].into_iter()
        .flat_map(|folder| pending_sessions_in(&dir.join(folder)))
        .filter_map(|session| publication::published_output(&session, &dir))
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

pub fn list_projects_with_capacity(settings: &RecordingSettings) -> Result<(Vec<Project>, ProjectCapacity), &'static str> {
    let candidates = visible_recording_files(settings);
    let pending = recovery_pending(settings);
    let (mut store, capacity) = {
        let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
        discover_projects(&projects_file()?, candidates, pending)?
    };
    // Hide non-recordings imported by older versions without rewriting their metadata.
    store
        .projects
        .retain(|p| p.status != "legacy" || native_file(&p.path));
    for project in &mut store.projects {
        project.describe_inline()?;
        project.edits = Vec::new();
        let meta = fs::metadata(&project.path).ok().filter(|m| m.is_file());
        project.missing = meta.is_none();
        project.bytes = meta.map_or(0, |m| m.len());
    }
    store.projects.sort_by(|a, b| {
        a.removed
            .cmp(&b.removed)
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok((store.projects, capacity))
}

fn discover_projects(
    index: &Path,
    candidates: Vec<(PathBuf, SystemTime)>,
    pending: usize,
) -> Result<(ProjectStore, ProjectCapacity), &'static str> {
    let mut store = read_store(index)?;
    let original = store.projects.len();
    let mut failed = false;
    for (path, modified) in candidates {
        // A legacy discovery must not take the last slot needed for retry.
        if store.projects.len().saturating_add(pending) >= MAX_PROJECTS
            || (pending != 0 && store.capacity(false).warning) {
            break;
        }
        let full = path.to_string_lossy().into_owned();
        if store
            .projects
            .iter()
            .any(|project| project.path.eq_ignore_ascii_case(&full))
        {
            continue;
        }
        match archive::archived(index, &full) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) => {
                failed = true;
                break;
            }
        }
        let mut id = legacy_id(&full);
        let mut suffix = 1u32;
        while store.projects.iter().any(|project| project.id == id) {
            id = format!("{}-{suffix}", legacy_id(&full));
            suffix += 1;
        }
        // Defer media inspection until the user opens this legacy item.
        let modified_ms = system_time_ms(modified);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.clone());
        store.insert(Project {
            id,
            name,
            path: full.clone(),
            source_path: full,
            created_at: modified_ms,
            modified_at: modified_ms,
            status: "legacy".to_owned(),
            ..Default::default()
        })?;
    }
    // Discovery is optional. A read-only directory or failed migration
    // must not hide the committed library or expose rows we couldn't save.
    let mut refused = false;
    if !failed && store.projects.len() != original {
        match write_store(index, &store) {
            Ok(()) => store = read_store(index)?,
            Err(store::FULL) => refused = true,
            Err(_) => failed = true,
        }
    }
    if failed || refused {
        store.projects.truncate(original);
    }
    let mut capacity = store.capacity(refused);
    capacity.discovery_failed = failed;
    Ok((store, capacity))
}

fn native_file(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(visible_recording_name)
}

// Keep lookup and persistence under one lock. Draft edits use a shorter
// timeout and validate their baseline inside the same critical section.
fn update_project<T>(
    target: &ProjectTarget,
    timeout: u32,
    edits: bool,
    change: impl FnOnce(&mut Project) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let _lock = lock_with_timeout(timeout)?;
    update_at(&projects_file()?, target, edits, change)
}

fn update_at<T>(
    path: &Path,
    target: &ProjectTarget,
    edits: bool,
    change: impl FnOnce(&mut Project) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let mut store = read_store(path)?;
    let project = target.find_mut(&mut store)?;
    if edits { project.hydrate(path)?; }
    let result = change(project)?;
    write_store(path, &store)?;
    Ok(result)
}

pub fn rename_project(target: &ProjectTarget, name: &str) -> Result<(), &'static str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err("项目名称应为 1 至 120 个字符");
    }
    update_project(target, PROJECT_LOCK_MS, false, |project| {
        project.name = name.to_owned();
        project.modified_at = now_ms();
        Ok(())
    })
}

pub fn set_project_removed(target: &ProjectTarget, removed: bool) -> Result<(), &'static str> {
    update_project(target, PROJECT_LOCK_MS, false, |project| {
        project.removed = removed;
        project.modified_at = now_ms();
        Ok(())
    })
}

pub fn append_project_edit(
    target: &ProjectTarget,
    kind: &str,
    note: &str,
) -> Result<ProjectEdit, &'static str> {
    if kind.trim().is_empty() || kind.len() > 64 || note.len() > 512 {
        return Err("编辑记录无效");
    }
    update_project(target, PROJECT_LOCK_MS, true, |project| {
        let edit = ProjectEdit {
            id: unique_id(&[]),
            kind: kind.trim().to_owned(),
            created_at: now_ms(),
            note: note.trim().to_owned(),
            data: String::new(),
        };
        project.push_edit(edit.clone());
        Ok(edit)
    })
}

pub(super) fn register(
    ticket: &publication::Ticket,
    session: &Path,
    output: &Path,
    retained: &tracks::Retained,
) -> Result<(), &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    register_at(&projects_file()?, ticket, session, output, retained)
}

pub(super) fn register_at(
    index_path: &Path,
    ticket: &publication::Ticket,
    session: &Path,
    output: &Path,
    retained: &tracks::Retained,
) -> Result<(), &'static str> {
    let mut store = read_store(index_path)?;
    let full = output.to_string_lossy();
    let source = if ticket.recovery { session } else { output }.to_string_lossy();
    let same_path = |p: &Project| p.path.eq_ignore_ascii_case(&full);
    let same_source = |p: &Project| ticket.recovery && p.status == "interrupted"
        && p.source_path.eq_ignore_ascii_case(&source);
    // The history viewer can discover a published file as a legacy row
    // while its real project is still waiting for the store lock.
    if store.projects.iter().any(same_source) {
        store.projects.retain(|p| !same_path(p) || p.status != "legacy"
            || p.edit_count() != 0 || p.removed || !p.last_export.is_empty());
    }
    let index = store.projects.iter().position(|p| p.session_id == ticket.id)
        .or_else(|| store.projects.iter().position(same_source))
        .or_else(|| store.projects.iter().position(|p| same_path(p) && p.status == "legacy"));
    let now = now_ms();
    let project = if let Some(index) = index {
        &mut store.projects[index]
    } else {
        let id = unique_id(&store.projects);
        store.insert(Project { id, created_at: now, ..Default::default() })?
    };
    if project.session_id != ticket.id {
        let interrupted = same_source(project);
        project.session_id = ticket.id.clone();
        project.name = output.file_name().ok_or("无效的文件路径")?.to_string_lossy().into_owned();
        project.path = full.into_owned();
        project.source_path = source.into_owned();
        project.modified_at = now;
        if !ticket.mode.is_empty() { project.mode = ticket.mode.clone(); }
        if ticket.width > 0 && ticket.height > 0 {
            project.width = ticket.width;
            project.height = ticket.height;
        }
        // A recovered partial can be shorter than the interrupted take.
        // Keep a more complete list from that exact take if journaling failed.
        if !interrupted || !project.markers_ms.starts_with(&ticket.markers_ms) {
            project.markers_ms.clone_from(&ticket.markers_ms);
        }
        if ticket.recovery {
            if !project.markers_ms.is_empty() {
                project.duration_ms = 0; // Probe the recovered output before exposing markers.
            }
            project.hydrate(index_path)?;
            project.status = "recovered".to_owned();
            project.record_recovery(now);
        } else {
            project.duration_ms = ticket.duration_ms;
            markers::bound(&mut project.markers_ms, project.duration_ms);
            project.status = if ticket.interrupted { "interrupted" } else { "saved" }.to_owned();
        }
    } else if !same_path(project) {
        return Err("项目已变更，请重新打开后编辑");
    } else if project.track_errors.is_none() && !retained.incomplete()
        && project.system_track == retained.paths[0] && project.microphone_track == retained.paths[1] {
        return Ok(());
    }
    // A marker retry must not undo a later rename, removal or user edit.
    project.tracks = tracks_from_mask(ticket.mixed);
    project.captured_tracks = Some(ticket.captured());
    [project.system_track, project.microphone_track] = retained.paths.clone();
    project.pending_track_bytes = retained.pending_bytes;
    project.track_errors = retained.incomplete().then(|| retained.errors.clone());
    project.track_warning = if retained.incomplete() {
        "分轨未完整保存，请重试恢复"
    } else if ticket.captured() == ticket.mixed {
        ""
    } else if ticket.mixed == 0 {
        "音频合并失败，已保留无声视频"
    } else {
        "混音仅保留部分声音"
    }.to_owned();
    write_store(index_path, &store)
}

pub(super) fn record_interrupted_project(
    session_dir: &Path,
    elapsed: Duration,
    tracks: Vec<String>,
    mode: &str,
    width: u32,
    height: u32,
    markers_ms: Vec<u64>,
) {
    let _ = (|| -> Result<(), &'static str> {
        let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
        let index = projects_file()?;
        let mut store = read_store(&index)?;
        let source = session_dir.to_string_lossy().into_owned();
        if store
            .projects
            .iter()
            .any(|project| project.source_path.eq_ignore_ascii_case(&source))
        {
            return Ok(());
        }
        let path = session_dir
            .join(VIDEO_PART_NAME)
            .to_string_lossy()
            .into_owned();
        let name = session_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| source.clone());
        let now = now_ms();
        let id = unique_id(&store.projects);
        store.insert(Project {
            id,
            name,
            path,
            source_path: source,
            created_at: now,
            modified_at: now,
            duration_ms: elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            markers_ms,
            mode: mode.to_owned(),
            width,
            height,
            tracks,
            status: "interrupted".to_owned(),
            ..Default::default()
        })?;
        write_store(&index, &store)
    })();
}


/// Latest saved trim/audio edit plan for a project, if any. Edits are stored
/// separately from the original media and never modify it.
pub fn latest_edit_plan(project: &Project) -> Option<EditData> {
    project.latest_plan()
        .and_then(|edit| serde_json::from_str::<EditData>(&edit.data).ok())
}
pub fn save_project_edit_plan(
    target: &ProjectTarget,
    duration: u64,
    data: &EditData,
    baseline: Option<&str>,
    draft: bool,
) -> Result<ProjectEdit, &'static str> {
    let clips = data.clips.as_deref().ok_or("裁剪范围无效")?;
    if !valid_clips(clips, duration)
        || !data.options.valid()
        || data.options.zooms.iter().any(|z| z.end > duration)
        || !(25..=200).contains(&data.volume_percent)
        || !(25..=200).contains(&data.system_volume_percent)
        || !(25..=200).contains(&data.microphone_volume_percent)
    {
        return Err("裁剪范围无效");
    }
    if !valid_annotations(&data.annotations) {
        return Err("标注无效");
    }
    let serialized = serde_json::to_string(data).map_err(|_| "无法保存编辑记录")?;
    let note = format!(
        "{} 段 · {} ms · {} 条标注",
        clips.len(),
        clips.iter().map(|c| c.duration()).sum::<u64>(),
        data.annotations.len()
    );
    update_project(target, 30, true, |project| {
        project.check_baseline(baseline)?;
        let edit = ProjectEdit {
            id: unique_id(&[]),
            kind: "trim-audio".to_owned(),
            created_at: now_ms(),
            note,
            data: serialized,
        };
        project.apply_saved_plan(edit.clone(), draft);
        Ok(edit)
    })
}

pub fn remember_export(target: &ProjectTarget, output: &Path) -> Result<(), &'static str> {
    update_project(target, PROJECT_LOCK_MS, false, |project| {
        project.last_export = output.to_string_lossy().into_owned();
        Ok(())
    })
}

fn parse_encoder_names(output: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if flags.len() == 6 && flags.chars().all(|c| "VASFXBD.".contains(c)) {
            names.push(name.to_owned());
        }
    }
    names
}
fn export_encoders(ffmpeg: &Path) -> Vec<String> {
    let bytes = ffmpeg_capabilities(ffmpeg, "-encoders").unwrap_or_default();
    parse_encoder_names(&String::from_utf8_lossy(&bytes))
}
fn unique_export_path(source: &Path, extension: &str) -> Result<PathBuf, &'static str> {
    let parent = source.parent().ok_or("无效的文件路径")?;
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".to_owned());
    let mut suffix = 1u32;
    loop {
        let name = if suffix == 1 {
            format!("{stem}-export.{extension}")
        } else {
            format!("{stem}-export-{suffix}.{extension}")
        };
        let candidate = parent.join(name);
        if !candidate.exists() && candidate != source {
            return Ok(candidate);
        }
        suffix += 1;
    }
}
fn valid_annotations(annotations: &[TextAnnotation]) -> bool {
    annotations.len() <= 20
        && annotations.iter().all(|annotation| {
            annotation.end_ms > annotation.start_ms
                && !annotation.text.trim().is_empty()
                && annotation.text.chars().count() <= 200
                && !annotation
                    .text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        })
}

fn track_path(raw: &str) -> Result<Option<PathBuf>, &'static str> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(value);
    if value.contains('\0') || !path.is_absolute() || !path.is_file() {
        return Err("音频分轨文件已缺失");
    }
    Ok(Some(path))
}

fn escape_drawtext(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '\\' => escaped.push_str("\\\\\\\\"),
            '\'' => escaped.push_str("\\\\\\'"),
            ':' => escaped.push_str("\\\\:"),
            ',' | ';' | '[' | ']' | '=' => {
                escaped.push('\\');
                escaped.push(c);
            }
            '\n' | '\r' | '\t' => escaped.push(' '),
            _ => escaped.push(c),
        }
    }
    escaped
}

fn annotation_font() -> Option<String> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
    ["msyh.ttc", "msyhbd.ttc", "simhei.ttf", "arial.ttf"]
        .into_iter()
        .map(|name| PathBuf::from(&root).join("Fonts").join(name))
        .find(|path| path.is_file())
        .map(|path| {
            path.to_string_lossy()
                .replace('\\', "/")
                .replace(':', "\\:")
        })
}

fn annotation_filter_with_font(
    annotations: &[TextAnnotation],
    start_ms: u64,
    end_ms: u64,
    font: &str,
) -> String {
    let mut filters = Vec::new();
    for annotation in annotations {
        let from = annotation.start_ms.max(start_ms);
        let to = annotation.end_ms.min(end_ms);
        if to <= from {
            continue;
        }
        let start = (from - start_ms) as f64 / 1000.0;
        let end = (to - start_ms) as f64 / 1000.0;
        filters.push(format!(
            "drawtext=fontfile='{font}':text={}:fontsize=h/18:fontcolor=white:borderw=2:bordercolor=black@0.8:x=(w-text_w)/2:y=h-text_h-h/12:expansion=none:enable='between(t,{start:.3},{end:.3})'",
            escape_drawtext(annotation.text.trim())
        ));
    }
    filters.join(",")
}

fn annotation_filter(
    annotations: &[TextAnnotation],
    start_ms: u64,
    end_ms: u64,
) -> Result<String, &'static str> {
    if annotations
        .iter()
        .all(|annotation| annotation.start_ms.max(start_ms) >= annotation.end_ms.min(end_ms))
    {
        return Ok(String::new());
    }
    let font = annotation_font().ok_or("缺少可用字体，无法导出文字标注")?;
    Ok(annotation_filter_with_font(
        annotations,
        start_ms,
        end_ms,
        &font,
    ))
}

fn parse_filter_names(output: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if let Some(position) = parts.iter().position(|part| part.contains("->"))
            && position > 0
        {
            names.push(parts[position - 1].to_owned());
        }
    }
    names
}

fn ffmpeg_filter_names(ffmpeg: &Path) -> Vec<String> {
    let bytes = ffmpeg_capabilities(ffmpeg, "-filters").unwrap_or_default();
    parse_filter_names(&String::from_utf8_lossy(&bytes))
}

impl ExportAudio {
    fn inputs(
        &self,
        command: &mut Command,
        start_ms: u64,
    ) -> Result<Vec<(usize, u32)>, &'static str> {
        match self.route() {
            AudioRoute::Silent => return Ok(Vec::new()),
            AudioRoute::Original | AudioRoute::Fallback => {
                return Ok(vec![(0, self.volume_percent.min(200))]);
            }
            AudioRoute::Confirm => return Err(tracks::CONFIRM),
            AudioRoute::Split => {}
        }
        let mut tracks = Vec::new();
        for (bit, name, muted, volume) in [
            (
                AUDIO_TRACK_SYSTEM,
                &self.system_track,
                self.system_mute,
                self.system_volume_percent,
            ),
            (
                AUDIO_TRACK_MIC,
                &self.microphone_track,
                self.microphone_mute,
                self.microphone_volume_percent,
            ),
        ] {
            if self.expected_tracks & bit != 0 && !muted {
                let path = track_path(name)?.ok_or("音频分轨文件已缺失")?;
                command
                    .arg("-ss")
                    .arg(format!("{:.3}", start_ms as f64 / 1000.))
                    .arg("-i")
                    .arg(path);
                tracks.push((tracks.len() + 1, volume.min(200)));
            }
        }
        Ok(tracks)
    }
}

fn audio_mix_filter(tracks: &[(usize, u32)]) -> String {
    let mut filter = String::new();
    for (slot, (input, volume)) in tracks.iter().enumerate() {
        filter.push_str(&format!(
            "[{input}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume={:.3}[t{slot}];",
            f64::from(*volume) / 100.0
        ));
    }
    if tracks.len() == 1 {
        filter.push_str("[t0]alimiter=limit=0.95:level=0[aout]");
    } else if tracks.len() > 1 {
        for slot in 0..tracks.len() {
            filter.push_str(&format!("[t{slot}]"));
        }
        filter.push_str(&format!(
            "amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95:level=0[aout]",
            tracks.len()
        ));
    }
    filter
}

// Native recordings use integer frame rates. Only a zoompan export with
// source FPS needs this metadata. Do not guess a frame rate and retime audio.
fn source_fps(ffmpeg: &Path, source: &Path) -> Option<u32> {
    let bytes = media_output(
        Command::new(ffmpeg)
            .args(["-hide_banner", "-i"])
            .arg(source),
        true,
        5,
        512 * 1024,
    )?;
    let log = String::from_utf8_lossy(&bytes);
    let video = log
        .lines()
        .find(|line| line.contains("Stream #") && line.contains("Video:"))?;
    let rate = video
        .split_once(" fps")?
        .0
        .split_whitespace()
        .last()?
        .parse::<f64>()
        .ok()?;
    (rate.fract() == 0. && (1.0..=120.0).contains(&rate)).then_some(rate as u32)
}

/// Export a trimmed/audio-adjusted copy as a new file without touching the
/// source. `cancel` aborts and removes the partial file; `progress` receives
/// permille (0..=1000) from FFmpeg's progress stream.
pub fn export_project(
    target: &str,
    duration_ms: u64,
    edit: &EditData,
    dimensions: (u32, u32),
    audio: &ExportAudio,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
) -> Result<PathBuf, &'static str> {
    let source = valid_media_path(target)?;
    let clips = edit.clips.as_deref().ok_or("裁剪范围无效")?;
    if clips.is_empty() || !valid_clips(clips, duration_ms) {
        return Err("裁剪范围无效");
    }
    let start_ms = clips[0].start;
    let end_ms = clips[clips.len() - 1].end;
    let duration = clips.iter().map(|c| c.duration()).sum::<u64>();
    let options = &edit.options;
    options.check(duration)?;
    let format = &options.format;
    let annotations = &edit.annotations;
    if !valid_annotations(annotations) {
        return Err("标注无效");
    }
    let ffmpeg = media_ffmpeg()?;
    let mut fps = 0;
    if !options.zooms.is_empty() {
        if !(2..=16384).contains(&dimensions.0)
            || !(2..=16384).contains(&dimensions.1)
            || u64::from(dimensions.0) * u64::from(dimensions.1) > 36_000_000
            || options.zooms.iter().any(|z| z.end > duration_ms)
        {
            return Err("局部放大参数无效");
        }
        if format != "gif" && options.fps == 0 {
            fps = source_fps(&ffmpeg, &source).ok_or("无法获取源帧率，请选择 30 或 60 FPS")?;
        }
    }
    let encoders = export_encoders(&ffmpeg);
    let has = |name: &str| encoders.iter().any(|encoder| encoder == name);
    match format.as_str() {
        "mp4" if !(has("libx264") && has("aac")) => {
            return Err("FFmpeg 缺少 MP4 导出编码器（libx264/aac）");
        }
        "webm" if !(has("libvpx") && has("libvorbis")) => {
            return Err("FFmpeg 缺少 WebM 导出编码器（libvpx/libvorbis）");
        }
        "gif" if !has("gif") => {
            return Err("FFmpeg 缺少 GIF 导出编码器（gif）");
        }
        _ => {}
    }
    let video_annotations = annotation_filter(annotations, start_ms, end_ms)?;
    if !video_annotations.is_empty() {
        let filters = ffmpeg_filter_names(&ffmpeg);
        if !filters.iter().any(|name| name == "drawtext") {
            return Err("FFmpeg 缺少文字标注滤镜（drawtext）");
        }
    }
    let final_path = unique_export_path(&source, format)?;
    let output = final_path.with_file_name(format!(".{}.part.{format}", unique_id(&[])));
    let mut command = Command::new(&ffmpeg);
    command
        .args([
            "-n",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-ss",
        ])
        .arg(format!("{:.3}", start_ms as f64 / 1000.0))
        .arg("-t")
        .arg(format!("{:.3}", (end_ms - start_ms) as f64 / 1000.))
        .arg("-i")
        .arg(&source);
    let tracks = if format == "gif" {
        Vec::new()
    } else {
        audio.inputs(&mut command, start_ms)?
    };
    let (cuts, audio_cuts) = media::cut_filters(clips);
    let annotation = if video_annotations.is_empty() {
        String::new()
    } else {
        format!("{video_annotations},")
    };
    // Text uses source timestamps before the cut. Audio uses the very same intervals.
    let mut graph = format!(
        "[0:v:0]{annotation}{cuts}{}[video]",
        options.video_filter(clips, dimensions, fps)
    );
    if !tracks.is_empty() {
        graph.push(';');
        graph.push_str(&audio_mix_filter(&tracks));
        if !audio_cuts.is_empty() {
            graph.push_str(&format!(";[aout]anull{audio_cuts}[kept]"));
        }
    }
    command
        .arg("-filter_complex")
        .arg(graph)
        .args(["-map", "[video]"]);
    if tracks.is_empty() {
        command.arg("-an");
    } else {
        command.args([
            "-map",
            if audio_cuts.is_empty() {
                "[aout]"
            } else {
                "[kept]"
            },
        ]);
        if format == "mp4" {
            command.args(["-c:a", "aac", "-b:a", "160k"]);
        } else {
            command.args(["-c:a", "libvorbis", "-q:a", "5"]);
        }
    }
    if format == "gif" {
        command.args(["-loop", "0"]);
    } else if format == "mp4" {
        command.args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            options.crf(),
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ]);
    } else {
        command.args([
            "-c:v",
            "libvpx",
            "-b:v",
            "0",
            "-crf",
            options.crf(),
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-pix_fmt",
            "yuv420p",
        ]);
    }
    command
        .arg("-t")
        .arg(format!("{:.3}", duration as f64 / 1000.));
    if cancel.load(Ordering::Acquire) {
        return Err("已取消导出");
    }
    command
        .args(["-progress", "pipe:1", "-nostats"])
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|_| "无法启动导出")?;
    progress.store(0, Ordering::Release);
    // Cancellation must not depend on FFmpeg sending another progress line.
    let updates = progress.clone();
    let reader = child.stdout.take().and_then(|stdout| {
        thread::Builder::new()
            .name("highlighter-export-progress".into())
            .spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(stdout)
                    .lines()
                    .map_while(Result::ok)
                {
                    if let Some(value) = line
                        .strip_prefix("out_time_us=")
                        .or_else(|| line.strip_prefix("out_time_ms="))
                        && let Ok(us) = value.trim().parse::<u64>()
                    {
                        updates.store((us / duration.max(1)).min(999) as u32, Ordering::Release);
                    }
                }
            })
            .ok()
    });
    let success = loop {
        if cancel.load(Ordering::Acquire) || reader.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&output);
        return Err("已取消导出");
    }
    if !success
        || !output.is_file()
        || fs::metadata(&output)
            .map(|meta| meta.len() == 0)
            .unwrap_or(true)
    {
        let _ = fs::remove_file(&output);
        return Err("导出失败");
    }
    // Publish without replacing a file created by another export in the meantime.
    if !publish_media(&output, &final_path) {
        let _ = fs::remove_file(&output);
        return Err("导出失败");
    }
    progress.store(1000, Ordering::Release);
    Ok(final_path)
}

fn parse_seconds_ms(text: &str) -> Option<u64> {
    let seconds = text.trim().parse::<f64>().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1000.0).round().min(u64::MAX as f64) as u64)
}

fn parse_freezedetect(stderr: &str, duration_ms: u64) -> Vec<IdleSuggestion> {
    parse_intervals(
        stderr,
        duration_ms,
        "lavfi.freezedetect.freeze_start:",
        "lavfi.freezedetect.freeze_end:",
    )
}

fn parse_intervals(stderr: &str, duration_ms: u64, from: &str, to: &str) -> Vec<IdleSuggestion> {
    let mut idle = Vec::new();
    let mut open_start: Option<u64> = None;
    for line in stderr.lines() {
        if let Some((_, value)) = line.split_once(from) {
            if let Some(start) = parse_seconds_ms(value) {
                open_start = Some(if duration_ms > 0 {
                    start.min(duration_ms)
                } else {
                    start
                });
            }
        } else if let Some((_, value)) = line.split_once(to) {
            if let Some(end) = parse_seconds_ms(value.split('|').next().unwrap_or_default())
                && let Some(start) = open_start.take()
            {
                let end = if duration_ms > 0 {
                    end.min(duration_ms)
                } else {
                    end
                };
                if end > start {
                    idle.push(IdleSuggestion {
                        start_ms: start,
                        end_ms: end,
                    });
                }
            }
        }
    }
    if let Some(start) = open_start
        && duration_ms > start
    {
        idle.push(IdleSuggestion {
            start_ms: start,
            end_ms: duration_ms,
        });
    }
    idle
}

// Match the no-event-track path of the original editor. Only the source
// soundtrack is examined; muting a track in the editor is not evidence of silence.
fn silent_pauses(log: &str, duration: u64) -> Vec<IdleSuggestion> {
    let mut merged: Vec<IdleSuggestion> = Vec::new();
    for span in parse_intervals(log, duration, "silence_start:", "silence_end:") {
        if span.end_ms.saturating_sub(span.start_ms) < 700 {
            continue;
        }
        if let Some(prev) = merged.last_mut()
            && span.start_ms.saturating_sub(prev.end_ms) <= 250
        {
            prev.end_ms = prev.end_ms.max(span.end_ms);
        } else {
            merged.push(span);
        }
    }
    merged
        .into_iter()
        .filter_map(|span| {
            let start_ms = span.start_ms.saturating_add(180);
            let end_ms = span.end_ms.saturating_sub(180);
            (end_ms.saturating_sub(start_ms) >= 300).then_some(IdleSuggestion { start_ms, end_ms })
        })
        .take(60)
        .collect()
}

/// Only run on explicit request. Keep the decoder cancellable even while
/// FFmpeg has no events to write to stderr.
pub fn suggest_idle_segments(
    target: &str,
    duration: u64,
    audio: bool,
    cancel: &AtomicBool,
) -> Result<Vec<IdleSuggestion>, &'static str> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let filter = if audio {
        "silencedetect"
    } else {
        "freezedetect"
    };
    if !ffmpeg_filter_names(&ffmpeg)
        .iter()
        .any(|name| name == filter)
    {
        return Err("FFmpeg 缺少空闲检测滤镜");
    }
    if cancel.load(Ordering::Acquire) {
        return Err("已取消分析");
    }
    let mut command = Command::new(ffmpeg);
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-loglevel",
            "info",
            "-threads",
            "2",
            "-i",
        ])
        .arg(&path);
    if audio {
        command.args([
            "-map",
            "0:a:0",
            "-vn",
            "-af",
            "silencedetect=noise=-35dB:d=0.7",
        ]);
    } else {
        command.args(["-map", "0:v:0", "-an", "-vf", "freezedetect=n=0.005:d=2"]);
    }
    let mut child = command
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "无法分析空闲片段")?;
    let reader = child.stderr.take().and_then(|pipe| {
        thread::Builder::new()
            .name("recording-analysis-log".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                pipe.take(LIMIT + 1).read_to_end(&mut bytes)?;
                Ok::<_, std::io::Error>(bytes)
            })
            .ok()
    });
    let Some(reader) = reader else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("无法分析空闲片段");
    };
    let started = Instant::now();
    let timeout = Duration::from_secs(if audio { 20 } else { 120 });
    let outcome = loop {
        if cancel.load(Ordering::Acquire) {
            break Err("已取消分析");
        }
        if started.elapsed() >= timeout {
            break Err("分析超时，未更改时间线");
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => thread::sleep(Duration::from_millis(60)),
            Err(_) => break Err("无法分析空闲片段"),
        }
    };
    if outcome.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let bytes = reader
        .join()
        .ok()
        .and_then(Result::ok)
        .ok_or("无法分析空闲片段")?;
    if !outcome? || bytes.len() as u64 > LIMIT {
        return Err("无法分析空闲片段");
    }
    let log = String::from_utf8_lossy(&bytes);
    if audio {
        return Ok(silent_pauses(&log, duration));
    }
    Ok(parse_freezedetect(&log, duration)
        .into_iter()
        .filter(|s| s.end_ms.saturating_sub(s.start_ms) >= 2000)
        .take(60)
        .collect())
}

/// Legacy files have no stored duration or track metadata.
pub fn media_info(target: &str) -> Result<(u64, Vec<String>), &'static str> {
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let info = probe_media(Some(&ffmpeg), &path);
    if info.0 == 0 {
        return Err("无法读取预览画面，请尝试播放原片");
    }
    Ok(info)
}

/// Original source frame, with no editor decorations or preview scaling.
/// Keep the same 9 MP limit as ImagePin and never write a still to disk.
pub fn pin_frame_png(target: &str, ms: u64) -> Result<Vec<u8>, &'static str> {
    FrameSource::read(target)?.at(ms).png(target)
}

fn extract(path: &Path, ms: u64, filter: Option<String>) -> Result<Vec<u8>, &'static str> {
    let mut command = Command::new(media_ffmpeg()?);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", ms as f64 / 1000.))
        .arg("-i")
        .arg(path);
    if let Some(filter) = filter {
        command.arg("-vf").arg(filter);
    }
    command.args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-an",
            "-pix_fmt",
            "rgba",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ]);
    let bytes = media_output(&mut command, false, 8, 38 * 1024 * 1024).ok_or("无法读取原片帧")?;
    if bytes.len() < 24 || !bytes.starts_with(&PNG_SIGNATURE) {
        return Err("无法读取原片帧");
    }
    Ok(bytes)
}

/// Generate a PNG thumbnail for a recording using FFmpeg's single-frame seek.
pub fn video_thumbnail(
    target: &str,
    time_ms: u64,
    max_width: u32,
) -> Result<Vec<u8>, &'static str> {
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let width = max_width.clamp(64, 1024);
    let mut command = Command::new(ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!(
            "{:.3}",
            time_ms.min(u64::from(u32::MAX)) as f64 / 1000.0
        ))
        .arg("-i")
        .arg(&path)
        .args(["-frames:v", "1", "-an", "-vf"])
        .arg(format!("scale={width}:-2"))
        .args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"]);
    let bytes = media_output(&mut command, false, 8, 8 * 1024 * 1024).ok_or("无法生成缩略图")?;
    if !bytes.starts_with(&PNG_SIGNATURE) {
        return Err("无法生成缩略图");
    }
    Ok(bytes)
}

/// Complete, top-down BGRA pixels ready for GPUI's RenderImage.
pub struct PreviewFrame {
    pub point: FramePoint,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// The reader decodes before publishing. Keep only the newest frame and
/// replace the whole session on seek, including its pending frame.
pub struct PlayerSession {
    child: Child,
    audio_thread: Option<thread::JoinHandle<()>>,
    stop_audio: Arc<AtomicBool>,
    audio_failed: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<PreviewFrame>>>,
    finished: Arc<AtomicBool>,
    reader: Option<thread::JoinHandle<()>>,
}
impl PlayerSession {
    pub fn silence(&self) {
        self.stop_audio.store(true, Ordering::Release);
    }
    pub fn take_latest(&self) -> Option<PreviewFrame> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
    pub fn audio_failed(&self) -> bool {
        self.audio_failed.load(Ordering::Acquire)
    }
    pub fn stop(&mut self) {
        self.silence();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(audio) = self.audio_thread.take() {
            // The decoder's write handles are closed. Never block GPUI on device setup.
            if audio.is_finished() {
                let _ = audio.join();
            }
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
impl Drop for PlayerSession {
    fn drop(&mut self) {
        self.stop();
    }
}
fn read_preview_frame(reader: &mut impl Read, point: FramePoint) -> Option<PreviewFrame> {
    // Preview is at most 1920 × 720 before up to 20% padding on each side.
    const LIMIT: usize = 16 * 1024 * 1024;
    let mut signature = [0u8; 8];
    reader.read_exact(&mut signature).ok()?;
    if signature != PNG_SIGNATURE {
        return None;
    }
    let mut frame = Vec::with_capacity(64 * 1024);
    frame.extend_from_slice(&signature);
    loop {
        let mut header = [0u8; 8];
        reader.read_exact(&mut header).ok()?;
        let length = u32::from_be_bytes(header[0..4].try_into().ok()?) as usize;
        if frame.len() + length + 12 > LIMIT {
            return None;
        }
        frame.extend_from_slice(&header);
        let offset = frame.len();
        frame.resize(offset + length + 4, 0);
        reader.read_exact(&mut frame[offset..]).ok()?;
        if &header[4..8] == b"IEND" {
            break;
        }
    }
    let mut png = png::Decoder::new_with_limits(io::Cursor::new(frame), png::Limits { bytes: LIMIT })
        .read_info()
        .ok()?;
    if png.output_color_type() != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    let size = png.output_buffer_size()?;
    if size > LIMIT {
        return None;
    }
    let mut bgra = vec![0; size];
    let info = png.next_frame(&mut bgra).ok()?;
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(PreviewFrame { point, width: info.width, height: info.height, bgra })
}
pub struct PreviewEffects<'a> {
    pub cancelled: Arc<AtomicBool>,
    pub canvas: Presentation,
    pub zooms: &'a [Zoom],
    pub clips: &'a [Clip],
    pub dimensions: (u32, u32),
}

pub fn start_player(
    target: &str,
    start_ms: u64,
    fps: u32,
    max_width: u32,
    playing: bool,
    end_ms: u64,
    audio: Option<&ExportAudio>,
    effects: PreviewEffects<'_>,
) -> Result<PlayerSession, &'static str> {
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let (source, source_lock) = FrameSource::locked(&path)?;
    let fps = fps.clamp(1, 30);
    let width = max_width.clamp(160, 1920);
    let mut command = Command::new(ffmpeg);
    // One decoder, two binary pipes. Disable all diagnostic and progress output
    // before assigning descriptor 2 to PCM. Paused seeks have only one PNG.
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "quiet",
            "-nostats",
            "-nostdin",
            "-ss",
        ])
        .arg(format!("{:.3}", start_ms as f64 / 1000.0));
    if playing {
        command.arg("-re");
    }
    command.arg("-i").arg(&path);
    let duration = format!(
        "{:.3}",
        end_ms.saturating_sub(start_ms).max(1) as f64 / 1000.
    );
    let tracks = match audio {
        Some(mix) if playing => mix.inputs(&mut command, start_ms)?,
        _ => Vec::new(),
    };
    let sound = !tracks.is_empty();
    if sound {
        command
            .arg("-filter_complex")
            .arg(audio_mix_filter(&tracks));
    }
    command.args(["-map", "0:v:0", "-an"]);
    let scale =
        format!("scale=min(iw\\,{width}):min(ih\\,720):force_original_aspect_ratio=decrease");
    let (w, h) = effects.dimensions;
    let factor = (width as f64 / w.max(1) as f64)
        .min(720. / h.max(1) as f64)
        .min(1.);
    let dim = |v| ((f64::from(v) * factor) as u32 / 2 * 2).max(2);
    let zoom = media::zoom_filter(
        effects.zooms,
        effects.clips,
        start_ms,
        fps,
        (dim(w), dim(h)),
    );
    let scale = format!("{zoom}{scale}{}", effects.canvas.filter());
    if playing {
        command
            .args(["-t", &duration, "-vf"])
            .arg(format!("{},{scale}", frames::grid(fps)));
    } else {
        command.args(["-frames:v", "1", "-vf", &scale]);
    }
    command.args([
        "-f", "image2pipe", "-vcodec", "png", "-pix_fmt", "rgba", "-compression_level", "1", "pipe:1",
    ]);
    if sound {
        command.args([
            "-map",
            "[aout]",
            "-t",
            &duration,
            "-vn",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:2",
        ]);
    }
    let stop_audio = effects.cancelled;
    if stop_audio.load(Ordering::Acquire) {
        return Err("预览已取消");
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if sound { Stdio::piped() } else { Stdio::null() })
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "无法启动播放器")?;
    let audio_failed = Arc::new(AtomicBool::new(false));
    let audio_thread = if let Some(pipe) = child.stderr.take() {
        let stop = stop_audio.clone();
        let failed = audio_failed.clone();
        match thread::Builder::new()
            .name("recording-preview-audio".into())
            .spawn(move || audio::preview_pcm(pipe, stop, failed))
        {
            Ok(handle) => Some(handle),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("无法启动播放器");
            }
        }
    } else {
        None
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("无法启动播放器");
    };
    let latest = Arc::new(Mutex::new(None));
    let finished = Arc::new(AtomicBool::new(false));
    let thread_latest = latest.clone();
    let thread_finished = finished.clone();
    let reader = match thread::Builder::new()
        .name("highlighter-player".into())
        .spawn(move || {
            let _source_lock = source_lock;
            let mut point = FramePoint { source, start: start_ms, fps: if playing { fps } else { 0 }, number: 0 };
            while let Some(frame) = read_preview_frame(&mut stdout, point) {
                point.number += 1;
                *thread_latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
            }
            thread_finished.store(true, Ordering::Release);
        }) {
        Ok(reader) => reader,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("无法启动播放器");
        }
    };
    Ok(PlayerSession {
        child,
        audio_thread,
        stop_audio,
        audio_failed,
        latest,
        finished,
        reader: Some(reader),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contended_index_times_out_off_thread_and_releases_the_handle() {
        let name = format!("Local\\Highlighter.Test.{}", unique_id(&[]));
        let held = lock_named(&name, 0).unwrap();
        let key = name.clone();
        let worker = thread::spawn(move || {
            let start = Instant::now();
            let error = lock_named(&key, PROJECT_LOCK_MS).err();
            (error, start.elapsed())
        });
        // The waiting worker cannot make the caller wait, and the production
        // mutex and user's project directory are never opened by this test.
        assert!(!worker.is_finished());
        let (error, elapsed) = worker.join().unwrap();
        eprintln!("synthetic project lock timeout {elapsed:?}");
        assert_eq!(error, Some("录制项目记录正忙，请稍后再试"));
        drop(held);
        let retry = thread::spawn(move || lock_named(&name, 30).is_ok());
        assert!(retry.join().unwrap());
    }

    #[test]
    fn editor_cache_preserves_recovery_and_does_not_repeat_a_committed_draft() {
        let mut project = Project::default();
        let plan = |i: u64| ProjectEdit {
            id: i.to_string(), created_at: i, kind: "trim-audio".into(),
            note: String::new(), data: String::new(),
        };
        for i in 0..201 { project.apply_saved_plan(plan(i), false); }
        project.record_recovery(201);
        project.apply_saved_plan(plan(202), true);
        project.apply_saved_plan(plan(202), true);
        project.apply_saved_plan(plan(203), true);
        assert_eq!(project.edits.len(), MAX_EDITS);
        assert_eq!(project.edits[MAX_EDITS - 2].kind, "recovered");
        assert_eq!(project.latest_plan().unwrap().id, "203");
    }

    #[test]
    fn media_probe_parses_duration_and_audio_tracks() {
        let sample = "Input #0, matroska,webm, from 'x.webm':\n  Duration: 00:01:41.08, start: 0.000000, bitrate: 100 kb/s\n  Stream #0:0: Video: vp8\n  Stream #0:1: Audio: vorbis\n";
        let (duration, tracks) = parse_ffmpeg_info(sample);
        assert_eq!(duration, 101_080);
        assert_eq!(tracks, vec!["audio"]);
        let silent =
            parse_ffmpeg_info("  Duration: 00:00:00.50, start: 0.0\n  Stream #0:0: Video: vp8");
        assert_eq!(silent, (500, Vec::new()));
        assert_eq!(parse_hms_ms("N/A"), None);
    }

    #[test]
    fn project_ids_and_tracks_are_stable_and_typed() {
        assert_eq!(
            legacy_id("C:\\Videos\\a.webm"),
            legacy_id("c:\\videos\\A.WEBM")
        );
        assert_ne!(
            legacy_id("C:\\Videos\\a.webm"),
            legacy_id("C:\\Videos\\b.webm")
        );
        assert_eq!(tracks_from_mask(3), vec!["system", "microphone"]);
        assert_eq!(tracks_from_mask(1), vec!["system"]);
        assert!(tracks_from_mask(0).is_empty());
        let existing = Vec::new();
        assert_ne!(unique_id(&existing), unique_id(&existing));
        assert_eq!(
            parse_encoder_names(
                "Encoders:\n V....D libx264 H.264\n A....D aac AAC\n V..... gif GIF\n"
            ),
            vec!["libx264", "aac", "gif"]
        );
    }
    #[test]
    fn annotations_escape_text_and_clip_to_trim() {
        assert_eq!(escape_drawtext("a:b"), "a\\\\:b");
        assert_eq!(escape_drawtext("it's"), "it\\\\\\'s");
        assert_eq!(escape_drawtext("a,b;c[d]e=f"), "a\\,b\\;c\\[d\\]e\\=f");
        assert_eq!(escape_drawtext("a\\b"), "a\\\\\\\\b");
        assert_eq!(escape_drawtext("line\nbreak"), "line break");
        let annotations = vec![
            TextAnnotation {
                start_ms: 0,
                end_ms: 4500,
                text: "hello".to_owned(),
            },
            TextAnnotation {
                start_ms: 1000,
                end_ms: 2000,
                text: "clip".to_owned(),
            },
            TextAnnotation {
                start_ms: 5000,
                end_ms: 6000,
                text: "outside".to_owned(),
            },
        ];
        let filter = annotation_filter_with_font(&annotations, 500, 5000, "C\\:/f.ttf");
        assert!(filter.contains("text=hello"));
        assert!(filter.contains("enable='between(t,0.000,4.000)'"));
        assert!(filter.contains("text=clip"));
        assert!(filter.contains("enable='between(t,0.500,1.500)'"));
        assert!(!filter.contains("outside"));
        assert!(annotation_filter_with_font(&annotations[2..], 0, 1000, "f").is_empty());
        assert!(valid_annotations(&annotations));
        assert!(!valid_annotations(&[TextAnnotation {
            start_ms: 10,
            end_ms: 10,
            text: "x".to_owned()
        }]));
        assert!(!valid_annotations(&[TextAnnotation {
            start_ms: 0,
            end_ms: 10,
            text: "  ".to_owned()
        }]));
        assert!(!valid_annotations(&vec![
            TextAnnotation {
                start_ms: 0,
                end_ms: 10,
                text: "x".to_owned()
            };
            21
        ]));
    }

    #[test]
    fn audio_mix_filter_keeps_track_volumes() {
        let single = audio_mix_filter(&[(1, 100)]);
        assert!(single.contains(
            "[1:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume=1.000[t0];"
        ));
        assert!(single.ends_with("[t0]alimiter=limit=0.95:level=0[aout]"));
        assert!(!single.contains("amix"));
        let mixed = audio_mix_filter(&[(1, 80), (2, 125)]);
        assert!(mixed.contains("volume=0.800[t0]"));
        assert!(mixed.contains("volume=1.250[t1]"));
        assert!(mixed.contains("amix=inputs=2:duration=longest:dropout_transition=0:normalize=0"));
        assert!(audio_mix_filter(&[]).is_empty());
        assert!(track_path("  ").unwrap().is_none());
        assert!(track_path("relative.wav").is_err());
    }

    #[test]
    fn freezedetect_parser_handles_closed_open_and_filter() {
        let sample = "[Parsed_freezedetect_0 @ 0x1] lavfi.freezedetect.freeze_start: 1.25\n[Parsed_freezedetect_0 @ 0x1] lavfi.freezedetect.freeze_end: 2.75\n[Parsed_freezedetect_0 @ 0x1] lavfi.freezedetect.freeze_start: 4.0\n";
        let segments = parse_freezedetect(sample, 6000);
        assert_eq!(
            segments,
            vec![
                IdleSuggestion {
                    start_ms: 1250,
                    end_ms: 2750
                },
                IdleSuggestion {
                    start_ms: 4000,
                    end_ms: 6000
                },
            ]
        );
        assert!(parse_freezedetect("", 6000).is_empty());
        let names = parse_filter_names(
            "Filters:\n T. drawtext          V->V       Draw text.\n .. freezedetect      V->V       Detects frozen video input.\n",
        );
        assert_eq!(names, vec!["drawtext", "freezedetect"]);
    }
}
