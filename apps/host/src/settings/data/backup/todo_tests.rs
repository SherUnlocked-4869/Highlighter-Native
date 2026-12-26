//! These tests exercise real copies, Windows sharing rules and encrypted
//! account-local containers with an explicit synthetic root. They never
//! resolve the active data location, read preferences or publish a new root.
use super::*;
use crate::todo::{self, Board, Task};
use std::sync::atomic::AtomicU32;

static SEQ: AtomicU32 = AtomicU32::new(1);
static CANCEL: AtomicBool = AtomicBool::new(false);

fn fixture_path(id: u64) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!(".tmp-todo-backup-{id}"))
}

struct Fixture {
    root: PathBuf,
    id: u64,
}

impl Fixture {
    fn new() -> Self {
        let id =
            (u64::from(std::process::id()) << 32) + u64::from(SEQ.fetch_add(1, Ordering::Relaxed));
        let root = fixture_path(id);
        fs::create_dir(&root).unwrap();
        Self { root, id }
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir(&path).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.root, fixture_path(self.id));
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn board(title: &str) -> Board {
    let mut board = Board {
        revision: 7,
        high_water: 15,
        hide_title: true,
        ..Board::default()
    };
    if !title.is_empty() {
        board
            .add(Task {
                title: title.into(),
                notes: "SYNTHETIC ONLY".into(),
                ..Task::default()
            })
            .unwrap();
    }
    board
}

fn seed(root: &Path, b: Board) -> Vec<u8> {
    let doc = serde_json::json!({"version":1,"board":b});
    let sealed = preferences::Blob::transform(&serde_json::to_vec(&doc).unwrap(), true).unwrap();
    let dir = root.join(todo::FOLDER);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(todo::FILE), sealed.data()).unwrap();
    // Neither coordination files, temporary files nor random user files
    // placed alongside the board belong to this backup module.
    for name in [todo::WRITER, "tasks.17-0.tmp", "extra.bin", "link.png"] {
        fs::write(dir.join(name), b"unrelated").unwrap();
    }
    sealed.data().to_vec()
}

fn seed_usage(root: &Path) {
    fs::create_dir(root.join("usage")).unwrap();
    fs::write(root.join("usage/usage.json"), b"{}").unwrap();
}

fn assert_board(root: &Path, expected: &[u8]) {
    let dir = root.join(todo::FOLDER);
    assert_eq!(fs::read(dir.join(todo::FILE)).unwrap(), expected);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

fn transfer(preview: &Preview, dest: &Path, current: &Path) -> Result<(), &'static str> {
    let mut stage = Stage::new(dest.to_owned(), false)?;
    let info = if let Some(ticket) = preview.archive.as_ref() {
        let (info, actual, mut reader) =
            archive::load(&preview.path, archive::Access::Ticket(ticket))?;
        assert_eq!(actual.checksum, preview.checksum);
        reader.transfer(&info, Some(&mut stage), &CANCEL)?;
        info
    } else {
        let (info, actual) = load(&preview.path)?;
        assert_eq!(actual.checksum, preview.checksum);
        info.transfer(&preview.path, Some(&mut stage), &CANCEL)?;
        info
    };
    preserve_modules(current, &mut stage, Some(&info))?;
    stage.commit();
    Ok(())
}

