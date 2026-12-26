//! Native directory and single-file backups. The sealed manifest is written last.
//! The UI may export and inspect, but only the retiring host can publish.
use super::*;
use crate::{gallery, todo::BackupScope};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;
mod archive;
mod files;
pub mod legacy;
mod pending;
#[cfg(test)]
mod todo_tests;
pub(crate) use files::Stage;
use files::{Library, Stamp};
pub use pending::Interrupted;

const MANIFEST: &str = "Highlighter-Native.backup";
const FORMAT: u32 = 1;
const MAX_MANIFEST: u64 = 12 * 1024 * 1024;
const DAMAGED: &str = "备份文件缺失或校验失败，未恢复。";
const ACCOUNT: &str = "无法解密备份，请使用创建备份时的 Windows 账户。";
const INVALID: &str = "请选择完整的 Highlighter Native 备份目录。";
const LOCAL: &str = "请选择可用的本地文件夹，不能使用网络盘、链接或原版目录。";
const OUTPUT: &str = "无法保存备份，请检查磁盘空间和文件夹权限。";
const SEPARATE: &str = "备份、软件数据和恢复目录应相互独立。";

fn checkpoint(cancel: &AtomicBool) -> Result<(), &'static str> {
    if cancel.load(Ordering::Relaxed) {
        return Err("操作已取消。");
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Module {
    Captures,
    Clipboard,
    Conversations,
    Settings,
    Usage,
    Todo,
}
impl Module {
    pub const ALL: [Self; 6] = [
        Self::Captures,
        Self::Clipboard,
        Self::Conversations,
        Self::Settings,
        Self::Usage,
        Self::Todo,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Captures => "截图历史",
            Self::Clipboard => "剪贴板历史",
            Self::Conversations => "划词对话",
            Self::Settings => "设置",
            Self::Usage => "用量统计",
            Self::Todo => "待办清单",
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Self::Captures => "Captures-v1",
            Self::Clipboard => "History-v1",
            Self::Conversations => "Conversations-v1",
            Self::Settings => "",
            Self::Usage => "usage",
            Self::Todo => crate::todo::FOLDER,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    module: Module,
    name: String,
    meta: Stamp,
    hash: [u8; 32],
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    version: String,
    modules: Vec<Module>,
    external: bool,
    files: Vec<Entry>,
    settings: Option<profile::Profile>,
}

impl Manifest {
    fn contains(&self, module: Module) -> bool {
        match module {
            Module::Settings => self.settings.is_some(),
            _ => self.files.iter().any(|e| e.module == module),
        }
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self.format != FORMAT {
            return Err("不支持此备份格式，请使用对应版本的 Highlighter Native。");
        }
        let modules: HashSet<_> = self.modules.iter().copied().collect();
        if modules.is_empty()
            || modules.len() != self.modules.len()
            || self.files.len() > files::MAX_FILES
            || self.version.len() > 64
            || self.version.chars().any(char::is_control)
            || modules.contains(&Module::Settings) != self.settings.is_some()
            || self.settings.as_ref().is_some_and(|p| !profile::valid(p))
        {
            return Err(INVALID);
        }
        let mut names = HashSet::new();
        for item in &self.files {
            if item.module == Module::Settings
                || !modules.contains(&item.module)
                || !keep(item.module.folder(), &item.name)
                || (item.module == Module::Todo
                    && !(1..=crate::todo::MAX_BYTES).contains(&item.meta.bytes))
                || !names.insert((item.module, item.name.to_ascii_lowercase()))
            {
                return Err(DAMAGED);
            }
        }
        Ok(())
    }

    fn transfer(
        &self,
        source: &Path,
        mut dest: Option<&mut Stage>,
        cancel: &AtomicBool,
    ) -> Result<Option<BackupScope>, &'static str> {
        let mut scope = None;
        if let Some(stage) = dest.as_ref() {
            files::space(&stage.root, self.files.iter().map(|f| f.meta.bytes))?;
        }
        for module in &self.modules {
            if *module == Module::Settings || !self.contains(*module) {
                continue;
            }
            let dir = source.join(module.folder());
            let _guard = files::lock(&dir).map_err(|_| DAMAGED)?;
            if let Some(stage) = dest.as_mut() {
                stage.folder(*module)?;
            }
            for file in self.files.iter().filter(|f| f.module == *module) {
                let path = dir.join(&file.name);
                // Keep the verified file open through the copy. An encrypted
                // but empty or unsupported board may not replace local data.
                let _todo = if *module == Module::Todo {
                    let guard = files::open(&path).map_err(|_| DAMAGED)?;
                    scope = Some(crate::todo::backup_scope(&path)?.ok_or(DAMAGED)?);
                    Some(guard)
                } else {
                    None
                };
                let mut output = dest
                    .as_mut()
                    .map(|s| s.file(module.folder(), &file.name))
                    .transpose()?;
                files::stream(
                    &path,
                    &file.meta,
                    output.as_mut(),
                    Some(file.hash),
                    cancel,
                )?;
                if let Some(output) = output {
                    pending::keep_file(output)?;
                }
            }
        }
        Ok(scope)
    }
}

pub struct Summary {
    pub module: Module,
    pub count: usize,
    pub bytes: u64,
}
pub struct Preview {
    pub path: PathBuf,
    pub version: String,
    pub format: u32,
    pub checksum: String,
    pub modules: Vec<Summary>,
    /// Derived from the verified board in memory only. No format changes.
    pub todo: Option<BackupScope>,
    pub external: bool,
    pub total: u64,
    // Account-sealed, kept only for the current preview and private restore pipe.
    archive: Option<Vec<u8>>,
}
impl Preview {
    fn new(path: PathBuf, info: &Manifest, sealed: &[u8]) -> Result<Self, &'static str> {
        let mut hash = files::Sha256::new()?;
        hash.update(sealed)?;
        let checksum = hash
            .finish()?
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let modules = info
            .modules
            .iter()
            .map(|&module| {
                let (count, bytes) = if module == Module::Settings {
                    let profile = info.settings.as_ref().unwrap();
                    (
                        profile.len(),
                        profile.values().flatten().map(|v| v.len() as u64).sum(),
                    )
                } else {
                    info.files
                        .iter()
                        .filter(|f| f.module == module)
                        .fold((0, 0u64), |(count, bytes), entry| {
                            (count + 1, bytes.saturating_add(entry.meta.bytes))
                        })
                };
                Summary {
                    module,
                    count,
                    bytes,
                }
            })
            .collect();
        Ok(Self {
            path,
            archive: None,
            todo: None,
            modules,
            external: info.external,
            format: info.format,
            version: info.version.clone(),
            checksum,
            total: info
                .files
                .iter()
                .fold(sealed.len() as u64, |n, f| n.saturating_add(f.meta.bytes)),
        })
    }
    pub fn has(&self, module: Module) -> bool {
        self.modules
            .iter()
            .any(|s| s.module == module && s.count > 0)
    }
    pub fn needs_folder(&self) -> bool {
        self.modules
            .iter()
            .any(|s| s.module != Module::Settings && s.count > 0)
    }
    pub fn is_archive(&self) -> bool {
        self.archive.is_some()
    }
    pub fn recheck(self, cancel: &AtomicBool) -> Result<Inspection, &'static str> {
        if let Some(ticket) = self.archive {
            archive::inspect(&self.path, archive::Access::Ticket(&ticket), cancel)
        } else {
            inspect(&self.path, cancel)
        }
    }
    pub fn open(&self) -> Result<(), &'static str> {
        let folder = if self.is_archive() {
            self.path.parent().ok_or(LOCAL)?
        } else {
            &self.path
        };
        let path = gallery::checked_local(folder).map_err(|_| LOCAL)?;
        let _guard = files::lock(&path).map_err(|_| INVALID)?;
        open_directory(&path)
    }
}

