//! Screenshot history owns completed PNGs in its own directory. Edited
//! versions may also contain account-protected annotation commands.
//! Filenames are authoritative. The per-process catalog is always disposable.
use super::{Snapshot, dib, export, save};
use crate::preferences;
mod cache;
mod capacity;
pub use capacity::{Cleanup, capacity_mib, set_capacity_mib, CAPACITIES};
mod catalog;
mod change;
mod comparison;
pub use comparison::{ComparisonImage, Difference, Differences};
pub(super) use comparison::comparison_size;
mod copy;
pub(super) use copy::Writes;
mod identity;
mod index;
use identity::{Identity, stamp};
mod layers;
mod location;
mod region;
mod revision;
mod rows;
pub mod storyboard;
#[cfg(test)]
mod tests;
mod thumbnail;
pub(crate) use revision::remove_png_and_preview;
pub(crate) use thumbnail::ThumbnailBuilder;
pub use index::{Ocr, OcrDraft, OcrScope, OcrSearch, index_access, matches_text};
pub(super) use layers::Base;
pub(crate) use layers::MAX_LAYERS;
pub(crate) use location::checked_local;
use location::{Folder, directory};
pub(crate) fn legacy_target(create: bool) -> Result<Option<(PathBuf, String)>, &'static str> {
    match directory(create) {
        Ok(folder) => Ok(Some((folder.path, folder.prefix))),
        Err(error) if !create && error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("截图历史目录不可用，无法导入原版截图。"),
    }
}
pub use location::{history_directory, set_history_directory};
pub(crate) use revision::{Edit, EditInput, IDENTITY, Revision, Saved};
use std::{
    fs,
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{HWND, SYSTEMTIME},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::DataExchange::GetClipboardOwner,
    System::SystemInformation::GetLocalTime,
    UI::WindowsAndMessaging::GetForegroundWindow,
};

const KEY: &str = "ScreenshotHistory";
const LIMIT: &str = "ScreenshotHistoryLimit";
pub fn enabled() -> bool {
    preferences::get(KEY) != Some(0)
}
pub fn set_enabled(on: bool) -> bool {
    preferences::set(KEY, on as u32)
}
pub fn limit() -> u32 {
    preferences::get(LIMIT).unwrap_or(200).clamp(10, 1000)
}
pub fn set_limit(n: u32) -> bool {
    (10..=1000).contains(&n) && preferences::set(LIMIT, n)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Region,
    Long,
    Focus,
    Quick,
    SaveAs,
    History,
    Canvas,
}
impl Source {
    pub const ALL: [Self; 7] = [
        Self::Region,
        Self::Long,
        Self::Focus,
        Self::Quick,
        Self::SaveAs,
        Self::History,
        Self::Canvas,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Region => "区域截图",
            Self::Long => "长截图",
            Self::Focus => "焦点窗口",
            Self::Quick => "快速保存",
            Self::SaveAs => "另存为",
            Self::History => "历史编辑",
            Self::Canvas => "全屏画布",
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Long => "long",
            Self::Focus => "focus",
            Self::Quick => "quick",
            Self::SaveAs => "save",
            Self::History => "edit",
            Self::Canvas => "canvas",
        }
    }
}