#[test]
fn selected_module_round_trips_only_committed_board_in_both_formats() {
    for password in [None, Some("SYNTHETIC PASSWORD")] {
        let f = Fixture::new();
        let source = f.dir("source");
        let mut b = board("FROM BACKUP");
        let list = b.add_list("SYNTHETIC", 0).unwrap();
        let ids = b
            .import(
                "DONE\nTRASH",
                todo::ImportMode::Split,
                Task {
                    list,
                    ..Task::default()
                },
            )
            .unwrap();
        b.make_template("SAMPLE", &ids).unwrap();
        b.filters.push(todo::Filter {
            name: "SAMPLE".into(),
            list: Some(list),
            ..todo::Filter::default()
        });
        b.complete(ids[0], 1).unwrap();
        b.trash(ids[1], 2, false).unwrap();
        let original = seed(&source, b);
        let local = f.dir("current");
        let untouched = seed(&local, board("CURRENT"));
        seed_usage(&local);
        let backup = create_backup_at(
            &source,
            &f.dir("output"),
            vec![Module::Todo],
            None,
            password,
            &CANCEL,
        )
        .unwrap();
        assert!(backup.has(Module::Todo) && backup.needs_folder());
        assert_eq!(
            backup.todo,
            Some(BackupScope {
                tasks: 2,
                trash: 1,
                lists: 1,
                templates: 1,
                filters: 1
            })
        );
        assert_eq!(backup.modules[0].count, 1);
        assert_eq!(backup.modules[0].bytes, original.len() as u64);
        let checked = if let Some(password) = password {
            assert!(inspect_archive(&backup.path, "", &CANCEL).is_err());
            inspect_archive(&backup.path, password, &CANCEL)
        } else {
            assert_board(&backup.path, &original);
            inspect(&backup.path, &CANCEL)
        };
        let Inspection::Complete(preview) = checked.unwrap() else {
            panic!()
        };
        assert_eq!(preview.checksum, backup.checksum);
        assert_eq!(preview.todo, backup.todo);
        let dest = f.dir("dest");
        transfer(&preview, &dest, &local).unwrap();
        assert_board(&dest, &original);
        assert_eq!(fs::read(dest.join("usage/usage.json")).unwrap(), b"{}");
        assert_eq!(
            fs::read(local.join(todo::FOLDER).join(todo::FILE)).unwrap(),
            untouched
        );
    }
}

#[test]
fn old_or_unselected_and_explicitly_empty_modules_keep_existing_tasks() {
    for selected in [false, true] {
        let f = Fixture::new();
        let source = f.dir("source");
        seed_usage(&source);
        seed(&source, board(if selected { "" } else { "NOT SELECTED" }));
        let mut modules = vec![Module::Usage];
        if selected {
            modules.push(Module::Todo);
            assert!(
                create_backup_at(
                    &source,
                    &f.dir("empty"),
                    vec![Module::Todo],
                    None,
                    None,
                    &CANCEL
                )
                .is_err()
            );
        }
        let out = f.dir("output");
        let preview = create_backup_at(&source, &out, modules, None, None, &CANCEL).unwrap();
        assert!(!preview.has(Module::Todo));
        assert!(preview.todo.is_none());
        assert_eq!(
            preview.modules.iter().any(|s| s.module == Module::Todo),
            selected
        );
        assert!(!preview.path.join(todo::FOLDER).exists());
        let local = f.dir("current");
        let original = seed(&local, board("MUST SURVIVE"));
        let dest = f.dir("dest");
        transfer(&preview, &dest, &local).unwrap();
        assert_board(&dest, &original);
        assert_eq!(fs::read(dest.join("usage/usage.json")).unwrap(), b"{}");
    }
}

#[test]
fn an_empty_or_invalid_payload_cannot_replace_local_tasks_even_with_a_matching_digest() {
    let f = Fixture::new();
    let source = f.dir("source");
    let encoded = seed(&source, board(""));
    assert!(todo::verify_sealed(&encoded).is_err());
    let mut hash = files::Sha256::new().unwrap();
    hash.update(&encoded).unwrap();
    let mut info = Manifest {
        format: FORMAT,
        version: "0.9.4".into(),
        modules: vec![Module::Todo],
        external: false,
        files: vec![Entry {
            module: Module::Todo,
            name: todo::FILE.into(),
            meta: Stamp {
                bytes: encoded.len() as u64,
                modified: std::time::SystemTime::now(),
            },
            hash: hash.finish().unwrap(),
        }],
        settings: None,
    };
    info.validate().unwrap();
    assert!(info.transfer(&source, None, &CANCEL).is_err());
    for bytes in [0, todo::MAX_BYTES + 1] {
        info.files[0].meta.bytes = bytes;
        assert!(info.validate().is_err());
    }
    info.files[0].meta.bytes = encoded.len() as u64;
    for name in [todo::WRITER, "tasks.tmp", "extra.bin", "../tasks.bin"] {
        info.files[0].name = name.into();
        assert!(info.validate().is_err());
    }
}