fn key(path: &Path) -> Result<PathBuf, &'static str> {
    let resolved = path.canonicalize().map_err(|_| LOCAL)?;
    Ok(PathBuf::from(
        resolved.to_str().ok_or(LOCAL)?.to_lowercase(),
    ))
}

fn local_root() -> Result<PathBuf, &'static str> {
    let root = data_root().map_err(|_| LOCAL)?;
    if root.try_exists().map_err(|_| LOCAL)? {
        gallery::checked_local(&root).map_err(|_| LOCAL)?;
    }
    Ok(root)
}

fn backup_name() -> String {
    let mut t = SYSTEMTIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!(
        "highlighter-native-backup-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

pub fn create(
    target: &Path,
    modules: Vec<Module>,
    external: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Preview, &'static str> {
    create_backup(target, modules, external, None, cancel)
}

pub fn export_archive(
    target: &Path,
    modules: Vec<Module>,
    external: Option<&Path>,
    password: &str,
    cancel: &AtomicBool,
) -> Result<Preview, &'static str> {
    create_backup(target, modules, external, Some(password), cancel)
}

pub fn inspect_archive(
    path: &Path,
    password: &str,
    cancel: &AtomicBool,
) -> Result<Inspection, &'static str> {
    archive::inspect(path, archive::Access::Password(password), cancel)
}

