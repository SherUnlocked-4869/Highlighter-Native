//! Account-sealed receipts for interrupted directory backups. No scanning
//! outside the chosen folder, no recursive deletion and no deletion by name.
use super::*;
use std::{fs::File, os::windows::io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_SHARE_READ, FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
};

const PENDING: &str = "Highlighter-Native.pending";
const BATCH: usize = 64;
const UNSAFE: &str = "未完成备份包含无法确认归属的项目，或目录、文件已变化。已停止处理。";
const BUSY: &str = "备份仍在写入或文件被占用，请稍后重新预览。";
const PARTIAL: &str = "清理未完成，可能已移除部分备份文件。请重新预览后再操作。";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Identity {
    volume: u32,
    index: u64,
    created: u64,
}

fn identity(file: &File, dir: bool) -> Result<Identity, &'static str> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (!dir && info.nNumberOfLinks != 1)
        || file.metadata().map_err(|_| UNSAFE)?.is_dir() != dir
    {
        return Err(UNSAFE);
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if index == 0 {
        return Err(UNSAFE);
    }
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index,
        created: (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
            | u64::from(info.ftCreationTime.dwLowDateTime),
    })
}

fn disposition(file: &File, delete: bool) -> io::Result<()> {
    let flags = FILE_DISPOSITION_INFO { DeleteFile: delete };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const flags).cast(),
            size_of_val(&flags) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// Keep the delete disposition until the receipt is durable. If the process
// exits unexpectedly, Windows closes these handles and discards the batch.
pub(super) fn temporary(path: &Path) -> Result<(File, Identity), &'static str> {
    let file = File::options()
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(0)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| OUTPUT)?;
    let id = identity(&file, false);
    disposition(&file, true).map_err(|_| OUTPUT)?;
    Ok((file, id?))
}

pub(super) fn keep_file(file: File) -> Result<(), &'static str> {
    disposition(&file, false).map_err(|_| OUTPUT)
}

// A sync provider or another process may have replaced an earlier file by
// the time a later one fails. Only roll back the original file by handle.
pub(super) fn discard(path: &Path, expected: Identity) {
    if let Ok(file) = open_locked(path, false, true)
        && identity(&file, false) == Ok(expected)
    {
        let _ = disposition(&file, true);
    }
}

// A single-file export needs no journal. Its handle stays exclusive and
// delete-pending until the authenticated footer has reached disk.
pub(super) fn single_file(
    path: &Path,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut File) -> Result<Preview, &'static str>,
) -> Result<Preview, &'static str> {
    let (mut file, _) = temporary(path)?;
    let preview = write(&mut file)?;
    file.sync_all().map_err(|_| OUTPUT)?;
    checkpoint(cancel)?;
    disposition(&file, false).map_err(|_| OUTPUT)?;
    Ok(preview)
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: u32,
    path: PathBuf,
    root: Identity,
    marker: Identity,
    folders: Vec<(Module, Identity)>,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    module: Module,
    name: String,
    id: Identity,
    bytes: u64,
    digest: [u8; 32],
}

fn append(file: &mut File, value: &impl Serialize) -> Result<(), &'static str> {
    let data = serde_json::to_vec(value).map_err(|_| OUTPUT)?;
    let sealed = preferences::Blob::transform(&data, true).map_err(|_| OUTPUT)?;
    let n = sealed.data().len() as u32;
    file.write_all(&n.to_le_bytes())
        .and_then(|_| file.write_all(sealed.data()))
        .and_then(|_| file.sync_all())
        .map_err(|_| OUTPUT)
}

pub(super) struct Writer {
    root: PathBuf,
    marker: File,
    id: Identity,
    records: Vec<Receipt>,
    active: Vec<File>,
    published: bool,
}