#[test]
fn move_preserves_unsupported_boards_without_exporting_them() {
    let f = Fixture::new();
    let local = f.dir("current");
    let source = local.join(todo::FOLDER);
    fs::create_dir(&source).unwrap();
    let future = b"UNREADABLE FUTURE FORMAT";
    fs::write(source.join(todo::FILE), future).unwrap();
    let out = f.dir("output");
    assert!(create_backup_at(&local, &out, vec![Module::Todo], None, None, &CANCEL).is_err());
    assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    let dest = f.dir("dest");
    let mut stage = Stage::new(dest.clone(), false).unwrap();
    preserve_modules(&local, &mut stage, None).unwrap();
    stage.commit();
    assert_board(&dest, future);
    assert_board(&local, future);
}

#[test]
fn failed_move_or_damaged_restore_does_not_publish_partial_files() {
    let f = Fixture::new();
    let source = f.dir("source");
    seed_usage(&source);
    seed(&source, board("SNAPSHOT"));
    let local = f.dir("current");
    let current = seed(&local, board("CURRENT"));
    seed_usage(&local);
    let dest = f.dir("dest");
    let mut stage = Stage::new(dest.clone(), false).unwrap();
    let _held = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(local.join(todo::FOLDER).join(todo::WRITER))
        .unwrap();
    assert!(preserve_modules(&local, &mut stage, None).is_err());
    assert!(dest.join("usage/usage.json").exists());
    drop(stage);
    drop(_held);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    let preview = create_backup_at(
        &source,
        &f.dir("backup"),
        vec![Module::Usage, Module::Todo],
        None,
        None,
        &CANCEL,
    )
    .unwrap();
    fs::write(preview.path.join(todo::FOLDER).join(todo::FILE), b"damaged").unwrap();
    assert!(inspect(&preview.path, &CANCEL).is_err());
    assert!(transfer(&preview, &dest, &local).is_err());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    assert_eq!(
        fs::read(local.join(todo::FOLDER).join(todo::FILE)).unwrap(),
        current
    );
}

#[test]
fn writer_blocks_backup_across_processes() {
    use std::{os::windows::process::CommandExt, process::Command};
    const MARKER: &str = "HIGHLIGHTER_SYNTHETIC_BACKUP_ID";
    if let Ok(id) = std::env::var(MARKER) {
        let root = fixture_path(id.parse().unwrap());
        let err = create_backup_at(
            &root.join("source"),
            &root.join("output"),
            vec![Module::Todo],
            None,
            None,
            &CANCEL,
        )
        .err()
        .unwrap();
        assert_eq!(err, "待办文件正在使用或无法读取，请稍后重试。");
        println!("HELD WRITER REJECTED");
        return;
    }
    let f = Fixture::new();
    let source = f.dir("source");
    let out = f.dir("output");
    seed(&source, board("LOCK TEST"));
    let dir = source.join(todo::FOLDER);
    let writer = || {
        fs::File::options()
            .write(true)
            .share_mode(0)
            .open(dir.join(todo::WRITER))
    };
    let lock = writer().unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .creation_flags(0x08000000)
        .args([
            "--exact",
            &format!(
                "{}::writer_blocks_backup_across_processes",
                module_path!().split_once("::").unwrap().1
            ),
            "--nocapture",
        ])
        .env(MARKER, f.id.to_string())
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && log.contains("HELD WRITER REJECTED"),
        "{log} {:?}",
        result.stderr
    );
    assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    drop(lock);
    let library = Library::collect(Module::Todo, dir.clone(), String::new(), &CANCEL)
        .unwrap()
        .unwrap();
    assert!(writer().is_err());
    drop(library);
    assert!(writer().is_ok());
}