fn create_backup(
    target: &Path,
    modules: Vec<Module>,
    external: Option<&Path>,
    archive_password: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Preview, &'static str> {
    if modules.is_empty() {
        return Err("请至少选择一个备份模块。");
    }
    create_backup_at(&local_root()?, target, modules, external, archive_password, cancel)
}

fn create_backup_at(
    root: &Path,
    target: &Path,
    modules: Vec<Module>,
    external: Option<&Path>,
    archive_password: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Preview, &'static str> {
    let target = gallery::checked_local(target).map_err(|_| LOCAL)?;
    let _guard = files::lock(&target).map_err(|_| LOCAL)?;
    let parent = key(&target)?;
    if root.try_exists().map_err(|_| LOCAL)? && parent.starts_with(key(root)?) {
        return Err(SEPARATE);
    }
    let settings = modules
        .contains(&Module::Settings)
        .then(profile::snapshot)
        .transpose()?;
    let mut info = Manifest {
        format: FORMAT,
        version: env!("CARGO_PKG_VERSION").into(),
        modules,
        settings,
        files: vec![],
        external: false,
    };
    info.validate()?;
    let mut sources = Vec::new();
    for &module in &info.modules {
        checkpoint(cancel)?;
        if module == Module::Settings {
            continue;
        }
        let (dir, prefix) = if module == Module::Captures {
            let (dir, prefix) = gallery::backup_library(external)
                .map_err(|_| "无法读取截图历史，请选择包含 Native 标记的有效历史目录。")?;
            info.external = prefix.starts_with("HN2-");
            if info.external && parent.starts_with(key(&dir)?) {
                return Err(SEPARATE);
            }
            (dir, prefix)
        } else {
            (root.join(module.folder()), String::new())
        };
        if let Some(library) = Library::collect(module, dir, prefix, cancel)? {
            sources.push(library);
        }
    }
    let count = sources.iter().map(|lib| lib.sizes().len()).sum::<usize>();
    if count == 0 && info.settings.is_none() {
        return Err("所选模块没有可备份的记录。");
    }
    if count > files::MAX_FILES {
        return Err("本次备份文件太多，请分模块备份。");
    }
    files::space(&target, sources.iter().flat_map(|lib| lib.sizes()))?;
    checkpoint(cancel)?;
    let path = target.join(backup_name());
    let todo = sources.iter().find_map(|lib| lib.todo);
    if let Some(password) = archive_password {
        let mut preview = archive::write(
            path.with_extension("hnbackup"),
            sources,
            info,
            password,
            cancel,
        )?;
        preview.todo = todo;
        return Ok(preview);
    }
    let mut stage = Stage::new(path.clone(), true)?;
    let mut journal = pending::Writer::start(&mut stage, &sources)?;
    for library in sources {
        library.copy(
            |module, name, path, meta| journal.copy(module, name, path, meta, cancel),
            &mut info.files,
            cancel,
        )?;
    }
    info.validate()?;
    checkpoint(cancel)?;
    let data = Zeroizing::new(serde_json::to_vec(&info).map_err(|_| OUTPUT)?);
    let sealed = preferences::Blob::transform(&data, true).map_err(|_| OUTPUT)?;
    if sealed.data().len() as u64 > MAX_MANIFEST {
        return Err("备份清单过大，请分模块备份。");
    }
    let mut preview = Preview::new(path, &info, sealed.data())?;
    preview.todo = todo;
    journal.finish(sealed.data(), cancel)?;
    stage.commit();
    Ok(preview)
}