impl Writer {
    pub(super) fn start(stage: &mut Stage, sources: &[Library]) -> Result<Self, &'static str> {
        let mut folders = Vec::new();
        for lib in sources.iter().filter(|lib| lib.sizes().len() != 0) {
            stage.folder(lib.module)?;
            let hold = files::lock(&stage.root.join(lib.module.folder())).map_err(|_| OUTPUT)?;
            folders.push((lib.module, identity(&hold, true)?));
        }
        let (mut marker, id) = temporary(&stage.root.join(PENDING))?;
        let root = files::lock(&stage.root).map_err(|_| OUTPUT)?;
        append(
            &mut marker,
            &Header {
                format: FORMAT,
                path: key(&stage.root)?,
                root: identity(&root, true)?,
                marker: id,
                folders,
            },
        )?;
        disposition(&marker, false).map_err(|_| OUTPUT)?;
        Ok(Self {
            root: stage.root.clone(),
            marker,
            id,
            records: vec![],
            active: vec![],
            published: false,
        })
    }

    pub(super) fn copy(
        &mut self,
        module: Module,
        name: &str,
        source: &Path,
        meta: &Stamp,
        cancel: &AtomicBool,
    ) -> Result<[u8; 32], &'static str> {
        let (mut out, id) = temporary(&self.root.join(module.folder()).join(name))?;
        let digest = files::stream(source, meta, Some(&mut out), None, cancel)?;
        self.records.push(Receipt {
            module,
            name: name.to_owned(),
            id,
            bytes: meta.bytes,
            digest,
        });
        self.active.push(out);
        if self.active.len() == BATCH {
            self.flush()?;
        }
        Ok(digest)
    }

    fn flush(&mut self) -> Result<(), &'static str> {
        if self.active.is_empty() {
            return Ok(());
        }
        let first = self.records.len() - self.active.len();
        append(&mut self.marker, &(self.id, first, &self.records[first..]))?;
        for file in &self.active {
            disposition(file, false).map_err(|_| OUTPUT)?;
        }
        self.active.clear();
        Ok(())
    }

    pub(super) fn finish(
        mut self,
        manifest: &[u8],
        cancel: &AtomicBool,
    ) -> Result<(), &'static str> {
        self.flush()?;
        let (mut file, _) = temporary(&self.root.join(MANIFEST))?;
        file.write_all(manifest)
            .and_then(|_| file.sync_all())
            .map_err(|_| OUTPUT)?;
        checkpoint(cancel)?;
        disposition(&file, false).map_err(|_| OUTPUT)?;
        self.published = true;
        // A completed manifest always wins, even if power is lost here.
        let _ = disposition(&self.marker, true);
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        self.active.clear();
        let mut clean = true;
        for record in &self.records {
            let path = self.root.join(record.module.folder()).join(&record.name);
            if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                continue;
            }
            if verify(&path, record, true, &AtomicBool::new(false)).is_err() {
                clean = false;
            }
        }
        if clean {
            let _ = disposition(&self.marker, true);
        }
    }
}

fn open_locked(path: &Path, dir: bool, remove: bool) -> Result<File, &'static str> {
    File::options()
        .read(true)
        .access_mode(GENERIC_READ | if remove { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT | if dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 },
        )
        .open(path)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                INVALID
            } else {
                BUSY
            }
        })
}

fn verify(
    path: &Path,
    record: &Receipt,
    remove: bool,
    cancel: &AtomicBool,
) -> Result<(), &'static str> {
    let mut file = open_locked(path, false, remove)?;
    if identity(&file, false)? != record.id
        || file.metadata().map_err(|_| UNSAFE)?.len() != record.bytes
    {
        return Err(UNSAFE);
    }
    let mut buf = [0u8; 64 * 1024];
    let mut hash = files::Sha256::new()?;
    let mut left = record.bytes;
    while left != 0 {
        checkpoint(cancel)?;
        let amount = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..amount]).map_err(|_| UNSAFE)?;
        hash.update(&buf[..amount])?;
        left -= amount as u64;
    }
    if hash.finish()? != record.digest {
        return Err(UNSAFE);
    }
    if remove {
        checkpoint(cancel)?;
        disposition(&file, true).map_err(|_| PARTIAL)?;
    }
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &mut &[u8]) -> Result<T, &'static str> {
    let (size, data) = bytes.split_at_checked(4).ok_or(UNSAFE)?;
    let n = u32::from_le_bytes(size.try_into().unwrap()) as usize;
    let (blob, rest) = data.split_at_checked(n).ok_or(UNSAFE)?;
    let data = preferences::Blob::transform(blob, false).map_err(|_| ACCOUNT)?;
    *bytes = rest;
    serde_json::from_slice(data.data()).map_err(|_| UNSAFE)
}

#[derive(PartialEq, Eq)]
pub struct Interrupted {
    pub path: PathBuf,
    pub count: usize,
    pub bytes: u64,
    digest: [u8; 32],
    present: Vec<(usize, u64)>,
    folders: Vec<Module>,
}

impl Interrupted {
    // Always start over after the modal confirmation. The UI retains only
    // the exact approved inventory and marker digest, never a delete handle.
    pub fn remove(self, cancel: &AtomicBool) -> Result<(), &'static str> {
        visit(&self.path, Some(&self), cancel).map(|_| ())
    }
}

pub(super) fn preview(path: &Path, cancel: &AtomicBool) -> Result<Interrupted, &'static str> {
    visit(path, None, cancel)
}

