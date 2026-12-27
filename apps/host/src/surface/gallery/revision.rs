//! Legacy PNGs are immutable version 1. New versions share the document
//! stem; only a complete, atomically renamed PNG advances the visible head.
use super::*;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::Foundation::GENERIC_READ;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

const KEEP: u32 = 20;
const MAX_VERSION: u32 = 99_999_999;
pub(super) const ITEM_ID: usize = 160;
pub(crate) const IDENTITY: usize = 2 * ITEM_ID + 32 + 4;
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

    pub(crate) fn entry_at(&self, index: usize) -> Option<&Self> {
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
    pub(super) fn revisions(&self) -> Option<Vec<u32>> {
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
        let file = self.lock_png(delete)?;
        let versions = self.revisions()?;
        if delete
            && !versions.iter().copied().eq(self
                .previous
                .iter()
                .chain(std::iter::once(self))
                .map(|i| i.version)
                .filter(|&v| v > 1))
        {
            return None;
        }
        Some((file, versions))
    }

    // A stale editor may fork only while its source document still exists.
    // Hold the visible head against deletion, not just the old version.
    fn newer(&self, versions: &[u32]) -> Result<Option<fs::File>, &'static str> {
        let Some(&latest) = versions.last().filter(|&&v| v > self.version) else {
            return Ok(None);
        };
        let path = self.path_for(latest);
        let mut head = Item::parse(
            &self.folder,
            path.file_name().and_then(|s| s.to_str()).ok_or(CHANGED)?,
            stamp(&path).map_err(|_| CHANGED)?,
        )
        .ok_or(CHANGED)?;
        let file = head.lock_png(false).ok_or(CHANGED)?;
        if !head.dimensions(&path)
            || head.revisions().and_then(|v| v.last().copied()) != Some(latest)
        {
            return Err(CHANGED);
        }
        Ok(Some(file))
    }

    fn lock_png(&self, delete: bool) -> Option<fs::File> {
        let path = self.path("png").ok()?;
        let file = fs::OpenOptions::new()
            .access_mode(GENERIC_READ | if delete { DELETE } else { 0 })
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .ok()?;
        #[cfg(test)]
        tests::PROBES.update(|n| n + 1);
        if Identity::read(&file, false).ok()? != (self.bytes, self.file) {
            return None;
        }
        Some(file)
    }

    // V1 and the new head are already accounted for. For an upgraded
    // legacy or redacted document, a later flat PNG can be the immutable
    // base. Reserve its slot before considering older dependent versions.
    pub(super) fn trim(&self, versions: &[u32], anchor: u32) {
        let budget = (KEEP - 2) as usize;
        if versions.len() <= budget {
            return;
        }
        let mut keep = Vec::with_capacity(budget);
        if anchor > 1 {
            keep.push(anchor);
        }
        for &version in versions.iter().rev() {
            if keep.len() == budget {
                break;
            }
            if keep.contains(&version) {
                continue;
            }
            let Ok(base) = layers::dependency(&self.path_for(version)) else {
                // Never expire potential bases when their owner is busy.
                return;
            };
            if let Some(base) = base
                && base > 1
                && base < version
                && !keep.contains(&base)
                && versions.binary_search(&base).is_ok()
            {
                if keep.len() + 2 > budget {
                    continue;
                }
                keep.push(base);
            }
            keep.push(version);
        }
        for &old in versions.iter().rev() {
            if !keep.contains(&old) && !remove_file(&self.path_for(old), &self.folder.prefix) {
                // Retry on the next save. Leave earlier dependencies intact.
                break;
            }
        }
    }

    fn removal_handles(&self) -> Option<Vec<(&Self, fs::File)>> {
        let (head, _) = self.claim(true)?;
        // Claim every file in the confirmed snapshot before removing any.
        // Delete by handle; a same-name replacement must never be targeted.
        let mut previous = self
            .previous
            .iter()
            .rev()
            .map(|i| i.lock_png(true).map(|file| (i, file)))
            .collect::<Option<Vec<_>>>()?;
        if self.previous.first().unwrap_or(self).version > 1
            && !matches!(stamp(&self.folder.path.join(self.document_id()).with_extension("png")), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return None;
        }
        previous.push((self, head));
        Some(previous)
    }

    pub(super) fn available_for_cleanup(&self) -> bool {
        self.removal_handles().is_some()
    }

    pub fn remove(&self) -> bool {
        let Some(previous) = self.removal_handles() else { return false };
        let Ok(_guard) = cache::purge(
            &self.folder.path,
            &self.folder.prefix,
            previous.iter().map(|(item, _)| item.id()),
        ) else {
            return false;
        };
        for (index, (_, file)) in previous.iter().enumerate() {
            if !mark(file, true) {
                for (_, earlier) in &previous[..index] {
                    mark(earlier, false);
                }
                return false;
            }
        }
        for (revision, _) in &previous {
            remove_sides(
                &revision
                    .folder
                    .path
                    .join(&revision.id)
                    .with_extension("png"),
            );
        }
        // Close the delete-pending handles before releasing the cache mutex.
        drop(previous);
        true
    }

    // The edit mapping carries a validated, namespace-relative identity,
    // never a filesystem path. Reject files changed since the grid was read.
    pub(super) fn identity(&self) -> Option<[u8; ITEM_ID]> {
        self.original()?;
        let mut data = [0; ITEM_ID];
        data[..8].copy_from_slice(&self.bytes.to_le_bytes());
        data[8..16].copy_from_slice(&self.file.modified.to_le_bytes());
        data[16..24].copy_from_slice(&self.file.index.to_le_bytes());
        data[24..28].copy_from_slice(&self.file.volume.to_le_bytes());
        data[28..36].copy_from_slice(&self.file.changed.to_le_bytes());
        data.get_mut(36..36 + self.id.len())?
            .copy_from_slice(self.id.as_bytes());
        Some(data)
    }

    fn from_identity(identity: &[u8], folder: &Arc<Folder>) -> Option<Self> {
        let bytes = u64::from_le_bytes(identity[..8].try_into().ok()?);
        let modified = u64::from_le_bytes(identity[8..16].try_into().ok()?);
        let file = Identity {
            modified,
            index: u64::from_le_bytes(identity[16..24].try_into().ok()?),
            volume: u32::from_le_bytes(identity[24..28].try_into().ok()?),
            changed: i64::from_le_bytes(identity[28..36].try_into().ok()?),
        };
        let id = std::str::from_utf8(&identity[36..])
            .ok()?
            .trim_end_matches('\0');
        if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        let mut item = Item::parse(folder, &format!("{id}.png"), (bytes, file))?;
        let path = item.original()?;
        item.dimensions(&path).then_some(item)
    }
}

