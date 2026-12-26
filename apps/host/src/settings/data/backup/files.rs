//! A backup contains only committed originals and their owned sidecars.
//! No recursion. The manifest never supplies a relative or absolute path.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    time::SystemTime,
};
pub(super) use crate::sha256::Sha256;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
};

pub(super) const MAX_FILES: usize = 24_000;
const CHANGED: &str = "历史记录在备份时发生变化，请稍后重试。";
const COPY: &str = "未能完整复制文件，请检查磁盘空间、文件占用和目录权限。";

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
// cleanup. Include both available and isolated IDs from the committed index.
fn clipboard(dir: &Path, cancel: &AtomicBool) -> io::Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let path = dir.join("records.bin");
    if !path.try_exists()? {
        clipboard_index::ensure_empty(dir)?;
        return Ok(names);
    }
    let data = read(&path, clipboard_index::MAX_BYTES as u64 + 8192)?;
    let blob = preferences::Blob::transform(&data, false)?;
    let (_, rows) = clipboard_index::decode(blob.data())?;
    for row in rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let id = row.id;
        names.insert(format!("{id:016x}.dat"));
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

// The named operation gate excludes ordinary writes across the UI and host.
// Also guard the actual files against concurrent replacement by a different
// session. A freshly restored directory need not have a writer lock yet.
pub(super) fn hold_todo(
    module: Module,
    dir: &Path,
) -> Result<[Option<File>; 2], &'static str> {
    let mut holds = [None, None];
    if module == Module::Todo {
        for (slot, name) in holds.iter_mut().zip([crate::todo::WRITER, crate::todo::FILE]) {
            match open(&dir.join(name)) {
                Ok(file) => *slot = Some(file),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err("待办文件正在使用或无法读取，请稍后重试。"),
            }
        }
    }
    Ok(holds)
}

pub(super) struct Library {
    pub module: Module,
    pub todo: Option<BackupScope>,
    dir: PathBuf,
    prefix: String,
    files: List,
    _hold: File,
    _todo: [Option<File>; 2],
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
        let guards = hold_todo(module, &dir)?;
        let todo = if module == Module::Todo {
            if guards[1].is_none() {
                return Ok(None);
            }
            let Some(scope) = crate::todo::backup_scope(&dir.join(crate::todo::FILE))? else {
                return Ok(None);
            };
            Some(scope)
        } else {
            None
        };
        let files = list(module, &dir, &prefix, cancel);
        checkpoint(cancel)?;
        let files = files.map_err(|_| {
            if module == Module::Clipboard {
                "剪贴板历史备份未完成。请检查索引、隔离原件和目录权限后重试。"
            } else {
                SOURCE
            }
        })?;
        Ok(Some(Self {
            module,
            todo,
            dir,
            prefix,
            files,
            _hold: hold,
            _todo: guards,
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
pub(crate) struct Stage {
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
        self.managed_folder(module.folder())
    }
    pub(crate) fn managed_folder(&mut self, folder: &str) -> Result<(), &'static str> {
        if Path::new(folder).components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
            return Err(COPY);
        }
        let path = self.root.join(folder);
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
    pub(crate) fn preserve_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<(), &'static str> {
        let mut file = self.file("", name)?;
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| COPY)?;
        pending::keep_file(file)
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

#[test]
fn clipboard_backup_restores_isolated_originals_and_refuses_missing_files() {
    struct Sample(PathBuf);
    impl Drop for Sample {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!(".tmp-clipboard-backup-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let sample = Sample(root);
    let module = Module::Clipboard;
    let source = sample.0.join(module.folder());
    fs::create_dir(&source).unwrap();
    let mut index = clipboard_index::V2.to_vec();
    index.extend_from_slice(&3u64.to_le_bytes());
    for (id, flags) in [(1u64, 0), (2, 3)] {
        index.extend_from_slice(&id.to_le_bytes());
        index.extend_from_slice(&1u64.to_le_bytes());
        index.push(flags);
    }
    let sealed = preferences::Blob::transform(&index, true).unwrap();
    fs::write(source.join("records.bin"), sealed.data()).unwrap();
    for id in 1..=3 {
        fs::write(source.join(format!("{id:016x}.dat")), [id as u8]).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let collect = || Library::collect(module, source.clone(), String::new(), &cancel);
    let library = collect().unwrap().unwrap();
    let mut info = Manifest {
        format: FORMAT,
        version: "test".to_owned(),
        modules: vec![module],
        external: false,
        files: Vec::new(),
        settings: None,
    };
    library
        .copy(
            |_, _, path, stamp| stream(path, stamp, None, None, &cancel),
            &mut info.files,
            &cancel,
        )
        .unwrap();
    info.validate().unwrap();
    let mut dest = Stage::new(sample.0.join("restored"), true).unwrap();
    info.transfer(&sample.0, Some(&mut dest), &cancel).unwrap();
    let restored = dest.root.join(module.folder());
    assert_eq!(
        fs::read(restored.join("records.bin")).unwrap(),
        sealed.data()
    );
    assert_eq!(
        fs::read(restored.join("0000000000000002.dat")).unwrap(),
        [2]
    );
    assert!(!restored.join("0000000000000003.dat").exists());
    fs::remove_file(source.join("0000000000000002.dat")).unwrap();
    assert!(matches!(collect(), Err(reason) if reason.contains("剪贴板历史备份未完成")));
    fs::remove_file(source.join("records.bin")).unwrap();
    assert!(collect().is_err());
}