fn regular(path: &Path) -> io::Result<u64> {
    #[cfg(test)]
    tests::PROBES.update(|n| n + 1);
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(m.len())
}
fn bounded(path: &Path, max: u64) -> Option<Vec<u8>> {
    let n = regular(path).ok()?;
    if n > max {
        return None;
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut data)
        .ok()?;
    (data.len() as u64 == n).then_some(data)
}
#[derive(Clone, Debug)]
pub struct Item {
    folder: Arc<Folder>,
    id: String,
    file: Identity,
    thumbnail_token: u64,
    ocr_token: u64,
    damaged: bool,
    replaced: bool,
    pub version: u32,
    previous: Arc<[Item]>,
    pub source: Source,
    pub width: u32,
    pub height: u32,
    pub date: String,
    pub bytes: u64,
    pub tags: Vec<String>,
    pub ocr: Ocr,
    pub ocr_scope: Option<OcrScope>,
}
impl Item {
    /// Isolated view tests only. An embedded null prevents opening any path
    /// relative to this folder, even if a test accidentally starts a reader.
    #[cfg(feature = "ui-test-fixtures")]
    pub fn synthetic(id: &str, width: u32, height: u32) -> Self {
        assert!(!id.is_empty() && !id.contains(['\\', '/', ':', '\0']));
        Self {
            folder: Arc::new(Folder {
                path: PathBuf::from("synthetic\0gallery"),
                prefix: "test".into(),
            }),
            id: id.into(),
            file: Identity::default(),
            thumbnail_token: 0,
            ocr_token: 0,
            damaged: false,
            replaced: false,
            version: 1,
            previous: Arc::default(),
            source: Source::Region,
            width,
            height,
            date: "2030-05-14 09:00".into(),
            bytes: 0,
            tags: Vec::new(),
            ocr: Ocr::Missing,
            ocr_scope: None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn reference_key(&self) -> Result<String, &'static str> {
        self.file.anchor(&self.id, self.bytes)
    }

    /// Resolve just one version, including after a later edit has become
    /// the document head. Never substitute another item with the same name.
    pub(crate) fn reference_preview(&self, key: &str) -> Option<Self> {
        let (id, _) = key.split_once('|')?;
        let index = if id == self.id {
            self.previous.len()
        } else {
            self.previous.iter().position(|item| item.id == id)?
        };
        let item = self.preview_at(index)?;
        (item.reference_key().ok()? == key).then_some(item)
    }

    fn parse(folder: &Arc<Folder>, name: &str, (bytes, file): (u64, Identity)) -> Option<Self> {
        let id = name.strip_suffix(".png")?;
        let (local, source, width, height, version) =
            parse_id(id.strip_prefix(folder.prefix.as_str())?)?;
        let date = format!(
            "{}-{}-{} {}:{}:{}",
            &local[..4],
            &local[4..6],
            &local[6..8],
            &local[8..10],
            &local[10..12],
            &local[12..]
        );
        Some(Self {
            folder: Arc::clone(folder),
            id: id.into(),
            version,
            previous: Arc::default(),
            file,
            thumbnail_token: 0,
            ocr_token: 0,
            damaged: false,
            replaced: false,
            date,
            width,
            height,
            source,
            bytes,
            tags: vec![],
            ocr: Ocr::Missing,
            ocr_scope: None,
        })
    }
}

// A file picker may be pointed back at a history file. Neither PNG nor PDF
// export is allowed to create or replace a managed revision under that name.
pub(super) fn managed_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|v| v.to_str()) else { return false };
    if !name.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("HN1-") || p.eq_ignore_ascii_case("HN2-")) {
        return false;
    }
    let Ok(folder) = directory(false) else { return false };
    if !name.get(..folder.prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(&folder.prefix)) {
        return false;
    }
    let tail = name[folder.prefix.len()..].to_ascii_lowercase();
    if tail.strip_suffix(".png").and_then(parse_id).is_none() {
        return false;
    }
    let parent = path.parent().and_then(|p| p.canonicalize().ok());
    match (parent, folder.path.canonicalize()) {
        (Some(a), Ok(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
        _ => true,
    }
}

fn parse_id(id: &str) -> Option<(&str, Source, u32, u32, u32)> {
    let (id, version) = match id.split_once("-v") {
        None => (id, 1),
        Some((root, suffix)) if suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_digit()) => {
            let version = suffix.parse::<u32>().ok()?;
            if version < 2 {
                return None;
            }
            (root, version)
        }
        _ => return None,
    };
    let mut parts = id.split('-');
    let timestamp = parts.next()?;
    let local = parts.next()?;
    let source = parts.next()?;
    let width = parts.next()?.parse::<u32>().ok()?;
    let height = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some()
        || timestamp.len() != 20
        || local.len() != 14
        || !timestamp
            .bytes()
            .chain(local.bytes())
            .all(|b| b.is_ascii_digit())
        || width == 0
        || height == 0
        || width as u64 * height as u64 > 33_554_432
    {
        return None;
    }
    let source = Source::ALL.into_iter().find(|s| s.code() == source)?;
    Some((local, source, width, height, version))
}