// Prepared on the gallery worker. Only decode the original when both its
// reference and the finished image authenticate. Never show a bare base
// on an error: the finished image could include a redaction.
pub(crate) struct EditInput {
    pub identity: [u8; IDENTITY],
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub layers: Vec<u8>,
    pub degraded: bool,
}

impl EditInput {
    pub fn prepare(
        head: &Item,
        decode: impl Fn(&Item) -> Result<Vec<u8>, &'static str>,
    ) -> Result<Self, &'static str> {
        let mut degraded = false;
        let restored = match layers::read(head) {
            Ok(Some(mut saved)) => {
                let image = if let Some(base) = saved.embedded {
                    saved.anchor.width = base.width;
                    saved.anchor.height = base.height;
                    Some(base.pixels)
                } else {
                    decode(&saved.anchor).ok()
                }
                .filter(|data| layers::digest(data) == Some(saved.pixels));
                degraded = image.is_none();
                image.map(|data| (saved.anchor, data, saved.pixels, saved.layers))
            }
            Ok(None) => None,
            Err(_) => {
                degraded = true;
                None
            }
        };
        let (anchor, pixels, digest, layers) = if let Some(result) = restored {
            result
        } else {
            let pixels = decode(head)?;
            let digest = layers::digest(&pixels).ok_or(CHANGED)?;
            (head.clone(), pixels, digest, Vec::new())
        };
        let mut identity = [0; IDENTITY];
        identity[..ITEM_ID].copy_from_slice(&head.identity().ok_or(CHANGED)?);
        identity[ITEM_ID..2 * ITEM_ID].copy_from_slice(&anchor.identity().ok_or(CHANGED)?);
        identity[2 * ITEM_ID..IDENTITY - 4].copy_from_slice(&digest);
        identity[IDENTITY - 4..].copy_from_slice(&(layers.len() as u32).to_le_bytes());
        Ok(Self {
            identity,
            width: anchor.width,
            height: anchor.height,
            pixels,
            layers,
            degraded,
        })
    }
}