fn load(path: &Path) -> Result<(Manifest, Preview), &'static str> {
    let data = files::read(&path.join(MANIFEST), MAX_MANIFEST).map_err(|_| INVALID)?;
    let raw = preferences::Blob::transform(&data, false).map_err(|_| ACCOUNT)?;
    let info: Manifest = serde_json::from_slice(raw.data()).map_err(|_| INVALID)?;
    info.validate()?;
    let preview = Preview::new(path.to_owned(), &info, &data)?;
    Ok((info, preview))
}

pub enum Inspection {
    Complete(Preview),
    Incomplete(Interrupted),
}

pub fn inspect(path: &Path, cancel: &AtomicBool) -> Result<Inspection, &'static str> {
    let path = gallery::checked_local(path).map_err(|_| LOCAL)?;
    match fs::symlink_metadata(path.join(MANIFEST)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return pending::preview(&path, cancel).map(Inspection::Incomplete);
        }
        Err(_) => return Err(INVALID),
        Ok(_) => {}
    }
    let _guard = files::lock(&path).map_err(|_| INVALID)?;
    let (info, mut preview) = load(&path)?;
    preview.todo = info.transfer(&path, None, cancel)?;
    checkpoint(cancel)?;
    Ok(Inspection::Complete(preview))
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Restore {
    source: PathBuf,
    dest: Option<PathBuf>,
    checksum: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archive: Option<Vec<u8>>,
}

fn check_destination(source: &Path, path: &Path) -> Result<(), &'static str> {
    destination(path)?;
    let (source, path) = (key(source)?, key(path)?);
    if source.starts_with(&path) || path.starts_with(&source) {
        return Err(SEPARATE);
    }
    Ok(())
}

pub fn request_restore(preview: &Preview, dest: Option<PathBuf>) -> Result<Restart, &'static str> {
    if preview.needs_folder() != dest.is_some() {
        return Err(ACCESS);
    }
    if let Some(folder) = &dest {
        check_destination(&preview.path, folder)?;
        files::space(
            folder,
            preview
                .modules
                .iter()
                .filter(|s| s.module != Module::Settings)
                .map(|s| s.bytes),
        )?;
    }
    let request = Restore {
        source: preview.path.clone(),
        checksum: preview.checksum.clone(),
        archive: preview.archive.clone(),
        dest,
    };
    let bytes = serde_json::to_vec(&request).map_err(|_| INVALID)?;
    if bytes.len() > RESTORE_LIMIT {
        return Err("文件夹路径过长。");
    }
    restart::send(bytes, RESTORE)
}

