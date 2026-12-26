//! One account-protected file. Readers never create data. Writers re-read the
//! committed version while holding both the maintenance gate and an exclusive
//! file handle. A revision conflict must go back to the editor, never overwrite.
use super::{Board, runtime};
use crate::{file_identity::Identity, gallery, preferences::Blob, settings};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use zeroize::Zeroizing;

pub(crate) const FOLDER: &str = "Todo-v1";
pub(crate) const FILE: &str = "tasks.bin";
pub(crate) const WRITER: &str = "writer.lock";
pub(crate) const MAX_BYTES: u64 = 32 * 1024 * 1024;
const VERSION: u32 = 1;
const INVALID: &str = "待办文件损坏或当前 Windows 账户无法读取，原文件已保留。";
const DIRECTORY: &str = "待办数据目录不可用。请检查目录权限，不能使用链接或网络位置。";
const WRITE: &str = "未能保存待办，请检查磁盘空间或数据目录权限。";
const LARGE: &str = "待办文件超过 32 MiB，未覆盖原文件。";
pub const CONFLICT: &str = "待办已在其他窗口更改，请刷新后重试。";
static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document<T> {
    version: u32,
    board: T,
}

fn root() -> Result<PathBuf, String> {
    settings::data_root().map_err(|_| DIRECTORY.to_owned())
}

pub fn path() -> Result<PathBuf, String> {
    Ok(root()?.join(FOLDER).join(FILE))
}

/// The caller should first explicitly open a task surface before requesting a watch.
pub fn watch_root() -> Result<PathBuf, String> {
    let root = root()?;
    let _guard = folders(&root, true)?;
    Ok(root.join(FOLDER))
}

fn open_dir(dir: &Path, create: bool) -> Result<Option<File>, String> {
    if create
        && let Err(e) = fs::create_dir(dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(DIRECTORY.into());
    }
    let file = match File::options()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(dir)
    {
        Ok(f) => f,
        Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DIRECTORY.into()),
    };
    Identity::read(&file, true).map_err(|_| DIRECTORY)?;
    gallery::checked_local(dir).map_err(|_| DIRECTORY)?;
    Ok(Some(file))
}

fn folders(root: &Path, create: bool) -> Result<Option<(File, File)>, String> {
    if create && !root.try_exists().map_err(|_| DIRECTORY)? {
        gallery::checked_local(root.parent().ok_or(DIRECTORY)?).map_err(|_| DIRECTORY)?;
    }
    let Some(hold) = open_dir(root, create)? else {
        return Ok(None);
    };
    Ok(open_dir(&root.join(FOLDER), create)?.map(|dir| (hold, dir)))
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(test, derive(Default))]
pub(super) struct Publication {
    path: PathBuf,
    file: Identity,
    revision: u64,
}

fn open_file(path: &Path) -> Result<Option<(File, u64, Identity)>, String> {
    let file = match File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID.into()),
    };
    let (len, id) = Identity::read(&file, false).map_err(|_| INVALID)?;
    if len > MAX_BYTES {
        return Err(LARGE.into());
    }
    Ok(Some((file, len, id)))
}

fn read_versioned(path: &Path) -> Result<(Board, Option<Publication>), String> {
    let Some((file, len, id)) = open_file(path)? else {
        return Ok((Board::default(), None));
    };
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 != len {
        return Err(INVALID.into());
    }
    let board = decode(&bytes)?;
    let publication = Publication {
        path: path.to_owned(),
        file: id,
        revision: board.revision,
    };
    Ok((board, Some(publication)))
}

fn read_file(path: &Path) -> Result<Board, String> {
    read_versioned(path).map(|(board, _)| board)
}

fn decode(bytes: &[u8]) -> Result<Board, String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
        return Err(INVALID.into());
    }
    let decoded = Blob::transform(bytes, false).map_err(|_| INVALID)?;
    let doc: Document<Board> = serde_json::from_slice(decoded.data()).map_err(|_| INVALID)?;
    if doc.version != VERSION {
        return Err("此版本不支持该待办数据格式，原文件已保留。".into());
    }
    if doc.board.revision == 0 {
        return Err(INVALID.into());
    }
    doc.board.validate().map_err(|_| INVALID)?;
    Ok(doc.board)
}

const BACKUP_ERROR: &str = "待办文件缺失、版本不兼容或无法校验，未更改原目录。";

/// Counts only. Never copy a title, note or reference to the backup preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupScope {
    pub tasks: usize,
    pub trash: usize,
    pub lists: usize,
    pub templates: usize,
    pub filters: usize,
}