impl Item {
    fn path(&self, ext: &str) -> io::Result<PathBuf> {
        if directory(false)? != *self.folder {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(self.folder.path.join(&self.id).with_extension(ext))
    }
    pub fn original(&self) -> Option<PathBuf> {
        let path = self.path("png").ok()?;
        (stamp(&path).ok()? == (self.bytes, self.file)).then_some(path)
    }
    pub fn thumbnail_token(&self) -> u64 {
        self.thumbnail_token
    }
    pub fn ocr_token(&self) -> u64 {
        self.ocr_token
    }
    pub fn same_file(&self, other: &Self) -> bool {
        self.id == other.id
            && self.folder == other.folder
            && self.file == other.file
            && self.bytes == other.bytes
    }
    pub fn same_document(&self, other: &Self) -> bool {
        // Preserve selection when the head advances or rolls back, but never
        // transfer a pending destructive selection to a replacement capture.
        let base = |item: &Self| item.previous.first().unwrap_or(item).file;
        self.folder == other.folder
            && self.document_id() == other.document_id()
            && base(self) == base(other)
            && (self.id != other.id || self.same_file(other))
    }
    pub fn thumbnail(&self) -> Option<(u32, u32, Vec<u8>)> {
        if self.damaged {
            return None;
        }
        let path = self.original()?.with_extension("thumb");
        if self.replaced && stamp(&path).ok()?.1.changed <= self.file.changed {
            return None;
        }
        let mut data = bounded(&path, 280 * 160 * 4 + 8)?;
        let w = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
        let h = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
        if !(1..=280).contains(&w)
            || !(1..=160).contains(&h)
            || data.len() != 8 + (w * h * 4) as usize
        {
            return None;
        }
        data.drain(..8);
        Some((w, h, data))
    }
    pub fn set_tags(&self, tags: &[String]) -> Result<(), &'static str> {
        let path = self
            .original()
            .ok_or("截图文件不存在")?
            .with_file_name(self.document_id())
            .with_extension("tags");
        if tags.len() > 8
            || tags.iter().any(|s| {
                s.trim().is_empty()
                    || s.encode_utf16().count() > 24
                    || s.chars().any(char::is_control)
            })
        {
            return Err("最多 8 个标签，每个标签不超过 24 个字符");
        }
        export::file::write_to(path, |mut out| {
            out.write_all(tags.join("\n").as_bytes())?;
            out.flush()
        })
    }
}
// Export the active library or one explicitly selected, marked library.
// Normalize its namespace so a restored copy can live in Captures-v1.
pub(crate) fn backup_library(external: Option<&Path>) -> io::Result<(PathBuf, String)> {
    if let Some(path) = external {
        return location::external_library(path);
    }
    if let Some(path) = location::custom()? {
        return location::external_library(&path);
    }
    Ok((
        crate::settings::data_root()?.join("Captures-v1"),
        "HN1-".into(),
    ))
}

pub(crate) fn managed_capture(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(ext, "png" | "tags" | "ocr" | "thumb")
        || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return false;
    }
    stem.strip_prefix("HN1-").and_then(parse_id).is_some()
}

/// Stable across a new file, timestamp change or watcher rebuild. The
/// namespace distinguishes a newly initialized custom folder on the same disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryId {
    volume: u32,
    index: u64,
    namespace: String,
}

#[derive(Clone)]
pub struct DocumentKey {
    id: String,
    base: Identity,
    head: Identity,
    version: u32,
}

impl Item {
    /// A bookmark never retains a path, version list, image, or file handle.
    pub fn document_key(&self) -> DocumentKey {
        DocumentKey {
            id: self.document_id().to_owned(),
            base: self.previous.first().unwrap_or(self).file,
            head: self.file,
            version: self.version,
        }
    }

    pub fn matches_key(&self, key: &DocumentKey) -> bool {
        self.document_id() == key.id
            && self.previous.first().unwrap_or(self).file == key.base
            && (self.version != key.version || self.file == key.head)
    }
}

#[derive(Default)]
pub struct Listing {
    pub directory: Option<DirectoryId>,
    pub items: Vec<Item>,
}

pub fn list() -> Result<Vec<Item>, &'static str> {
    list_with_refresh(false)
}
pub fn list_with_refresh(force: bool) -> Result<Vec<Item>, &'static str> {
    listing(force).map(|page| page.items)
}

pub fn listing(force: bool) -> Result<Listing, &'static str> {
    let dir = match directory(false) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Listing::default()),
        Err(_) => return Err("无法读取截图历史目录"),
    };
    match catalog::listing(dir, force) {
        Ok(page) => Ok(page),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Err("截图历史目录已切换，请刷新"),
        Err(_) => Err("无法读取截图历史目录"),
    }
}

mod pdf_batch;
pub use pdf_batch::{export_pdf, PdfFailure, PDF_LIMIT, PDF_VOLUME};
mod pagination;
pub use pagination::WidthPages;

