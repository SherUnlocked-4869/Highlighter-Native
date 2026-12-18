//! Persistent recording project history, media probing, thumbnails and the
//! frame-streaming player session used by the built-in preview.
use super::*;
use serde::{Deserialize, Serialize};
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
pub struct EditData {
    pub trim_start_ms: u64,
    pub trim_end_ms: u64,
    pub mute: bool,
    pub volume_percent: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub modified_at: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub tracks: Vec<String>,
    #[serde(default = "default_project_status")]
    pub status: String,
    #[serde(default)]
    pub edits: Vec<ProjectEdit>,
    #[serde(default)]
    pub removed: bool,
    #[serde(skip)]
    pub missing: bool,
}

fn default_project_status() -> String {
    "saved".to_owned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ProjectStore {
    #[serde(default)]
    projects: Vec<Project>,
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
fn lock_projects() -> Result<ProjectLock, &'static str> {
    let name: Vec<u16> = "Local\\Highlighter.Native.RecordingProjects"
        .encode_utf16()
        .chain([0])
        .collect();
    let handle = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(null_mut(), 0, name.as_ptr())
    };
    if handle.is_null() {
        return Err("无法锁定录制项目记录");
    }
    let wait = unsafe {
        windows_sys::Win32::System::Threading::WaitForSingleObject(handle, 3000)
    };
    if wait != 0 && wait != 0x80 {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
        return Err("录制项目记录正忙，请稍后再试");
    }
    Ok(ProjectLock(handle))
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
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
fn load_store() -> ProjectStore {
    let Ok(path) = projects_file() else {
        return ProjectStore::default();
    };
    let Ok(bytes) = fs::read(&path) else {
        return ProjectStore::default();
    };
    if bytes.len() > STORE_MAX_BYTES {
        return ProjectStore::default();
    }
    serde_json::from_slice::<ProjectStore>(&bytes).unwrap_or_default()
}
fn save_store(store: &ProjectStore) -> Result<(), &'static str> {
    let path = projects_file()?;
    let bytes = serde_json::to_vec(store).map_err(|_| "无法保存录制项目记录")?;
    if bytes.len() > STORE_MAX_BYTES {
        return Err("录制项目记录过大，未保存");
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &bytes).map_err(|_| "无法写入录制项目记录")?;
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path).map_err(|_| "无法保存录制项目记录")?;
    Ok(())
}
fn unique_id(existing: &[Project]) -> String {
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
fn media_ffmpeg() -> Result<PathBuf, &'static str> {
    let cache = FFMPEG_CACHE.get_or_init(|| Mutex::new(None));
    if let Some(path) = cache.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(path);
    }
    let encoder = find_ffmpeg().map_err(error_key)?;
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(encoder.path.clone());
    Ok(encoder.path)
}
fn probe_media(ffmpeg: Option<&Path>, path: &Path) -> (u64, Vec<String>) {
    let Some(ffmpeg) = ffmpeg else {
        return (0, Vec::new());
    };
    let output = match Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(output) => output,
        Err(_) => return (0, Vec::new()),
    };
    parse_ffmpeg_info(&String::from_utf8_lossy(&output.stderr))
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
fn visible_webm_files(settings: &RecordingSettings) -> Vec<(PathBuf, SystemTime)> {
    let dir = output_dir(settings);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| !ext.eq_ignore_ascii_case("webm"))
                .unwrap_or(true)
            {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || meta.len() == 0 {
                return None;
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            if !visible_recording_name(&name) {
                return None;
            }
            Some((path, meta.modified().ok()?))
        })
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.truncate(200);
    files
}