fn mark(file: &fs::File, delete: bool) -> bool {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: delete };
    unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        ) != 0
    }
}

// Revision trimming and import rollback have a path, not an Item. Pin that
// exact file before waiting for a writer, just like a confirmed UI deletion.
pub(crate) fn remove_png_and_preview(path: &Path, prefix: &str) -> io::Result<()> {
    let root = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let id = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".png"))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let file = fs::File::options()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    Identity::read(&file, false)?;
    let _guard = cache::purge(root, prefix, [id])?;
    if !mark(&file, true) {
        return Err(io::Error::last_os_error());
    }
    drop(file);
    Ok(())
}

fn remove_file(path: &Path, prefix: &str) -> bool {
    if remove_png_and_preview(path, prefix).is_err() {
        return false;
    }
    remove_sides(path);
    true
}
fn remove_sides(path: &Path) {
    for ext in ["thumb", "tags", "ocr"] {
        let side = path.with_extension(ext);
        if regular(&side).is_ok() {
            let _ = fs::remove_file(side);
        }
    }
}

// A session survives repeated Ctrl+S. Only its own successful writes may
// advance the expected head. No UI or editor pointers cross threads.
#[derive(Clone)]
pub(crate) struct Edit {
    current: Arc<Mutex<Head>>,
    anchor: Arc<Item>,
    // Hold the immutable base without FILE_SHARE_DELETE. A bulk cleanup
    // in the home process must claim the whole document or skip it.
    _base_lock: Arc<fs::File>,
    pixels: [u8; 32],
    pub(crate) output: (u32, u32),
    // A flattened copy's canvas still has the original layers until closed.
    // Never replay those commands over the new, already composited V1.
    pub(crate) flat_only: bool,
    panel: usize,
    pid: u32,
}

struct Head {
    item: Item,
    committed: u64,
    layers: Option<[u8; 32]>,
}

#[derive(Clone)]
pub(crate) struct Revision {
    edit: Edit,
    order: u64,
    layers: Option<Arc<Vec<u8>>>,
}

pub(crate) enum Saved {
    Updated,
    Copy(Edit),
    Conflict,
}

impl Edit {
    pub(crate) fn open(
        identity: &[u8],
        layers: &[u8],
        width: u32,
        height: u32,
        panel: HWND,
        pid: u32,
    ) -> Option<Self> {
        if identity.len() != IDENTITY {
            return None;
        }
        let folder = Arc::new(directory(false).ok()?);
        let item = Item::from_identity(&identity[..ITEM_ID], &folder)?;
        let anchor = Item::from_identity(&identity[ITEM_ID..2 * ITEM_ID], &folder)?;
        let embedded = !layers.is_empty()
            && anchor.version == 1
            && anchor.source == Source::History
            && layers::dependency(&anchor.original()?).ok() == Some(Some(1));
        if item.document_id() != anchor.document_id()
            || (!embedded && (anchor.width, anchor.height) != (width, height))
            || if layers.is_empty() {
                anchor.id != item.id
            } else {
                anchor.version >= item.version && !embedded
            }
        {
            return None;
        }
        let digest = if layers.is_empty() {
            None
        } else {
            Some(layers::digest(layers)?)
        };
        Some(Self {
            output: (item.width, item.height),
            flat_only: false,
            current: Arc::new(Mutex::new(Head {
                item,
                committed: 0,
                layers: digest,
            })),
            _base_lock: Arc::new(anchor.lock_png(false)?),
            anchor: Arc::new(anchor),
            pixels: identity[2 * ITEM_ID..IDENTITY - 4].try_into().ok()?,
            panel: panel as usize,
            pid,
        })
    }

