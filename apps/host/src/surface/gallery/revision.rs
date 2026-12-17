//! Legacy PNGs are immutable version 1. New versions share the document
//! stem; only a complete, atomically renamed PNG advances the visible head.
use super::*;
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

const KEEP: u32 = 20;
const MAX_VERSION: u32 = 99_999_999;
pub(crate) const IDENTITY: usize = 160;
const CHANGED: &str = "原截图已变更或被占用，请刷新截图历史后重试";

pub(super) fn group(mut files: Vec<Item>) -> Vec<Item> {
    // A fixed-width suffix sorts numerically. Keep the original position
    // even when the user edits a capture made weeks ago.
    files.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let mut documents = Vec::new();
    while let Some(mut head) = files.pop() {
        let mut first = files.len();
        while first > 0 && files[first - 1].document_id() == head.document_id() {
            first -= 1;
        }
        if first < files.len() {
            head.previous = files.split_off(first).into();
        }
        documents.push(head);
    }
    documents
}

impl Item {
    pub fn document_id(&self) -> &str {
        self.id.split_once("-v").map_or(&self.id, |(id, _)| id)
    }

    pub fn document_bytes(&self) -> u64 {
        self.previous
            .iter()
            .fold(self.bytes, |total, row| total.saturating_add(row.bytes))
    }

    pub fn version_count(&self) -> usize {
        self.previous.len() + 1
    }

    pub fn version_at(&self, index: usize) -> Option<u32> {
        self.entry_at(index).map(|item| item.version)
    }

    fn entry_at(&self, index: usize) -> Option<&Self> {
        if index == self.previous.len() {
            Some(self)
        } else {
            self.previous.get(index)
        }
    }

    // Only the head and explicitly requested previews need their own size.
    // A style change can alter the dimensions of a flattened revision.
    pub fn preview_at(&self, index: usize) -> Option<Self> {
        let mut item = self.entry_at(index)?.clone();
        let path = item.original()?;
        item.dimensions(&path).then_some(item)
    }

    pub(super) fn dimensions(&mut self, path: &Path) -> bool {
        if self.version == 1 {
            return true;
        }
        let mut header = [0u8; 24];
        if fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_err()
            || header[..16] != *b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
        {
            return false;
        }
        let width = u32::from_be_bytes(header[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(header[20..24].try_into().unwrap());
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 33_554_432 {
            return false;
        }
        self.width = width;
        self.height = height;
        true
    }

    fn path_for(&self, version: u32) -> PathBuf {
        self.folder
            .path
            .join(format!("{}-v{version:08}.png", self.document_id()))
    }

    // A stale version-1 editor must not recreate version 2 after it has
    // already rotated out. Query only this document's version suffixes.
    fn revisions(&self) -> Option<Vec<u32>> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::{
                ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE,
            },
            Storage::FileSystem::{FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW},
        };
        let stem = format!("{}-v", self.document_id());
        let pattern = self.folder.path.join(format!("{stem}????????.png"));
        let wide = pattern
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let mut data = WIN32_FIND_DATAW::default();
        let mut versions = vec![];
        unsafe {
            let search = FindFirstFileW(wide.as_ptr(), &mut data);
            if search == INVALID_HANDLE_VALUE {
                return (GetLastError() == ERROR_FILE_NOT_FOUND).then_some(versions);
            }
            let complete = loop {
                let n = data
                    .cFileName
                    .iter()
                    .position(|&u| u == 0)
                    .unwrap_or(data.cFileName.len());
                if let Ok(name) = String::from_utf16(&data.cFileName[..n])
                    && let Some(digits) = name
                        .strip_prefix(&stem)
                        .and_then(|s| s.strip_suffix(".png"))
                    && digits.len() == 8
                    && digits.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(version) = digits.parse::<u32>()
                    && version >= 2
                {
                    if version > self.version {
                        break false;
                    }
                    versions.push(version);
                }
                if FindNextFileW(search, &mut data) == 0 {
                    break GetLastError() == ERROR_NO_MORE_FILES;
                }
            };
            FindClose(search);
            if !complete {
                return None;
            }
        }
        versions.sort_unstable();
        Some(versions)
    }

