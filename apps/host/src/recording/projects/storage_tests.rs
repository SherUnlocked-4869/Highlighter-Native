use super::*;
struct Sample(PathBuf);
impl Sample {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
            .join(format!(".tmp-project-store-{}", unique_id(&[])));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn index(&self) -> PathBuf {
        self.0.join(STORE_FILE)
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        assert_eq!(self.0.parent(), Some(repo.as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".tmp-project-store-rec-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn project(i: usize) -> Project {
    Project {
        id: format!("rec-{i}"),
        name: format!("样本{i}"),
        path: format!("sample-{i}.mp4"),
        status: "saved".into(),
        ..Default::default()
    }
}
fn edit(i: usize) -> ProjectEdit {
    ProjectEdit {
        id: format!("edit-{i}"),
        kind: "marker".into(),
        created_at: i as u64,
        note: "sample".into(),
        data: "x".repeat(512),
    }
}

#[test]
fn single_edit_cost() {
    let root = Sample::new();
    let index = root.index();
    let mut store = ProjectStore::default();
    for i in 0..1000 {
        let mut p = project(i);
        p.push_edit(edit(i));
        store.projects.push(p);
    }
    write_store(&index, &store).unwrap();
    let mut elapsed = Vec::new();
    for i in 0..33 {
        let start = Instant::now();
        let mut store = read_store(&index).unwrap();
        let p = &mut store.projects[0];
        p.hydrate(&index).unwrap();
        p.push_edit(edit(i + 1000));
        write_store(&index, &store).unwrap();
        if i >= 3 {
            elapsed.push(start.elapsed().as_micros());
        }
    }
    elapsed.sort_unstable();
    eprintln!(
        "1000 projects single edit: p50 {} p95 {} max {} us, index {} bytes",
        elapsed[14],
        elapsed[28],
        elapsed[29],
        fs::metadata(index).unwrap().len()
    );
}

fn plan(i: usize) -> ProjectEdit {
    let mut entry = edit(i);
    entry.kind = "trim-audio".into();
    entry.data = r#"{"trim_start_ms":2,"trim_end_ms":10,"mute":true,"volume_percent":100}"#.into();
    entry
}

fn history(index: &Path, item: &Project) -> PathBuf {
    index
        .with_file_name(store::EDITS)
        .join(item.history.as_ref().unwrap().filename())
}

#[test]
fn count_limits_and_explicit_archive_free_a_slot_without_deleting_media() {
    let sample = Sample::new();
    let path = sample.index();
    let mut store = ProjectStore::default();
    for i in 0..999 {
        store.insert(project(i)).unwrap();
        assert_eq!(store.capacity(false).warning, i >= 799);
    }
    assert!(!store.capacity(false).full);
    let mut last = project(999);
    last.path = sample.0.join("last.mp4").to_string_lossy().into_owned();
    fs::write(&last.path, b"original").unwrap();
    last.push_edit(plan(3));
    last.removed = true;
    store.insert(last.clone()).unwrap();
    write_store(&path, &store).unwrap();
    assert!(store.capacity(false).full);
    assert_eq!(store.insert(project(1000)).unwrap_err(), store::FULL);
    let bytes = fs::read(&path).unwrap();
    store.projects.push(project(1000));
    assert_eq!(write_store(&path, &store), Err(store::FULL));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(archive::archive_at(&path, &project(0).target()).is_err());
    let temp = archive::archive_at(&path, &last.target()).unwrap();
    assert!(archive::archived(&path, &last.path).unwrap());
    let kept = read_test_projects(&temp);
    assert_eq!(kept[0].edits, last.edits);
    assert!(kept[0].removed);
    assert_eq!(fs::read(&last.path).unwrap(), b"original");
    let mut reopened = read_store(&path).unwrap();
    assert_eq!(reopened.projects.len(), 999);
    reopened.insert(project(1000)).unwrap();
    write_store(&path, &reopened).unwrap();
}

#[test]
fn byte_boundary_uses_serialized_utf8_and_rejects_one_byte_extra() {
    let sample = Sample::new();
    let index = sample.index();
    let mut store = ProjectStore::default();
    store.insert(project(0)).unwrap();
    let size = store::prepare(&store).unwrap().0.len();
    store.projects[0]
        .name
        .push_str(&"x".repeat(STORE_MAX_BYTES - size - 1));
    write_store(&index, &store).unwrap();
    let almost = read_store(&index).unwrap().capacity(false);
    assert!(almost.warning && !almost.full && almost.bytes == STORE_MAX_BYTES - 1);
    store.projects[0].name.push('a');
    write_store(&index, &store).unwrap();
    let exactly = read_store(&index).unwrap().capacity(false);
    assert!(exactly.full && exactly.bytes == STORE_MAX_BYTES);
    store.projects[0].name.push('b');
    assert_eq!(write_store(&index, &store), Err(store::FULL));
    assert_eq!(
        read_store(&index).unwrap().projects[0].name,
        store.projects[0].name.trim_end_matches('b')
    );
}

#[test]
fn edit_199_to_201_keeps_last_plan_and_never_rewrites_another_history() {
    let sample = Sample::new();
    let index = sample.index();
    let mut store = ProjectStore::default();
    let p = store.insert(project(0)).unwrap();
    p.push_edit(plan(0));
    for i in 1..199 {
        p.push_edit(edit(i));
    }
    assert_eq!(p.edit_count(), 199);
    let other = store.insert(project(1)).unwrap();
    other.push_edit(plan(99));
    write_store(&index, &store).unwrap();
    let loaded = read_store(&index).unwrap();
    assert!(loaded.projects.iter().all(|p| p.edits.is_empty()));
    let unchanged = history(&index, &loaded.projects[1]);
    let first = history(&index, &loaded.projects[0]);
    use std::os::windows::fs::OpenOptionsExt;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&unchanged)
        .unwrap();
    for i in [199, 200] {
        update_at(&index, &project(0).target(), true, |item| {
            item.push_edit(edit(i));
            assert_eq!(item.edits.len(), 200);
            assert!(latest_edit_plan(item).unwrap().mute);
            Ok(())
        })
        .unwrap();
    }
    assert!(!first.exists());
    assert_eq!(
        history(&index, &read_store(&index).unwrap().projects[1]),
        unchanged
    );
    drop(held);
    assert_eq!(
        fs::read_dir(index.with_file_name(store::EDITS))
            .unwrap()
            .count(),
        2
    );
    let mut reopened = read_test_projects(&index);
    assert_eq!(reopened.remove(0).edits.last().unwrap().id, "edit-200");
    assert_eq!(reopened[0].edits, [plan(99)]);
}

#[test]
fn old_index_is_preserved_on_migration_failure_and_rollback_includes_new_edits() {
    let sample = Sample::new();
    let index = sample.index();
    let mut old = ProjectStore::default();
    let p = old.insert(project(0)).unwrap();
    p.captured_tracks = Some(3);
    p.session_id = "session-original".into();
    p.system_track = "speaker.wav".into();
    p.microphone_track = "mic.wav".into();
    p.removed = true;
    p.push_edit(plan(1));
    let original = serde_json::to_vec_pretty(&old).unwrap();
    fs::write(&index, &original).unwrap();
    let mut desc = read_store(&index).unwrap().projects.remove(0);
    desc.describe_inline().unwrap();
    desc.edits.clear();
    let loaded = read_store(&index).unwrap();
    assert_eq!(
        store::commit(&index, &loaded, |_| Err("disk full")),
        Err("disk full")
    );
    assert_eq!(fs::read(&index).unwrap(), original);
    let archive = sample.0.join(store::ARCHIVES).join(format!(
        "original-{}.json",
        store::digest(&original).unwrap()
    ));
    assert_eq!(fs::read(&archive).unwrap(), original);
    write_store(&index, &loaded).unwrap();
    let saved = read_store(&index).unwrap();
    assert!(desc.same_edit_version(&saved.projects[0]));
    assert!(serde_json::from_slice::<ProjectStore>(&fs::read(&index).unwrap()).is_err());
    update_at(&index, &desc.target(), true, |p| {
        p.push_edit(plan(2));
        Ok(())
    })
    .unwrap();
    let current = fs::read(&index).unwrap();
    let out = archive::export_at(&index).unwrap();
    let legacy: ProjectStore =
        serde_json::from_slice(&fs::read(out.join(STORE_FILE)).unwrap()).unwrap();
    let p = &legacy.projects[0];
    assert_eq!(p.edits, [plan(1), plan(2)]);
    assert!(p.removed && p.history.is_none() && latest_edit_plan(p).unwrap().mute);
    assert_eq!(p.captured_tracks, Some(3));
    assert_eq!(p.microphone_track, "mic.wav");
    assert_eq!(p.session_id, "session-original");
    assert_eq!(fs::read(archive).unwrap(), original);
    assert_eq!(fs::read(&index).unwrap(), current);
}

#[test]
fn interrupted_commit_ignores_unreferenced_history_and_damaged_files_fail_closed() {
    let sample = Sample::new();
    let index = sample.index();
    let mut store = ProjectStore::default();
    store.insert(project(0)).unwrap().push_edit(plan(1));
    write_store(&index, &store).unwrap();
    let original = fs::read(&index).unwrap();
    let mut loaded = read_store(&index).unwrap();
    let p = &mut loaded.projects[0];
    p.hydrate(&index).unwrap();
    p.push_edit(plan(2));
    // Simulate a crash after the sidecar has been published but before the index.
    let (_, files) = store::prepare(&loaded).unwrap();
    let next = sample.0.join(store::EDITS).join(&files[0].0);
    fs::write(&next, &files[0].1).unwrap();
    assert_eq!(read_test_projects(&index)[0].edits, [plan(1)]);
    assert!(store::commit(&index, &loaded, |_| Err("disk full")).is_err());
    assert_eq!(fs::read(&index).unwrap(), original);
    assert_eq!(read_test_projects(&index)[0].edits, [plan(1)]);
    write_store(&index, &loaded).unwrap();
    assert_eq!(read_test_projects(&index)[0].edits, [plan(1), plan(2)]);
    fs::write(&next, b"bad").unwrap();
    let mut broken = read_store(&index).unwrap();
    assert_eq!(
        broken.projects[0].hydrate(&index),
        Err(store::HISTORY_ERROR)
    );
    assert!(archive::export_at(&index).is_err());
    assert_eq!(fs::read(&next).unwrap(), b"bad");
}

#[test]
fn concurrent_rename_and_save_preserve_both_and_reject_a_stale_writer() {
    let sample = Sample::new();
    let index = sample.index();
    let mut initial = ProjectStore::default();
    initial.insert(project(0)).unwrap().push_edit(plan(1));
    write_store(&index, &initial).unwrap();
    let lock = format!(r"Local\Highlighter.Test.{}", unique_id(&[]));
    let target = project(0).target();
    thread::scope(|scope| {
        for rename in [true, false] {
            let (lock, index, target) = (&lock, &index, &target);
            scope.spawn(move || {
                let _held = lock_named(lock, 3000).unwrap();
                update_at(index, target, !rename, |p| {
                    if rename {
                        p.name = "new name".into();
                    } else {
                        p.check_baseline(Some("edit-1"))?;
                        p.apply_saved_plan(plan(2), true);
                    }
                    Ok(())
                })
                .unwrap();
            });
        }
    });
    assert!(update_at(&index, &target, true, |p| p.check_baseline(Some("edit-1"))).is_err());
    let projects = read_test_projects(&index);
    assert_eq!(projects[0].name, "new name");
    assert_eq!(projects[0].edits, [plan(2)]);
}

#[test]
fn directory_switch_copies_only_committed_versions_and_rebases_split_tracks() {
    use crate::settings::data::backup::Stage;
    let sample = Sample::new();
    let target = Sample::new();
    let mut store = ProjectStore::default();
    let track = sample
        .0
        .join("RecordingTracks")
        .join("rec-1")
        .join("system.wav");
    fs::create_dir_all(track.parent().unwrap()).unwrap();
    fs::write(&track, b"audio").unwrap();
    let p = store.insert(project(0)).unwrap();
    p.system_track = track.to_string_lossy().into_owned();
    p.session_id = "rec-1".into();
    p.push_edit(plan(1));
    write_store(&sample.index(), &store).unwrap();
    let orphan = sample.0.join(store::EDITS).join("not-committed.json");
    fs::write(&orphan, b"stale").unwrap();
    let mut stage = Stage::new(target.0.clone(), false).unwrap();
    relocate::copy_library(&sample.0, &mut stage).unwrap();
    stage.commit();
    let copied = read_test_projects(&target.index());
    assert_eq!(copied[0].edits, [plan(1)]);
    assert_eq!(copied[0].session_id, "rec-1");
    assert!(Path::new(&copied[0].system_track).starts_with(&target.0));
    assert_eq!(fs::read(&copied[0].system_track).unwrap(), b"audio");
    assert_eq!(fs::read(&track).unwrap(), b"audio");
    assert_eq!(
        fs::read_dir(target.0.join(store::EDITS)).unwrap().count(),
        1
    );
    assert!(orphan.exists());
    let bad = Sample::new();
    fs::remove_file(history(
        &sample.index(),
        &read_store(&sample.index()).unwrap().projects[0],
    ))
    .unwrap();
    {
        let mut stage = Stage::new(bad.0.clone(), false).unwrap();
        assert!(relocate::copy_library(&sample.0, &mut stage).is_err());
    }
    assert_eq!(fs::read_dir(&bad.0).unwrap().count(), 0);
}

#[test]
fn rollback_splits_large_libraries_at_project_boundaries() {
    let sample = Sample::new();
    let index = sample.index();
    let mut store = ProjectStore::default();
    for n in 0..2 {
        let p = store.insert(project(n)).unwrap();
        let mut large = edit(n);
        large.data = "A".repeat(STORE_MAX_BYTES / 2);
        p.push_edit(large);
        p.push_edit(plan(n + 1));
    }
    write_store(&index, &store).unwrap();
    let out = archive::export_at(&index).unwrap();
    for (i, file) in [STORE_FILE, "recording-projects-0002.json"]
        .into_iter()
        .enumerate()
    {
        let path = out.join(file);
        assert!(fs::metadata(&path).unwrap().len() <= STORE_MAX_BYTES as u64);
        let mut old = read_store(&path).unwrap();
        assert!(!old.capacity(false).split);
        assert_eq!(old.projects.len(), 1);
        let p = old.projects.remove(0);
        assert_eq!(p.edits, store.projects[i].edits);
        assert!(latest_edit_plan(&p).unwrap().mute);
    }
    assert_eq!(read_store(&index).unwrap().projects.len(), 2);
}

#[test]
fn failed_discovery_keeps_the_original_library_visible_and_retryable() {
    let root = Sample::new();
    let index = root.index();
    let mut old = ProjectStore::default();
    let mut item = project(1);
    item.push_edit(plan(1));
    old.projects.push(item);
    let original = serde_json::to_vec(&old).unwrap();
    fs::write(&index, &original).unwrap();
    let candidates = || vec![(root.0.join("discovered.mp4"), SystemTime::now())];

    // The edit directory cannot be created. Never show an uncommitted row.
    let obstacle = root.0.join(store::EDITS);
    fs::write(&obstacle, b"keep").unwrap();
    let (rows, capacity) = discover_projects(&index, candidates(), 0).unwrap();
    assert!(capacity.discovery_failed && !capacity.split && !capacity.full);
    assert_eq!(capacity.count, 1);
    assert_eq!(rows.projects[0].edits, [plan(1)]);
    assert_eq!(fs::read(&index).unwrap(), original);
    assert_eq!(fs::read(&obstacle).unwrap(), b"keep");

    fs::remove_file(obstacle).unwrap();
    for _ in 0..2 {
        let (mut rows, capacity) = discover_projects(&index, candidates(), 0).unwrap();
        assert!(!capacity.discovery_failed && capacity.split);
        assert_eq!(capacity.count, 2);
        rows.projects[0].hydrate(&index).unwrap();
        assert_eq!(rows.projects[0].edits, [plan(1)]);
        assert_eq!(rows.projects[1].status, "legacy");
    }
}

#[test]
fn existing_oversize_count_remains_readable_and_can_be_reduced() {
    let sample = Sample::new();
    let index = sample.index();
    let mut old = ProjectStore::default();
    old.projects.extend((0..1001).map(project));
    old.projects[0].removed = true;
    fs::write(&index, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut store = read_store(&index).unwrap();
    assert_eq!(store.capacity(false).count, 1001);
    assert!(store.insert(project(1001)).is_err());
    archive::archive_at(&index, &store.projects[0].target()).unwrap();
    assert_eq!(read_store(&index).unwrap().projects.len(), 1000);
}