fn visit(
    path: &Path,
    approved: Option<&Interrupted>,
    cancel: &AtomicBool,
) -> Result<Interrupted, &'static str> {
    let path = gallery::checked_local(path).map_err(|_| LOCAL)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("highlighter-native-backup-"))
        .ok_or(INVALID)?;
    if name.len() != 19
        || !name.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 15) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return Err(INVALID);
    }
    checkpoint(cancel)?;
    let remove = approved.is_some();
    let ancestors: Vec<_> = path
        .ancestors()
        .skip(1)
        .filter(|p| p.parent().is_some())
        .collect();
    if ancestors.len() > 128 {
        return Err(UNSAFE);
    }
    let _parents = ancestors
        .into_iter()
        .rev()
        .map(files::lock)
        .collect::<io::Result<Vec<_>>>()
        .map_err(|_| LOCAL)?;
    let root = open_locked(&path, true, remove)?;
    let root_id = identity(&root, true)?;
    let mut marker = open_locked(&path.join(PENDING), false, remove)?;
    let id = identity(&marker, false)?;
    let mut bytes = Vec::new();
    (&mut marker)
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNSAFE)?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err(UNSAFE);
    }
    let mut digest = files::Sha256::new()?;
    digest.update(&bytes)?;
    let mut data = bytes.as_slice();
    let header: Header = decode(&mut data)?;
    if header.format != FORMAT
        || header.marker != id
        || header.root != root_id
        || header.path != key(&path)?
        || header.folders.len() >= Module::ALL.len()
    {
        return Err(UNSAFE);
    }
    let mut folders = std::collections::HashMap::new();
    for (module, id) in header.folders {
        if module == Module::Settings || folders.insert(module, id).is_some() {
            return Err(UNSAFE);
        }
    }
    let mut records = Vec::new();
    let mut names = std::collections::HashMap::new();
    while !data.is_empty() {
        checkpoint(cancel)?;
        let (owner, first, batch): (Identity, usize, Vec<Receipt>) = decode(&mut data)?;
        if owner != id
            || first != records.len()
            || batch.is_empty()
            || batch.len() > BATCH
            || first + batch.len() > files::MAX_FILES
        {
            return Err(UNSAFE);
        }
        for r in batch {
            if !folders.contains_key(&r.module)
                || !keep(r.module.folder(), &r.name)
                || names
                    .insert((r.module, r.name.clone()), records.len())
                    .is_some()
            {
                return Err(UNSAFE);
            }
            records.push(r);
        }
    }
    let mut preview = Interrupted {
        path: path.clone(),
        count: 1,
        bytes: bytes.len() as u64,
        digest: digest.finish()?,
        present: vec![],
        folders: vec![],
    };
    // Check the complete allowed tree before touching any file. Missing
    // receipts' files are expected after a crash during a flush or removal.
    let mut handles = Vec::new();
    let mut seen_marker = false;
    for item in fs::read_dir(&path).map_err(|_| UNSAFE)? {
        checkpoint(cancel)?;
        let item = item.map_err(|_| UNSAFE)?;
        let name = item.file_name();
        if name == PENDING {
            seen_marker = true;
            continue;
        }
        // A manifest, including a damaged one, or any unrelated entry
        // prevents cleanup. Only known one-level module folders are opened.
        let module = Module::ALL
            .into_iter()
            .find(|m| name == m.folder())
            .ok_or(UNSAFE)?;
        let expected = folders.remove(&module).ok_or(UNSAFE)?;
        let dir = open_locked(&item.path(), true, remove)?;
        if identity(&dir, true)? != expected {
            return Err(UNSAFE);
        }
        for child in fs::read_dir(item.path()).map_err(|_| UNSAFE)? {
            checkpoint(cancel)?;
            let child = child.map_err(|_| UNSAFE)?;
            let name = child.file_name().into_string().map_err(|_| UNSAFE)?;
            let index = names.remove(&(module, name)).ok_or(UNSAFE)?;
            let record = &records[index];
            let file = open_locked(&child.path(), false, remove)?;
            let meta = file.metadata().map_err(|_| UNSAFE)?;
            if identity(&file, false)? != record.id || !meta.is_file() || meta.len() != record.bytes
            {
                return Err(UNSAFE);
            }
            preview.bytes = preview.bytes.checked_add(record.bytes).ok_or(UNSAFE)?;
            preview.count += 1;
            preview.present.push((index, meta.last_write_time()));
        }
        handles.push(dir);
        preview.folders.push(module);
    }
    preview.folders.sort_by_key(|m| *m as usize);
    preview.present.sort_unstable();
    if !seen_marker || approved.is_some_and(|a| a != &preview) {
        return Err(UNSAFE);
    }
    checkpoint(cancel)?;
    for &(index, _) in &preview.present {
        let record = &records[index];
        let file = path.join(record.module.folder()).join(&record.name);
        let result = verify(&file, record, remove, cancel);
        if remove && result.is_err() {
            return Err(PARTIAL);
        }
        result?;
    }
    if remove {
        for directory in handles {
            disposition(&directory, true).map_err(|_| PARTIAL)?;
        }
        disposition(&marker, true).map_err(|_| PARTIAL)?;
        drop(marker);
        disposition(&root, true).map_err(|_| PARTIAL)?;
    }
    Ok(preview)
}