// A revision number and notification preference alone must never replace
// existing tasks. A library of just lists, filters or templates is meaningful.
fn scope(b: &Board) -> Option<BackupScope> {
    let trash = b.tasks.iter().filter(|t| t.trash.is_some()).count();
    let rows = BackupScope {
        tasks: b.tasks.len() - trash,
        trash,
        lists: b.lists.len(),
        templates: b.templates.len(),
        filters: b.filters.len() + b.smart_lists.len(),
    };
    (rows != BackupScope::default()).then_some(rows)
}

pub(crate) fn backup_scope(file: &Path) -> Result<Option<BackupScope>, &'static str> {
    match read_file(file) {
        Ok(b) if b.revision != 0 => Ok(scope(&b)),
        _ => Err(BACKUP_ERROR),
    }
}

pub(crate) fn verify_sealed(bytes: &[u8]) -> Result<BackupScope, &'static str> {
    decode(bytes)
        .ok()
        .and_then(|b| scope(&b))
        .ok_or(BACKUP_ERROR)
}

fn load_versioned(root: &Path) -> Result<(Board, Option<Publication>), String> {
    let Some(_guard) = folders(root, false)? else {
        return Ok((Board::default(), None));
    };
    read_versioned(&root.join(FOLDER).join(FILE))
}

pub(super) fn reminder_snapshot() -> Result<(Board, Option<Publication>), String> {
    load_versioned(&root()?)
}

fn load_at(root: &Path) -> Result<Board, String> {
    load_versioned(root).map(|(board, _)| board)
}

pub fn load() -> Result<Board, String> {
    load_at(&root()?)
}

fn seal(board: &Board) -> Result<Blob, String> {
    let doc = Document {
        version: VERSION,
        board,
    };
    let raw = Zeroizing::new(serde_json::to_vec(&doc).map_err(|_| WRITE)?);
    if raw.len() as u64 > MAX_BYTES {
        return Err(LARGE.into());
    }
    let encrypted = Blob::transform(&raw, true).map_err(|_| WRITE)?;
    if encrypted.data().len() as u64 > MAX_BYTES {
        return Err(LARGE.into());
    }
    Ok(encrypted)
}

