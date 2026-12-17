//! A backup contains only committed originals and their owned sidecars.
//! No recursion. The manifest never supplies a relative or absolute path.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    time::SystemTime,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
};

pub(super) const MAX_FILES: usize = 24_000;
const CHANGED: &str = "历史记录在备份时发生变化，请稍后重试。";
const COPY: &str = "未能完整复制文件，请检查磁盘空间、文件占用和目录权限。";
const HASH: &str = "无法计算 SHA-256 校验值。";

pub(super) struct Sha256(BCRYPT_HASH_HANDLE);
impl Sha256 {
    pub fn new() -> Result<Self, &'static str> {
        let mut hash = null_mut();
        if unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut hash,
                null_mut(),
                0,
                std::ptr::null(),
                0,
                0,
            )
        } < 0
        {
            return Err(HASH);
        }
        Ok(Self(hash))
    }
    pub fn update(&mut self, data: &[u8]) -> Result<(), &'static str> {
        let len = u32::try_from(data.len()).map_err(|_| HASH)?;
        (unsafe { BCryptHashData(self.0, data.as_ptr(), len, 0) } >= 0)
            .then_some(())
            .ok_or(HASH)
    }
    pub fn finish(self) -> Result<[u8; 32], &'static str> {
        let mut digest = [0u8; 32];
        (unsafe { BCryptFinishHash(self.0, digest.as_mut_ptr(), 32, 0) } >= 0)
            .then_some(digest)
            .ok_or(HASH)
    }
}
impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyHash(self.0);
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub bytes: u64,
    pub modified: SystemTime,
}
fn stamp(meta: fs::Metadata) -> io::Result<Stamp> {
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Stamp {
        bytes: meta.len(),
        modified: meta.modified()?,
    })
}

pub(super) fn open(path: &Path) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    stamp(f.metadata()?)?;
    Ok(f)
}
pub(super) fn lock(path: &Path) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(f)
}

pub(super) fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let input = open(path)?;
    let len = input.metadata()?.len();
    if len > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::new();
    input.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(data)
}

// Clipboard originals can outlive their index entry after an interrupted
// cleanup. Only include ids referenced by the current HLNCLP01 generation.
fn clipboard(dir: &Path, cancel: &AtomicBool) -> io::Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let path = dir.join("records.bin");
    if !path.try_exists()? {
        return Ok(names);
    }
    let data = read(&path, 16 + 65_535 * 17 + 8192)?;
    let blob = preferences::Blob::transform(&data, false)?;
    let bytes = blob.data();
    if bytes.len() < 16 || &bytes[..8] != b"HLNCLP01" || (bytes.len() - 16) % 17 != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let last = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    for row in bytes[16..].chunks_exact(17) {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let id = u64::from_le_bytes(row[..8].try_into().unwrap());
        if id == 0 || id > last || row[16] > 1 || !names.insert(format!("{id:016x}.dat")) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let thumb = format!("{id:016x}.thumb");
        if dir.join(&thumb).try_exists()? {
            names.insert(thumb);
        }
    }
    if names.is_empty() {
        return Ok(names);
    }
    names.insert("records.bin".to_owned());
    for name in ["pictures.bin", "sources.bin", "summaries.bin"] {
        if dir.join(name).try_exists()? {
            names.insert(name.into());
        }
    }
    Ok(names)
}

type List = BTreeMap<String, (PathBuf, Stamp)>;
fn list(module: Module, dir: &Path, prefix: &str, cancel: &AtomicBool) -> io::Result<List> {
    let mut result = List::new();
    let mut record = |name: String, path: PathBuf| -> io::Result<()> {
        let meta = stamp(fs::symlink_metadata(&path)?)?;
        if result.len() >= MAX_FILES || result.insert(name, (path, meta)).is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    };
    if module == Module::Clipboard {
        for name in clipboard(dir, cancel)? {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            record(name.clone(), dir.join(name))?;
        }
    } else {
        for entry in fs::read_dir(dir)? {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let entry = entry?;
            let file = entry.file_name();
            let Some(raw) = file.to_str() else { continue };
            let name = if module == Module::Captures {
                let Some(suffix) = raw.strip_prefix(prefix) else {
                    continue;
                };
                format!("HN1-{suffix}")
            } else {
                raw.to_owned()
            };
            if keep(module.folder(), &name) {
                record(name, entry.path())?;
            }
        }
        if module == Module::Captures {
            let originals: BTreeSet<_> = result
                .keys()
                .filter_map(|s| s.strip_suffix(".png").map(str::to_owned))
                .collect();
            result.retain(|name, _| {
                name.rsplit_once('.')
                    .is_some_and(|(id, _)| originals.contains(id))
            });
        }
    }
    Ok(result)
}

pub(super) struct Library {
    pub module: Module,
    dir: PathBuf,
    prefix: String,
    files: List,
    _hold: File,
}
impl Library {
    pub fn collect(
        module: Module,
        dir: PathBuf,
        prefix: String,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>, &'static str> {
        const SOURCE: &str = "无法读取完整历史，请检查原件、索引和目录权限。";
        if !dir.try_exists().map_err(|_| SOURCE)? {
            if prefix.starts_with("HN2-") {
                return Err(SOURCE);
            }
            return Ok(None);
        }
        crate::gallery::checked_local(&dir).map_err(|_| SOURCE)?;
        let hold = lock(&dir).map_err(|_| SOURCE)?;
        let files = list(module, &dir, &prefix, cancel);
        checkpoint(cancel)?;
        let files = files.map_err(|_| SOURCE)?;
        Ok(Some(Self {
            module,
            dir,
            prefix,
            files,
            _hold: hold,
        }))
    }