static WRITER: Mutex<()> = Mutex::new(());
static PENDING: Mutex<Vec<(usize, JoinHandle<()>)>> = Mutex::new(Vec::new());
// Publication can finish after the home window has regained focus. Its HWND
// is registered on the host thread, but the writer cannot consult host TLS.
static HOME: Mutex<(usize, u32)> = Mutex::new((0, 0));
pub(crate) fn register_home(window: HWND, pid: u32) {
    *HOME.lock().unwrap_or_else(|e| e.into_inner()) = (window as usize, pid);
}
fn notify_home() {
    let (panel, pid) = *HOME.lock().unwrap_or_else(|e| e.into_inner());
    notify(panel, pid);
}
fn notify(panel: usize, pid: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW};
    let mut owner = 0;
    let panel = panel as HWND;
    unsafe {
        if pid != 0 && GetWindowThreadProcessId(panel, &mut owner) != 0 && owner == pid {
            PostMessageW(panel, crate::image_pin::HISTORY_CHANGED, 0, 0);
        }
    }
}
fn failure() {
    let _ = preferences::set("CaptureHistoryMissed", 1);
}
pub enum Warning {
    Write,
    Cleanup,
}
pub fn take_warning() -> Option<Warning> {
    let warning = match preferences::get("CaptureHistoryMissed") {
        Some(1) => Some(Warning::Write),
        Some(2) => Some(Warning::Cleanup),
        _ => None,
    };
    if warning.is_some() {
        let _ = preferences::set("CaptureHistoryMissed", 0);
    }
    warning
}
fn published(dir: Folder, path: &Path, protect: Option<&str>) {
    // The PNG is already durable. A cleanup error must not be reported as
    // a failed save or trigger another copy of the user's capture.
    if catalog::published(dir, path, protect).is_err()
        && preferences::get("CaptureHistoryMissed") != Some(1)
    {
        let _ = preferences::set("CaptureHistoryMissed", 2);
    }
}
fn persist(
    source: Source,
    frame: (u32, u32, &[u8]),
    alpha: bool,
    top: bool,
    saved: Option<fs::File>,
) -> Result<(), &'static str> {
    let (w, h, bytes) = (frame.0 as usize, frame.1 as usize, frame.2);
    if w == 0 || h == 0 || w.saturating_mul(h) > 33_554_432 || bytes.len() != w * h * 4 {
        return Err("截图超过历史上限");
    }
    let small = thumbnail(w, h, bytes, alpha, top);
    publish(source, w, h, &small, |out| {
        archive_png(saved, frame, alpha, top, out)
    })
}

fn archive_png(
    saved: Option<fs::File>,
    frame: (u32, u32, &[u8]),
    alpha: bool,
    top: bool,
    out: io::BufWriter<&fs::File>,
) -> io::Result<()> {
    archive_stream(saved, out, |dest| save::encode_frame(frame, alpha, top, dest))
}