fn publish(path: &Path, contents: &[u8], replace: bool) -> io::Result<()> {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{seq}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let id = Identity::read(&file, false)?.1;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let (from, to) = (wide(&tmp), wide(path));
        let flags = MOVEFILE_WRITE_THROUGH
            | if replace {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err()
        && let Ok(f) = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&tmp)
        && let Ok((_, cur)) = Identity::read(&f, false)
        && (cur.volume, cur.index) == (id.volume, id.index)
    {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[derive(Debug)]
struct Commit<T> {
    value: T,
    before: Board,
    after: Board,
}

fn write_at<T>(
    root: &Path,
    f: impl FnOnce(&mut Board) -> Result<T, String>,
) -> Result<Commit<T>, String> {
    let _dirs = folders(root, true)?;
    let dir = root.join(FOLDER);
    let _writer = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join(WRITER))
        .map_err(|_| "待办正在保存，请稍后重试。")?;
    Identity::read(&_writer, false).map_err(|_| DIRECTORY)?;
    let path = dir.join(FILE);
    let before = read_file(&path)?;
    let mut after = before.clone();
    let value = f(&mut after)?;
    if after != before {
        after.revision = before.revision.checked_add(1).ok_or(WRITE)?;
        after.high_water = after.high_water.max(before.high_water);
        after.validate()?;
        let encoded = seal(&after)?;
        publish(&path, encoded.data(), before.revision != 0).map_err(|_| WRITE)?;
    }
    Ok(Commit {
        value,
        before,
        after,
    })
}

impl Publication {
    fn matches_file(&self) -> Result<(), String> {
        match open_file(&self.path)? {
            Some((_, _, id)) if id == self.file => Ok(()),
            _ => Err(CONFLICT.into()),
        }
    }

    fn finish_at(&self, root: &Path, apply: impl FnOnce(&mut Board)) -> Result<(), String> {
        if root.join(FOLDER).join(FILE) != self.path {
            return Err(CONFLICT.into());
        }
        // Never create a data root or a task file during shutdown. Verify
        // before opening the writer lock, then again under that lock.
        let _dirs = folders(root, false)?.ok_or(CONFLICT)?;
        self.matches_file()?;
        write_at(root, |board| {
            if board.revision != self.revision {
                return Err(CONFLICT.into());
            }
            self.matches_file()?;
            apply(board);
            Ok(())
        })?;
        Ok(())
    }

    /// Use the installer's existing operation guard when it owns shutdown.
    /// Other exits acquire the same maintenance gate after the UI releases it.
    pub(super) fn finish(
        self,
        setup_guard: Option<&std::os::windows::io::OwnedHandle>,
        apply: impl FnOnce(&mut Board),
    ) -> Result<(), String> {
        let _guard = setup_guard
            .is_none()
            .then(settings::data::try_operation)
            .transpose()?;
        self.finish_at(&root()?, apply)
    }
}

fn transaction<T>(f: impl FnOnce(&mut Board) -> Result<T, String>) -> Result<Commit<T>, String> {
    let operation = settings::data::try_operation()?;
    let commit = write_at(&root()?, f)?;
    drop(operation);
    if commit.before.revision != commit.after.revision {
        runtime::changed();
    }
    Ok(commit)
}

/// Use for a reminder claim or any mutation that should operate on the latest data.
pub fn update<T>(f: impl FnOnce(&mut Board) -> Result<T, String>) -> Result<T, String> {
    transaction(f).map(|commit| commit.value)
}

fn apply(current: &mut Board, base: Option<&Board>, incoming: &Board) -> Result<(), String> {
    let compatible = match base {
        Some(base) => base.revision == incoming.revision && current.same_content(base),
        None => current.revision == incoming.revision,
    };
    if !compatible {
        return Err(CONFLICT.into());
    }
    current.apply_snapshot(incoming);
    Ok(())
}

/// Without a base snapshot a different revision is always a conflict.
pub fn save(board: &mut Board) -> Result<(), String> {
    *board = transaction(|current| apply(current, None, board))?.after;
    Ok(())
}

/// Save a user edit based on an earlier snapshot. A delivery between display
/// and save is folded in under the writer lock, but concurrent edits conflict.
/// Return the exact pre-edit board for undo, including receipts for reminders
/// the user just rescheduled or removed. Errors leave the draft unchanged.
pub fn save_from(base: &Board, changed: &mut Board) -> Result<Board, String> {
    let commit = transaction(|current| apply(current, Some(base), changed))?;
    *changed = commit.after;
    Ok(commit.before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::Task;
    mod receipts;

    #[test]
    fn a_smart_only_backup_is_meaningful_and_can_be_loaded() {
        let sample = Sample::new();
        let mut b = Board::default();
        b.save_smart(crate::todo::SmartList {
            name: "SYNTHETIC".into(),
            query: "term".into(),
            ..Default::default()
        })
        .unwrap();
        write_at(&sample.0, |cur| apply(cur, None, &b)).unwrap();
        assert_eq!(
            backup_scope(&sample.0.join(FOLDER).join(FILE))
                .unwrap()
                .unwrap()
                .filters,
            1
        );
        assert!(load_at(&sample.0).unwrap().same_content(&b));
    }

    struct Sample(PathBuf);
    impl Sample {
        fn new() -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join(format!(
                    ".tmp-todo-storage-{}-{}",
                    std::process::id(),
                    SEQ.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn seed(&self) -> Board {
            let commit = write_at(&self.0, |b| {
                b.tasks.push(Task {
                    id: 1,
                    title: "SYNTHETIC LOCAL TASK ONLY".into(),
                    ..Task::default()
                });
                Ok(())
            })
            .unwrap();
            assert_eq!(commit.before.revision, 0);
            assert_eq!(commit.after.revision, 1);
            load_at(&self.0).unwrap()
        }
    }
    impl Drop for Sample {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn saved_date_ranges_and_creation_times_survive_an_encrypted_store_upgrade() {
        use crate::todo::{DateRange, Filter, Sort, View, day};
        let sample = Sample::new();
        let old = sample.seed();
        let path = sample.0.join(FOLDER).join(FILE);
        let original = fs::read(&path).unwrap();
        // The seed has no creation field. Merely opening the old file must
        // neither rewrite it nor attribute the time of upgrade to an old item.
        let mut b = load_at(&sample.0).unwrap();
        assert_eq!(b.get(1).unwrap().created, None);
        assert_eq!(fs::read(&path).unwrap(), original);
        let list = b.add_list("SYNTHETIC LIST", 2).unwrap();
        let due = 30_000_000;
        let id = b
            .add(Task {
                title: "SYNTHETIC NEW ITEM".into(),
                due: Some(due),
                list,
                tags: vec!["A".into()],
                ..Default::default()
            })
            .unwrap();
        let stamp = b.get(id).unwrap().created.unwrap();
        b.filters.push(Filter {
            name: "SYNTHETIC RANGES".into(),
            tag: "A".into(),
            query: "new".into(),
            due_range: Some(DateRange::between(day(due) - 1, day(due))),
            created_range: Some(DateRange::between(day(stamp), day(stamp))),
            ..Default::default()
        });
        let before = write_at(&sample.0, |cur| apply(cur, Some(&old), &b))
            .unwrap()
            .before;
        assert_eq!(before, old);
        let restored = load_at(&sample.0).unwrap();
        assert!(restored.same_content(&b));
        assert_eq!(restored.get(1).unwrap().created, None);
        assert_eq!(restored.get(id).unwrap().created, Some(stamp));
        assert_eq!(restored.lists[0].created, b.lists[0].created);
        assert_eq!(
            restored.ids(View::All, Sort::Due, &restored.filters[0], stamp),
            [id]
        );
        assert_eq!(
            backup_scope(&path).unwrap(),
            Some(BackupScope {
                tasks: 2,
                lists: 1,
                filters: 1,
                ..Default::default()
            })
        );
    }

    #[test]
    fn no_create_on_read_account_protection_and_stale_writer() {
        let sample = Sample::new();
        assert_eq!(load_at(&sample.0).unwrap(), Board::default());
        let dir = sample.0.join(FOLDER);
        assert!(!dir.exists());
        let old = sample.seed();
        let file = dir.join(FILE);
        assert_eq!(backup_scope(&file).unwrap().unwrap().tasks, 1);
        let bytes = fs::read(&file).unwrap();
        assert!(!bytes.windows(9).any(|s| s == b"SYNTHETIC"));
        let noop = write_at(&sample.0, |b| apply(b, None, &old)).unwrap();
        assert_eq!(noop.before, noop.after);
        assert_eq!(noop.after.revision, 1);
        let edit = write_at(&sample.0, |b| {
            b.tasks[0].star = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(edit.after.revision, 2);
        assert_eq!(
            write_at(&sample.0, |b| apply(b, None, &old)).unwrap_err(),
            CONFLICT
        );
        assert!(load_at(&sample.0).unwrap().tasks[0].star);
    }

    #[test]
    fn lock_error_cancel_invalid_graph_and_replace_failure_preserve_file() {
        let sample = Sample::new();
        let before = sample.seed();
        let dir = sample.0.join(FOLDER);
        let held = File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join("writer.lock"))
            .unwrap();
        assert!(write_at(&sample.0, |_| Ok(())).is_err());
        drop(held);
        let fail = write_at(&sample.0, |b| {
            b.tasks.clear();
            Err::<(), _>("cancel".to_owned())
        });
        assert_eq!(fail.unwrap_err(), "cancel");
        assert!(
            write_at(&sample.0, |b| {
                b.tasks[0].deps.push(1);
                Ok(())
            })
            .is_err()
        );
        let held = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join(FILE))
            .unwrap();
        assert!(
            write_at(&sample.0, |b| {
                b.tasks.clear();
                Ok(())
            })
            .is_err()
        );
        drop(held);
        assert_eq!(load_at(&sample.0).unwrap(), before);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[test]
    fn permanently_erasing_an_occurrence_keeps_one_reloadable_series() {
        use crate::todo::Repeat;
        let sample = Sample::new();
        let (first, middle, last) = write_at(&sample.0, |b| {
            let first = b.add(Task {
                title: "Synthetic series".into(),
                due: Some(10),
                repeat: Some(Repeat::Daily),
                ..Task::default()
            })?;
            b.complete(first, 10)?;
            let middle = b.tasks[0].id;
            b.complete(middle, 1450)?;
            let last = b.tasks[0].id;
            b.trash(middle, 1451, false)?;
            Ok((first, middle, last))
        })
        .unwrap()
        .value;
        write_at(&sample.0, |b| b.erase(middle)).unwrap();
        let reloaded = load_at(&sample.0).unwrap();
        assert!(reloaded.get(middle).is_none());
        let active = reloaded.get(last).unwrap();
        assert!(active.active());
        assert_eq!(active.due, Some(2890));
        assert_eq!(active.previous, Some(first));
        write_at(&sample.0, |b| {
            b.reopen(first)?;
            b.complete(first, 1500)?;
            assert_eq!(b.tasks.len(), 2);
            b.trash(first, 1510, false)?;
            b.erase(first)?;
            assert_eq!(b.get(last).unwrap().previous, None);
            b.complete(last, 2890)?;
            Ok(())
        })
        .unwrap();
        let continued = load_at(&sample.0).unwrap();
        assert_eq!(continued.tasks.len(), 2);
        assert_eq!(continued.tasks[0].previous, Some(last));
        assert_eq!(continued.tasks[0].due, Some(4330));
        assert!(continued.tasks[0].active());
    }

    #[test]
    fn invalid_or_future_file_is_never_treated_as_empty() {
        let sample = Sample::new();
        let board = sample.seed();
        let path = sample.0.join(FOLDER).join(FILE);
        let raw = serde_json::to_vec(&Document {
            version: VERSION + 1,
            board,
        })
        .unwrap();
        let future = Blob::transform(&raw, true).unwrap();
        for bytes in [b"broken".as_slice(), b"".as_slice(), future.data()] {
            fs::write(&path, bytes).unwrap();
            assert!(load_at(&sample.0).is_err());
            assert!(write_at(&sample.0, |_| Ok(())).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
}