/// List project history, adding untracked legacy WebM files in the current
/// output folder as stable legacy projects. Missing media is flagged at read
/// time so a deleted or moved file is visible without losing the project id.
pub fn list_projects(settings: &RecordingSettings) -> Vec<Project> {
    let _lock = lock_projects().ok();
    let mut store = load_store();
    let ffmpeg = media_ffmpeg().ok();
    let mut changed = false;
    for (path, modified) in visible_webm_files(settings) {
        let full = path.to_string_lossy().into_owned();
        if store
            .projects
            .iter()
            .any(|project| project.path.eq_ignore_ascii_case(&full))
        {
            continue;
        }
        let mut id = legacy_id(&full);
        let mut suffix = 1u32;
        while store.projects.iter().any(|project| project.id == id) {
            id = format!("{}-{suffix}", legacy_id(&full));
            suffix += 1;
        }
        let (duration_ms, tracks) = probe_media(ffmpeg.as_deref(), &path);
        let modified_ms = system_time_ms(modified);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.clone());
        store.projects.push(Project {
            id,
            name,
            path: full.clone(),
            source_path: full,
            created_at: modified_ms,
            modified_at: modified_ms,
            duration_ms,
            tracks,
            status: "legacy".to_owned(),
            edits: Vec::new(),
            removed: false,
            missing: false,
        });
        changed = true;
    }
    if store.projects.len() > MAX_PROJECTS {
        store.projects.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
        store.projects.truncate(MAX_PROJECTS);
        changed = true;
    }
    if changed {
        let _ = save_store(&store);
    }
    for project in &mut store.projects {
        project.missing = !Path::new(&project.path).is_file();
    }
    store.projects.sort_by(|a, b| {
        a.removed
            .cmp(&b.removed)
            .then_with(|| b.modified_at.cmp(&a.modified_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    store.projects
}

pub fn remove_project(project_id: &str) -> Result<(), &'static str> {
    let _lock = lock_projects()?;
    let mut store = load_store();
    let project = store
        .projects
        .iter_mut()
        .find(|project| project.id == project_id)
        .ok_or("未找到录制项目")?;
    project.removed = true;
    project.modified_at = now_ms();
    save_store(&store)
}
pub fn restore_project(project_id: &str) -> Result<(), &'static str> {
    let _lock = lock_projects()?;
    let mut store = load_store();
    let project = store
        .projects
        .iter_mut()
        .find(|project| project.id == project_id)
        .ok_or("未找到录制项目")?;
    project.removed = false;
    project.modified_at = now_ms();
    save_store(&store)
}
/// Delete only the project's current media file and mark the record removed.
pub fn delete_project_media(project_id: &str) -> Result<(), &'static str> {
    let _lock = lock_projects()?;
    let mut store = load_store();
    let project = store
        .projects
        .iter_mut()
        .find(|project| project.id == project_id)
        .ok_or("未找到录制项目")?;
    let path = PathBuf::from(&project.path);
    if path.is_absolute() && path.is_file() {
        fs::remove_file(&path).map_err(|_| "无法删除录制文件")?;
    }
    project.removed = true;
    project.modified_at = now_ms();
    save_store(&store)
}
pub fn locate_project(project_id: &str) -> Result<(), &'static str> {
    let store = load_store();
    let project = store
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .ok_or("未找到录制项目")?;
    if !Path::new(&project.path).is_file() {
        return Err("录制文件已缺失");
    }
    crate::local_search::reveal_path(&project.path).map_err(|_| "无法定位录制文件")
}
pub fn append_project_edit(
    project_id: &str,
    kind: &str,
    note: &str,
) -> Result<ProjectEdit, &'static str> {
    if kind.trim().is_empty() || kind.len() > 64 || note.len() > 512 {
        return Err("编辑记录无效");
    }
    let _lock = lock_projects()?;
    let mut store = load_store();
    let project = store
        .projects
        .iter_mut()
        .find(|project| project.id == project_id)
        .ok_or("未找到录制项目")?;
    let edit = ProjectEdit {
        id: unique_id(&[]),
        kind: kind.trim().to_owned(),
        created_at: now_ms(),
        note: note.trim().to_owned(),
        data: String::new(),
    };
    project.edits.push(edit.clone());
    if project.edits.len() > MAX_EDITS {
        let excess = project.edits.len() - MAX_EDITS;
        project.edits.drain(..excess);
    }
    project.modified_at = edit.created_at;
    save_store(&store)?;
    Ok(edit)
}

pub(super) fn record_completed_project(
    output: &Path,
    elapsed: Duration,
    audio: AudioOutcome,
    interrupted: bool,
) {
    let _ = (|| -> Result<(), &'static str> {
        let _lock = lock_projects()?;
        let mut store = load_store();
        let full = output.to_string_lossy().into_owned();
        let now = now_ms();
        let name = output
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.clone());
        let tracks = tracks_from_mask(audio.tracks);
        let duration_ms = elapsed.as_millis().min(u128::from(u64::MAX)) as u64;
        let status = if interrupted { "interrupted" } else { "saved" }.to_owned();
        if let Some(project) = store
            .projects
            .iter_mut()
            .find(|project| project.path.eq_ignore_ascii_case(&full))
        {
            project.name = name;
            project.modified_at = now;
            project.duration_ms = duration_ms;
            project.tracks = tracks;
            project.status = status;
            project.removed = false;
        } else {
            let id = unique_id(&[]);
            store.projects.push(Project {
                id,
                name,
                path: full.clone(),
                source_path: full,
                created_at: now,
                modified_at: now,
                duration_ms,
                tracks,
                status,
                edits: Vec::new(),
                removed: false,
                missing: false,
            });
        }
        save_store(&store)
    })();
}