pub(super) fn archive_stream(
    saved: Option<fs::File>,
    mut out: io::BufWriter<&fs::File>,
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> io::Result<()> {
    use std::io::Seek;
    let Some(mut file) = saved else {
        return encode(out);
    };
    // This exclusively held handle was created for this frame. Never reopen
    // a user-controlled path or buffer the whole encoded image.
    let expected = file.metadata()?.len();
    file.rewind()?;
    if expected == 0 || io::copy(&mut file, &mut out)? != expected {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    out.flush()
}

// Save-as can replace a confirmed destination. History cannot: keep the PNG
// invisible until fully written and never replace an existing file on commit.
fn write_new(
    path: &Path,
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> Result<(), &'static str> {
    write_changed(path, None, encode).map(|_| ())
}
fn write_changed(
    path: &Path,
    previous: Option<&Path>,
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> Result<bool, &'static str> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    // A stale staging file from an interrupted write must not reserve the
    // next revision number indefinitely.
    let temp = path.with_extension(format!(
        "{}.{}.writing",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let file = fs::File::create_new(&temp).map_err(|_| "无法写入截图历史")?;
    let result = encode(io::BufWriter::with_capacity(65536, &file)).and_then(|_| file.sync_all());
    drop(file);
    if result.is_ok()
        && let Some(previous) = previous
        && revision::same_png(previous, &temp).unwrap_or(false)
    {
        let _ = fs::remove_file(temp);
        return Ok(false);
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    if result.is_err() || unsafe { MoveFileW(wide(&temp).as_ptr(), wide(path).as_ptr()) } == 0 {
        let _ = fs::remove_file(temp);
        return Err("无法保存截图历史，请检查目录权限和同名文件");
    }
    Ok(true)
}

fn publish(
    source: Source,
    w: usize,
    h: usize,
    small: &[u8],
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> Result<(), &'static str> {
    let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    if !enabled() {
        return Ok(());
    }
    let dir = directory(true).map_err(|_| "无法写入截图历史")?;
    let path = new_path(&dir, source, w, h)?;
    write_pair(&path, small, encode)?;
    published(dir, &path, None);
    notify_home();
    Ok(())
}

fn write_pair(
    path: &Path,
    small: &[u8],
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> Result<(), &'static str> {
    let thumb = path.with_extension("thumb");
    let side = write_new(&thumb, |mut out| {
        out.write_all(small)?;
        out.flush()
    });
    if let Err(e) = write_new(path, encode) {
        if side.is_ok() {
            let _ = fs::remove_file(thumb);
        }
        return Err(e);
    }
    Ok(())
}

fn new_path(dir: &Folder, source: Source, w: usize, h: usize) -> Result<PathBuf, &'static str> {
    let mut time = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut time) };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = format!(
        "{}{stamp:020}-{:04}{:02}{:02}{:02}{:02}{:02}-{}-{w}-{h}.png",
        dir.prefix,
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        source.code()
    );
    let path = dir.path.join(name);
    if ["png","thumb","tags","ocr"].iter().any(|ext| {
        !matches!(fs::symlink_metadata(path.with_extension(ext)), Err(e) if e.kind() == io::ErrorKind::NotFound)
    }) {
        return Err("历史名称冲突");
    }
    Ok(path)
}

fn thumbnail(w: usize, h: usize, bytes: &[u8], alpha: bool, top: bool) -> Vec<u8> {
    let mut small = ThumbnailBuilder::new(w, h);
    for y in 0..h {
        let row = if top { y } else { h - 1 - y };
        small.push_bgra(&bytes[row * w * 4..(row + 1) * w * 4], alpha)
            .expect("validated capture row");
    }
    small.finish().expect("complete capture frame")
}

pub(super) fn long_saved(
    w: usize,
    h: usize,
    thumbnail: Option<Vec<u8>>,
    saved: Option<fs::File>,
    encode: impl FnOnce(io::BufWriter<&fs::File>) -> io::Result<()>,
) -> Option<&'static str> {
    if !enabled() { return None; }
    let reason = match thumbnail {
        None if w.saturating_mul(h) > 33_554_432 => "PNG 已保存，长图超过历史上限",
        None => "PNG 已保存，截图历史写入失败",
        Some(small) => {
            if publish(Source::Long, w, h, &small, |out| archive_stream(saved, out, encode)).is_ok() {
                return None;
            }
            "PNG 已保存，截图历史写入失败"
        }
    };
    failure();
    Some(reason)
}
pub(super) fn saved(
    image: &Snapshot,
    source: Source,
    saved: Option<fs::File>,
) -> Result<(), &'static str> {
    if enabled() && persist(source, image.frame(), image.alpha, false, saved).is_err() {
        failure();
        return Err("PNG 已保存，截图历史写入失败");
    }
    Ok(())
}

pub(super) enum Frame {
    Image(super::pin_snapshot::Input),
    Bytes(u32, u32, Vec<u8>, bool),
}
impl Frame {
    pub(super) fn packed(data: &dib::Packed) -> Option<Self> {
        data.inspect(|bytes| {
            let n = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
            let w = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
            let h = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
            if n != 40
                || w as u64 * h as u64 > 33_554_432
                || bytes.len() != n + (w * h) as usize * 4
            {
                return None;
            }
            let mut pixels = vec![];
            pixels.try_reserve_exact(bytes.len() - n).ok()?;
            pixels.extend_from_slice(&bytes[n..]);
            Some(Self::Bytes(w, h, pixels, false))
        })?
    }
    pub(super) fn submit(self, source: Source) {
        if enabled() {
            Writes::history(source).submit(self);
        }
    }
}
pub(crate) fn finish() {
    let jobs = std::mem::take(&mut *PENDING.lock().unwrap_or_else(|e| e.into_inner()));
    for (_, job) in jobs {
        let _ = job.join();
    }
}
pub fn copy_bgra(
    owner: isize,
    sequence: u32,
    w: u32,
    h: u32,
    pixels: &[u8],
) -> Result<(), &'static str> {
    let window = owner as HWND;
    let image = dib::Packed::from_top_down(w as usize, h as usize, pixels).ok_or("无法准备图片")?;
    let prior = (sequence, unsafe { GetClipboardOwner() });
    image.copy_capture(window, prior, || unsafe { GetForegroundWindow() == window })
}