// Unselected modules stay local. Preserve them byte-for-byte, even if an
// index is from an older version or exceeds the limit for a new backup.
fn preserve_modules(
    root: &Path,
    stage: &mut Stage,
    replacing: Option<&Manifest>,
) -> Result<(), &'static str> {
    for module in Module::ALL {
        if module == Module::Settings || replacing.is_some_and(|info| info.contains(module)) {
            continue;
        }
        let dir = root.join(module.folder());
        if !dir.try_exists().map_err(|_| BROKEN)? {
            continue;
        }
        let _guard = files::lock(&dir).map_err(|_| BROKEN)?;
        let _todo = files::hold_todo(module, &dir)?;
        stage.folder(module)?;
        for item in fs::read_dir(&dir).map_err(|_| BROKEN)? {
            let item = item.map_err(|_| BROKEN)?;
            let raw = item.file_name();
            let Some(name) = raw.to_str().filter(|name| keep(module.folder(), name)) else {
                continue;
            };
            stage.preserve(&item.path(), module.folder(), name)?;
        }
    }
    Ok(())
}

fn preserve(stage: &mut Stage, replacing: Option<&Manifest>) -> Result<(), &'static str> {
    let root = local_root()?;
    preserve_modules(&root, stage, replacing)?;
    let log = root.join("run.log");
    if log.try_exists().map_err(|_| BROKEN)? {
        stage.preserve(&log, "", "run.log")?;
    }
    // Recordings are not a selectable backup module. Both a directory move
    // and restore into a new root must keep the local recording library.
    crate::recording::preserve_projects(&root, stage).map_err(|_| BROKEN)?;
    Ok(())
}

pub(super) fn migrate(dest: &Path) -> Result<(), &'static str> {
    destination(dest)?;
    let mut stage = Stage::new(dest.to_owned(), false)?;
    preserve(&mut stage, None)?;
    profile::publish(Some(dest), None, false)?;
    stage.commit();
    Ok(())
}

// After the UI, clipboard and gallery writers stop, re-open the exact
// manifest the user approved. An empty module never clears existing data.
pub(super) fn restore(request: Restore) -> Result<(), &'static str> {
    let _guard;
    let (info, preview, mut archive) = if let Some(ticket) = request.archive {
        let (info, preview, reader) =
            archive::load(&request.source, archive::Access::Ticket(&ticket))?;
        (info, preview, Some(reader))
    } else {
        let source = gallery::checked_local(&request.source).map_err(|_| LOCAL)?;
        _guard = files::lock(&source).map_err(|_| INVALID)?;
        let (info, preview) = load(&source)?;
        (info, preview, None)
    };
    let source = &preview.path;
    if preview.checksum != request.checksum || preview.needs_folder() != request.dest.is_some() {
        return Err("备份已变化，请重新预览后再恢复。");
    }
    if info.contains(Module::Conversations) && !crate::ai::transcript::enabled() {
        return Err("请先启用保存划词对话，再恢复含对话的备份。");
    }
    let Some(dest) = request.dest else {
        let values = info.settings.as_ref().ok_or("备份中没有可恢复的数据。")?;
        if let Some(reader) = archive.as_mut() {
            reader.transfer(&info, None, &AtomicBool::new(false))?;
        }
        return profile::publish(None, Some(values), false);
    };
    check_destination(source, &dest)?;
    let mut stage = Stage::new(dest.clone(), false)?;
    let cancel = AtomicBool::new(false);
    if let Some(reader) = archive.as_mut() {
        reader.transfer(&info, Some(&mut stage), &cancel)?;
    } else {
        info.transfer(source, Some(&mut stage), &cancel)?;
    }
    preserve(&mut stage, Some(&info))?;
    profile::publish(
        Some(&dest),
        info.settings.as_ref(),
        info.contains(Module::Captures),
    )?;
    stage.commit();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_backup_module_keeps_only_ledger_and_snapshots() {
        assert!(Module::ALL.contains(&Module::Usage));
        for name in ["usage.json", "usage.json.bak", "snapshots.json"] {
            assert!(keep("usage", name), "{name} should be allowed");
        }
        for name in [
            "rollout-2026-03-14T01-15-00.jsonl",
            "session.v2.jsonl",
            "session.v2.jsonl.zstd",
            "opencode.db",
            "usage.json.tmp",
        ] {
            assert!(!keep("usage", name), "{name} must not be included");
        }
    }
}