pub(super) fn record_interrupted_project(session_dir: &Path, elapsed: Duration, tracks: Vec<String>) {
    let _ = (|| -> Result<(), &'static str> {
        let _lock = lock_projects()?;
        let mut store = load_store();
        let source = session_dir.to_string_lossy().into_owned();
        if store
            .projects
            .iter()
            .any(|project| project.source_path.eq_ignore_ascii_case(&source))
        {
            return Ok(());
        }
        let path = session_dir.join(VIDEO_PART_NAME).to_string_lossy().into_owned();
        let name = session_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| source.clone());
        let now = now_ms();
        let id = unique_id(&[]);
        store.projects.push(Project {
            id,
            name,
            path,
            source_path: source,
            created_at: now,
            modified_at: now,
            duration_ms: elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            tracks,
            status: "interrupted".to_owned(),
            edits: Vec::new(),
            removed: false,
            missing: false,
        });
        save_store(&store)
    })();
}

pub(super) fn record_recovered_project(session_dir: &Path, output: &Path, tracks: Vec<String>) {
    let _ = (|| -> Result<(), &'static str> {
        let _lock = lock_projects()?;
        let mut store = load_store();
        let source = session_dir.to_string_lossy().into_owned();
        let full = output.to_string_lossy().into_owned();
        let name = output
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| full.clone());
        let now = now_ms();
        if let Some(project) = store
            .projects
            .iter_mut()
            .find(|project| project.source_path.eq_ignore_ascii_case(&source))
        {
            project.path = full;
            project.name = name;
            project.status = "recovered".to_owned();
            project.modified_at = now;
            project.removed = false;
            if !tracks.is_empty() {
                project.tracks = tracks;
            }
            let edit = ProjectEdit {
                id: unique_id(&[]),
                kind: "recovered".to_owned(),
                created_at: now,
                note: project.name.clone(),
                data: String::new(),
            };
            project.edits.push(edit);
            if project.edits.len() > MAX_EDITS {
                let excess = project.edits.len() - MAX_EDITS;
                project.edits.drain(..excess);
            }
        } else {
            let (duration_ms, probed) = probe_media(media_ffmpeg().ok().as_deref(), output);
            let id = unique_id(&[]);
            store.projects.push(Project {
                id,
                name: name.clone(),
                path: full,
                source_path: source,
                created_at: now,
                modified_at: now,
                duration_ms,
                tracks: if tracks.is_empty() { probed } else { tracks },
                status: "recovered".to_owned(),
                edits: vec![ProjectEdit {
                    id: unique_id(&[]),
                    kind: "recovered".to_owned(),
                    created_at: now,
                    note: name,
                    data: String::new(),
                }],
                removed: false,
                missing: false,
            });
        }
        save_store(&store)
    })();
}