    fn notify(&self) {
        notify(self.panel, self.pid);
    }

    pub(crate) fn request(&self, layers: Option<Vec<u8>>) -> Revision {
        use std::sync::atomic::{AtomicU64, Ordering};
        static REQUESTS: AtomicU64 = AtomicU64::new(0);
        Revision {
            edit: self.clone(),
            layers: layers.filter(|_| !self.flat_only).map(Arc::new),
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
    pub(super) fn layer_bytes(&self) -> usize {
        self.layers.as_ref().map_or(0, |v| v.len())
    }

    pub(in crate::surface) fn save_copy(
        &self,
        frame: (u32, u32, &[u8]),
        alpha: bool,
        source: Option<Base>,
        marked: bool,
    ) -> Result<Saved, &'static str> {
        let (w, h, pixels) = frame;
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 33_554_432
            || pixels.len() != w as usize * h as usize * 4
        {
            return Err("截图超过历史上限");
        }
        if !enabled() {
            return Err("截图历史已关闭，未保存");
        }
        // Preserve the 140 MiB reader budget including the private chunk,
        // PNG row filters and incompressible images. Redactions have no base.
        let packed = match source {
            Some(source) if self.layers.is_some() && pixels.len() <= 120 * 1024 * 1024 => {
                source.pack(self.edit.pixels).map_err(|_| CHANGED)?
            }
            _ => None,
        };
        let editable = self.layers.as_deref().zip(packed.as_deref());
        let digest = match editable {
            Some((layers, _)) => Some(layers::digest(layers).ok_or(CHANGED)?),
            None => None,
        };
        let _writer = WRITER.lock().map_err(|_| CHANGED)?;
        let state = self.edit.current.lock().map_err(|_| CHANGED)?;
        let base = &state.item;
        let (_claim, versions) = base.claim(false).ok_or(CHANGED)?;
        let _head = base.newer(&versions)?;
        let _anchor = if editable.is_some() && self.edit.anchor.version != base.version {
            Some(self.edit.anchor.lock_png(false).ok_or(CHANGED)?)
        } else {
            None
        };
        if !enabled() {
            return Err("截图历史已关闭，未保存");
        }
        let path = new_path(&base.folder, Source::History, w as usize, h as usize)?;
        let name = path.file_name().and_then(|v| v.to_str()).ok_or(CHANGED)?;
        let mut item = Item::parse(&base.folder, name, (0, Identity::default())).ok_or(CHANGED)?;
        if !item.revisions().is_some_and(|v| v.is_empty()) {
            return Err("历史名称冲突");
        }
        write_new(&path, |out| {
            if let Some((layers, embedded)) = editable {
                layers::Record {
                    anchor: &item,
                    pixels: self.edit.pixels,
                    version: 1,
                    layers,
                    embedded: Some(embedded),
                }
                .encode(frame, alpha, false, out)?;
            } else {
                save::encode_frame(frame, alpha, false, out)?;
            }
            if !enabled() || base.original().is_none() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        })?;
        (item.bytes, item.file) = stamp(&path).map_err(|_| CHANGED)?;
        let _copy = item.lock_png(false).ok_or(CHANGED)?;
        let small = thumbnail(w as usize, h as usize, pixels, alpha, false);
        let _ = write_new(&path.with_extension("thumb"), |mut out| {
            out.write_all(&small)?;
            out.flush()
        });

        // Retention cannot remove either side of this explicit fork.
        published((*item.folder).clone(), &path, Some(base.document_id()));
        let copy = Edit {
            current: Arc::new(Mutex::new(Head {
                item: item.clone(),
                committed: self.order,
                layers: digest,
            })),
            _base_lock: Arc::new(_copy),
            anchor: Arc::new(item),
            output: (w, h),
            flat_only: self.edit.flat_only
                || (editable.is_none() && (marked || self.layers.is_some())),
            ..self.edit.clone()
        };
        copy.notify();
        Ok(Saved::Copy(copy))
    }

    pub(crate) fn save(
        &self,
        frame: (u32, u32, &[u8]),
        alpha: bool,
        top: bool,
    ) -> Result<Saved, &'static str> {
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
        let Head {
            item: base,
            committed,
            layers: previous,
        } = &mut *state;
        // A later Copy or Pin job can finish before a queued Ctrl+S.
        if *committed >= self.order {
            return Ok(Saved::Updated);
        }
        if !enabled() {
            return Err("截图历史已关闭，未保存");
        }
        let (_claim, versions) = base.claim(false).ok_or(CHANGED)?;
        if base.newer(&versions)?.is_some() || base.version >= MAX_VERSION {
            return Ok(Saved::Conflict);
        }
        let anchor = &self.edit.anchor;
        let _anchor = if self.layers.is_some() && anchor.version != base.version {
            Some(anchor.lock_png(false).ok_or(CHANGED)?)
        } else {
            None
        };
        let digest = if let Some(layers) = &self.layers {
            Some(layers::digest(layers).ok_or(CHANGED)?)
        } else {
            None
        };
        // DPAPI seals identical inputs differently. Compare the committed
        // commands before encoding instead of rotating an unchanged version.
        if digest.is_some() && digest == *previous {
            *committed = self.order;
            return Ok(Saved::Updated);
        }
        let old = base.original().ok_or(CHANGED)?;
        let next = base.version + 1;
        let path = base.path_for(next);
        let thumb = path.with_extension("thumb");
        if ["thumb", "ocr", "tags"].into_iter().any(|ext| {
            !matches!(fs::symlink_metadata(path.with_extension(ext)), Err(e) if e.kind() == io::ErrorKind::NotFound)
        }) {
            if base.newer(&base.revisions().ok_or(CHANGED)?)?.is_some() {
                return Ok(Saved::Conflict);
            }
            return Err("新版本文件已存在，请刷新截图历史");
        }
        let result = write_changed(&path, Some(&old), |out| {
            if let Some(layers) = &self.layers {
                layers::Record {
                    anchor,
                    pixels: self.edit.pixels,
                    version: next,
                    layers,
                    embedded: None,
                }
                .encode(frame, alpha, top, out)?;
            } else {
                save::encode_frame(frame, alpha, top, out)?;
            }
            if !enabled() || base.original().as_ref() != Some(&old) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        if result.is_err() && base.newer(&base.revisions().ok_or(CHANGED)?)?.is_some() {
            return Ok(Saved::Conflict);
        }
        if result? {
            (base.bytes, base.file) = stamp(&path).map_err(|_| CHANGED)?;
            base.id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or(CHANGED)?
                .to_owned();
            base.version = next;
            base.width = w;
            base.height = h;
            *previous = digest;
            // An interrupted thumbnail write must not block the next save.
            // The grid can open the finished PNG even without this cache.
            let small = thumbnail(w as usize, h as usize, pixels, alpha, top);
            let _ = write_new(&thumb, |mut out| {
                out.write_all(&small)?;
                out.flush()
            });
            base.trim(&versions, anchor.version);
            self.edit.notify();
        }
        *committed = self.order;
        Ok(Saved::Updated)
    }
}