    pub fn sizes(&self) -> impl ExactSizeIterator<Item = u64> + '_ {
        self.files.values().map(|(_, m)| m.bytes)
    }

    pub fn copy(
        &self,
        mut copy_file: impl FnMut(Module, &str, &Path, &Stamp) -> Result<[u8; 32], &'static str>,
        entries: &mut Vec<Entry>,
        cancel: &AtomicBool,
    ) -> Result<(), &'static str> {
        for (name, (path, meta)) in &self.files {
            let hash = copy_file(self.module, name, path, meta)?;
            entries.push(Entry {
                module: self.module,
                name: name.clone(),
                meta: meta.clone(),
                hash,
            });
        }
        let after = list(self.module, &self.dir, &self.prefix, cancel);
        checkpoint(cancel)?;
        if after.is_ok_and(|after| after == self.files) {
            Ok(())
        } else {
            Err(CHANGED)
        }
    }
}

pub(super) fn space(root: &Path, sizes: impl Iterator<Item = u64>) -> Result<(), &'static str> {
    let mut free = 0;
    let path: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let required = sizes.fold(0u64, u64::saturating_add);
    if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) } != 0
        && free < required
    {
        return Err("目标目录的可用空间不足。");
    }
    Ok(())
}

// One buffer independent of library size. During restore the confirmed
// digest is checked against the very bytes written into the new root.
pub(super) fn stream(
    path: &Path,
    meta: &Stamp,
    mut output: Option<&mut File>,
    expected: Option<[u8; 32]>,
    cancel: &AtomicBool,
) -> Result<[u8; 32], &'static str> {
    let hash = stream_into(path, meta, expected, cancel, |block| {
        if let Some(out) = output.as_deref_mut() {
            out.write_all(block).map_err(|_| COPY)?;
        }
        Ok(())
    })?;
    if let Some(out) = output {
        out.set_modified(meta.modified)
            .and_then(|_| out.sync_all())
            .map_err(|_| COPY)?;
    }
    Ok(hash)
}

pub(super) fn stream_into(
    path: &Path,
    meta: &Stamp,
    expected: Option<[u8; 32]>,
    cancel: &AtomicBool,
    mut consume: impl FnMut(&[u8]) -> Result<(), &'static str>,
) -> Result<[u8; 32], &'static str> {
    checkpoint(cancel)?;
    let reason = if expected.is_some() { DAMAGED } else { CHANGED };
    let mut input = open(path).map_err(|_| reason)?;
    let actual = stamp(input.metadata().map_err(|_| reason)?).map_err(|_| reason)?;
    if actual.bytes != meta.bytes || (expected.is_none() && actual != *meta) {
        return Err(reason);
    }
    let mut hasher = Sha256::new()?;
    let mut block = Zeroizing::new([0u8; 64 * 1024]);
    let mut left = meta.bytes;
    while left > 0 {
        checkpoint(cancel)?;
        let n = left.min(block.len() as u64) as usize;
        input.read_exact(&mut block[..n]).map_err(|_| reason)?;
        hasher.update(&block[..n])?;
        consume(&block[..n])?;
        left -= n as u64;
    }
    let hash = hasher.finish()?;
    if expected.is_some_and(|digest| hash != digest) {
        return Err(DAMAGED);
    }
    Ok(hash)
}

// Only remove files successfully created by this operation. Never recurse
// into a chosen directory, even if another writer has added something to it.
pub(super) struct Stage {
    pub root: PathBuf,
    created: Vec<(PathBuf, pending::Identity)>,
    dirs: Vec<(PathBuf, File)>,
    own_root: bool,
    committed: bool,
}
impl Stage {
    pub fn new(root: PathBuf, own_root: bool) -> Result<Self, &'static str> {
        if own_root {
            fs::create_dir(&root).map_err(|_| COPY)?;
        }
        let guard = lock(&root).map_err(|_| COPY)?;
        if fs::read_dir(&root).map_err(|_| COPY)?.next().is_some() {
            return Err(ACCESS);
        }
        Ok(Self {
            dirs: vec![(root.clone(), guard)],
            root,
            own_root,
            created: Vec::new(),
            committed: false,
        })
    }
    pub fn folder(&mut self, module: Module) -> Result<(), &'static str> {
        let path = self.root.join(module.folder());
        fs::create_dir(&path).map_err(|_| COPY)?;
        let guard = lock(&path).map_err(|_| COPY)?;
        self.dirs.push((path, guard));
        Ok(())
    }
    pub fn file(&mut self, folder: &str, name: &str) -> Result<File, &'static str> {
        let path = self.root.join(folder).join(name);
        let (file, identity) = pending::temporary(&path)?;
        self.created.push((path, identity));
        Ok(file)
    }
    pub fn commit(mut self) {
        self.committed = true;
    }
    pub fn preserve(&mut self, src: &Path, folder: &str, name: &str) -> Result<(), &'static str> {
        let mut input = open(src).map_err(|_| BROKEN)?;
        let meta = input.metadata().map_err(|_| BROKEN)?;
        let mut output = self.file(folder, name)?;
        if io::copy(&mut input, &mut output).map_err(|_| COPY)? != meta.len() {
            return Err(COPY);
        }
        // OCR indexes validate original mtimes. Conversations sort by mtime.
        meta.modified()
            .and_then(|m| output.set_modified(m))
            .and_then(|_| output.sync_all())
            .map_err(|_| COPY)?;
        pending::keep_file(output)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for (path, identity) in self.created.iter().rev() {
            pending::discard(path, *identity);
        }
        while let Some((path, hold)) = self.dirs.pop() {
            drop(hold);
            if self.own_root || path != self.root {
                let _ = fs::remove_dir(path);
            }
        }
    }
}