/// Latest saved trim/audio edit plan for a project, if any. Edits are stored
/// separately from the original media and never modify it.
pub fn latest_edit_plan(project: &Project) -> Option<EditData> {
    project
        .edits
        .iter()
        .rev()
        .find(|edit| edit.kind == "trim-audio")
        .and_then(|edit| serde_json::from_str::<EditData>(&edit.data).ok())
}
pub fn save_project_edit_plan(
    project_id: &str,
    start_ms: u64,
    end_ms: u64,
    mute: bool,
    volume_percent: u32,
) -> Result<ProjectEdit, &'static str> {
    if end_ms <= start_ms || !(25..=200).contains(&volume_percent) {
        return Err("裁剪范围无效");
    }
    let data = EditData {
        trim_start_ms: start_ms,
        trim_end_ms: end_ms,
        mute,
        volume_percent,
    };
    let serialized = serde_json::to_string(&data).map_err(|_| "无法保存编辑记录")?;
    let note = format!(
        "裁剪 {}–{} ms · {} · 音量 {}%",
        start_ms,
        end_ms,
        if mute { "静音" } else { "有声" },
        volume_percent
    );
    let _lock = lock_projects()?;
    let mut store = load_store();
    let edit = {
        let project = store
            .projects
            .iter_mut()
            .find(|project| project.id == project_id)
            .ok_or("未找到录制项目")?;
        let edit = ProjectEdit {
            id: unique_id(&[]),
            kind: "trim-audio".to_owned(),
            created_at: now_ms(),
            note,
            data: serialized,
        };
        project.edits.push(edit.clone());
        if project.edits.len() > MAX_EDITS {
            let excess = project.edits.len() - MAX_EDITS;
            project.edits.drain(..excess);
        }
        project.modified_at = edit.created_at;
        edit
    };
    save_store(&store)?;
    Ok(edit)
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
    let Ok(output) = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_encoder_names(&String::from_utf8_lossy(&output.stdout))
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
/// Export a trimmed/audio-adjusted copy as a new file without touching the
/// source. `cancel` aborts and removes the partial file; `progress` receives
/// permille (0..=1000) from FFmpeg's progress stream.
pub fn export_project(
    target: &str,
    format: &str,
    start_ms: u64,
    end_ms: u64,
    mute: bool,
    volume_percent: u32,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
) -> Result<PathBuf, &'static str> {
    let source = valid_media_path(target)?;
    if end_ms <= start_ms {
        return Err("裁剪范围无效");
    }
    if !(0..=200).contains(&volume_percent) {
        return Err("裁剪范围无效");
    }
    let format = format.to_lowercase();
    if !matches!(format.as_str(), "mp4" | "webm" | "gif") {
        return Err("不支持的导出格式");
    }
    let ffmpeg = media_ffmpeg()?;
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
    let output = unique_export_path(&source, &format)?;
    let duration = end_ms.saturating_sub(start_ms);
    let mut command = Command::new(&ffmpeg);
    command
        .args(["-y", "-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", start_ms as f64 / 1000.0))
        .arg("-i")
        .arg(&source)
        .arg("-t")
        .arg(format!("{:.3}", duration as f64 / 1000.0));
    match format.as_str() {
        "mp4" => {
            if mute {
                command.arg("-an");
            } else {
                if volume_percent != 100 {
                    command
                        .arg("-af")
                        .arg(format!("volume={:.2}", f64::from(volume_percent) / 100.0));
                }
                command.args(["-c:a", "aac", "-b:a", "160k"]);
            }
            command.args([
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
                "-movflags", "+faststart",
            ]);
        }
        "webm" => {
            if mute {
                command.arg("-an");
            } else {
                if volume_percent != 100 {
                    command
                        .arg("-af")
                        .arg(format!("volume={:.2}", f64::from(volume_percent) / 100.0));
                }
                command.args(["-c:a", "libvorbis", "-q:a", "5"]);
            }
            command.args([
                "-c:v", "libvpx", "-b:v", "0", "-crf", "32", "-deadline", "realtime",
                "-cpu-used", "8", "-pix_fmt", "yuv420p",
            ]);
        }
        _ => {
            command.args([
                "-an",
                "-vf",
                "fps=12,scale=480:-1:flags=lanczos,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse",
                "-loop",
                "0",
            ]);
        }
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
    if let Some(stdout) = child.stdout.take() {
        use std::io::BufRead;
        let reader = std::io::BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&output);
                return Err("已取消导出");
            }
            let Ok(line) = line else { break };
            if let Some(value) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
                if let Ok(microseconds) = value.trim().parse::<u64>() {
                    let done_ms = (microseconds / 1000).min(duration);
                    let permille = ((u128::from(done_ms) * 1000) / u128::from(duration.max(1))).min(1000) as u32;
                    progress.store(permille, Ordering::Release);
                }
            } else if line.starts_with("progress=end") {
                progress.store(1000, Ordering::Release);
            }
        }
    }
    let status = child.wait().map_err(|_| "导出失败")?;
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&output);
        return Err("已取消导出");
    }
    if !status.success()
        || !output.is_file()
        || fs::metadata(&output).map(|meta| meta.len() == 0).unwrap_or(true)
    {
        let _ = fs::remove_file(&output);
        return Err("导出失败");
    }
    progress.store(1000, Ordering::Release);
    Ok(output)
}

/// Probe only the duration for a project whose stored metadata is incomplete.
pub fn media_duration_ms(target: &str) -> u64 {
    let Ok(path) = valid_media_path(target) else {
        return 0;
    };
    let Ok(ffmpeg) = media_ffmpeg() else {
        return 0;
    };
    probe_media(Some(&ffmpeg), &path).0
}

/// Generate a PNG thumbnail for a recording using FFmpeg's single-frame seek.
pub fn video_thumbnail(target: &str, time_ms: u64, max_width: u32) -> Result<Vec<u8>, &'static str> {
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let width = max_width.clamp(64, 1024);
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", time_ms.min(u64::from(u32::MAX)) as f64 / 1000.0))
        .arg("-i")
        .arg(&path)
        .args(["-frames:v", "1", "-an", "-vf"])
        .arg(format!("scale={width}:-2"))
        .args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "无法生成缩略图")?;
    if !output.status.success() || output.stdout.len() < 8 || output.stdout[..8] != PNG_SIGNATURE {
        return Err("无法生成缩略图");
    }
    Ok(output.stdout)
}