    // Deletion runs in the home process and the writer in the host.
    // While either one owns the current PNG, the other can't claim it.
    fn claim(&self, delete: bool) -> Option<(fs::File, Vec<u32>)> {
        let path = self.original()?;
        let share = if delete {
            FILE_SHARE_READ | FILE_SHARE_DELETE
        } else {
            FILE_SHARE_READ
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .write(delete)
            .share_mode(share)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (meta.len(), meta.last_write_time()) != (self.bytes, self.modified)
        {
            return None;
        }
        Some((file, self.revisions()?))
    }

    pub fn remove(&self) -> bool {
        let Some(_claim) = self.claim(true) else {
            return false;
        };
        // Keep the current version visible if removal of a previous one failed.
        for revision in self.previous.iter().rev().chain(std::iter::once(self)) {
            let Some(path) = revision.original() else {
                return false;
            };
            if !remove_file(&path) {
                return false;
            }
        }
        true
    }

    // The edit mapping carries a validated, namespace-relative identity,
    // never a filesystem path. Reject files changed since the grid was read.
    pub(crate) fn identity(&self) -> Option<[u8; IDENTITY]> {
        self.original()?;
        let mut data = [0; IDENTITY];
        data[..8].copy_from_slice(&self.bytes.to_le_bytes());
        data[8..16].copy_from_slice(&self.modified.to_le_bytes());
        data.get_mut(16..16 + self.id.len())?
            .copy_from_slice(self.id.as_bytes());
        Some(data)
    }
}

fn remove_file(path: &Path) -> bool {
    if regular(path).is_err() || fs::remove_file(path).is_err() {
        return false;
    }
    for ext in ["thumb", "tags", "ocr"] {
        let side = path.with_extension(ext);
        if regular(&side).is_ok() {
            let _ = fs::remove_file(side);
        }
    }
    true
}

// A session survives repeated Ctrl+S. Only its own successful writes may
// advance the expected head. No UI or editor pointers cross threads.
#[derive(Clone)]
pub(crate) struct Edit {
    current: Arc<Mutex<(Item, u64)>>,
    panel: usize,
    pid: u32,
}

#[derive(Clone)]
pub(crate) struct Revision {
    edit: Edit,
    order: u64,
}

impl Edit {
    pub(crate) fn open(
        identity: &[u8],
        width: u32,
        height: u32,
        panel: HWND,
        pid: u32,
    ) -> Option<Self> {
        if identity.len() != IDENTITY {
            return None;
        }
        let bytes = u64::from_le_bytes(identity[..8].try_into().ok()?);
        let modified = u64::from_le_bytes(identity[8..16].try_into().ok()?);
        let id = std::str::from_utf8(&identity[16..])
            .ok()?
            .trim_end_matches('\0');
        if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        let folder = Arc::new(directory(false).ok()?);
        let mut item = Item::parse(&folder, &format!("{id}.png"), (bytes, modified))?;
        let path = item.original()?;
        if item.source == Source::Long
            || !item.dimensions(&path)
            || (item.width, item.height) != (width, height)
        {
            return None;
        }
        Some(Self {
            current: Arc::new(Mutex::new((item, 0))),
            panel: panel as usize,
            pid,
        })
    }

    fn notify(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW};
        let panel = self.panel as HWND;
        let mut pid = 0;
        unsafe {
            if GetWindowThreadProcessId(panel, &mut pid) != 0 && pid == self.pid {
                PostMessageW(panel, crate::image_pin::HISTORY_CHANGED, 0, 0);
            }
        }
    }

    pub(crate) fn request(&self) -> Revision {
        use std::sync::atomic::{AtomicU64, Ordering};
        static REQUESTS: AtomicU64 = AtomicU64::new(0);
        Revision {
            edit: self.clone(),
            order: REQUESTS.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }
}

pub(super) fn same_png(path: &Path, candidate: &Path) -> io::Result<bool> {
    if regular(path)? != regular(candidate)? {
        return Ok(false);
    }
    let mut old = fs::File::open(path)?;
    let mut new = fs::File::open(candidate)?;
    let mut buf = vec![0; 128 * 1024];
    let (a, b) = buf.split_at_mut(64 * 1024);
    loop {
        let n = old.read(a)?;
        if n == 0 {
            return Ok(true);
        }
        new.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

impl Revision {
    pub(crate) fn save(
        &self,
        frame: (u32, u32, &[u8]),
        alpha: bool,
        top: bool,
    ) -> Result<(), &'static str> {
        let (w, h, pixels) = frame;
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 33_554_432
            || pixels.len() != w as usize * h as usize * 4
        {
            return Err("截图超过历史上限");
        }
        let _writer = WRITER.lock().map_err(|_| CHANGED)?;
        let mut state = self.edit.current.lock().map_err(|_| CHANGED)?;
        let (base, committed) = &mut *state;
        // A later Copy or Pin job can finish before a queued Ctrl+S.
        if *committed >= self.order {
            return Ok(());
        }
        if !enabled() {
            return Err("截图历史已关闭，未保存");
        }
        if base.version >= MAX_VERSION {
            return Err("版本号已达上限，请另存图片");
        }
        let (_claim, versions) = base.claim(false).ok_or(CHANGED)?;
        let old = base.original().ok_or(CHANGED)?;
        let next = base.version + 1;
        let path = base.path_for(next);
        let thumb = path.with_extension("thumb");
        if ["thumb", "ocr", "tags"].into_iter().any(|ext| {
            !matches!(fs::symlink_metadata(path.with_extension(ext)), Err(e) if e.kind() == io::ErrorKind::NotFound)
        }) {
            return Err("新版本文件已存在，请刷新截图历史");
        }
        let result = write_changed(&path, Some(&old), |out| {
            save::encode_frame(frame, alpha, top, out)?;
            if !enabled() || base.original().as_ref() != Some(&old) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        if result? {
            (base.bytes, base.modified) = stamp(&path).map_err(|_| CHANGED)?;
            base.id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or(CHANGED)?
                .to_owned();
            base.version = next;
            base.width = w;
            base.height = h;
            // An interrupted thumbnail write must not block the next save.
            // The grid can open the finished PNG even without this cache.
            let small = thumbnail(w as usize, h as usize, pixels, alpha, top);
            let _ = write_new(&thumb, |mut out| {
                out.write_all(&small)?;
                out.flush()
            });
            // V1 stays as the immutable source. Keep it and the last 19
            // outputs, so an old document never grows without bound.
            let expired = versions.len().saturating_sub((KEEP - 2) as usize);
            for old_version in versions.into_iter().take(expired) {
                // A viewer may still hold the old image. The next
                // successful save repeats retention for the whole set.
                let _ = remove_file(&base.path_for(old_version));
            }
            self.edit.notify();
        }
        *committed = self.order;
        Ok(())
    }
}