/// A frame-streaming FFmpeg session for the built-in player. Frames arrive as
/// complete PNG documents; seeking replaces the session so stale frames can
/// never be delivered to the new position.
pub struct PlayerSession {
    child: Child,
    latest: Arc<Mutex<Option<Vec<u8>>>>,
    finished: Arc<AtomicBool>,
    reader: Option<thread::JoinHandle<()>>,
}
impl PlayerSession {
    pub fn take_latest(&self) -> Option<Vec<u8>> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
fn read_exact_or_end(reader: &mut impl Read, buffer: &mut [u8]) -> bool {
    let mut offset = 0usize;
    while offset < buffer.len() {
        match reader.read(&mut buffer[offset..]) {
            Ok(0) => return false,
            Ok(count) => offset += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    true
}
fn read_png_frame(reader: &mut impl Read) -> Option<Vec<u8>> {
    let mut signature = [0u8; 8];
    if !read_exact_or_end(reader, &mut signature) || signature != PNG_SIGNATURE {
        return None;
    }
    let mut frame = Vec::with_capacity(64 * 1024);
    frame.extend_from_slice(&signature);
    loop {
        let mut header = [0u8; 8];
        if !read_exact_or_end(reader, &mut header) {
            return None;
        }
        let length = u32::from_be_bytes(header[0..4].try_into().ok()?) as usize;
        if length > 32 * 1024 * 1024 {
            return None;
        }
        let mut body = vec![0u8; length + 4];
        if !read_exact_or_end(reader, &mut body) {
            return None;
        }
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&body);
        if &header[4..8] == b"IEND" {
            return Some(frame);
        }
    }
}
pub fn start_player(
    target: &str,
    start_ms: u64,
    fps: u32,
    max_width: u32,
) -> Result<PlayerSession, &'static str> {
    let path = valid_media_path(target)?;
    let ffmpeg = media_ffmpeg()?;
    let fps = fps.clamp(1, 30);
    let width = max_width.clamp(160, 1920);
    let mut child = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", start_ms.min(u64::from(u32::MAX)) as f64 / 1000.0))
        .arg("-i")
        .arg(&path)
        .args(["-an", "-vf"])
        .arg(format!("fps={fps},scale={width}:-2"))
        .args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "无法启动播放器")?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("无法启动播放器");
    };
    let latest: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let finished = Arc::new(AtomicBool::new(false));
    let thread_latest = latest.clone();
    let thread_finished = finished.clone();
    let reader = match thread::Builder::new()
        .name("highlighter-player".into())
        .spawn(move || {
            while let Some(frame) = read_png_frame(&mut stdout) {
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
        latest,
        finished,
        reader: Some(reader),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_probe_parses_duration_and_audio_tracks() {
        let sample = "Input #0, matroska,webm, from 'x.webm':\n  Duration: 00:01:41.08, start: 0.000000, bitrate: 100 kb/s\n  Stream #0:0: Video: vp8\n  Stream #0:1: Audio: vorbis\n";
        let (duration, tracks) = parse_ffmpeg_info(sample);
        assert_eq!(duration, 101_080);
        assert_eq!(tracks, vec!["audio"]);
        let silent = parse_ffmpeg_info("  Duration: 00:00:00.50, start: 0.0\n  Stream #0:0: Video: vp8");
        assert_eq!(silent, (500, Vec::new()));
        assert_eq!(parse_hms_ms("N/A"), None);
    }

    #[test]
    fn project_ids_and_tracks_are_stable_and_typed() {
        assert_eq!(legacy_id("C:\\Videos\\a.webm"), legacy_id("c:\\videos\\A.WEBM"));
        assert_ne!(legacy_id("C:\\Videos\\a.webm"), legacy_id("C:\\Videos\\b.webm"));
        assert_eq!(tracks_from_mask(3), vec!["system", "microphone"]);
        assert_eq!(tracks_from_mask(1), vec!["system"]);
        assert!(tracks_from_mask(0).is_empty());
        let existing = Vec::new();
        assert_ne!(unique_id(&existing), unique_id(&existing));
        assert_eq!(
            parse_encoder_names("Encoders:\n V....D libx264 H.264\n A....D aac AAC\n V..... gif GIF\n"),
            vec!["libx264", "aac", "gif"]
        );
    }
}
