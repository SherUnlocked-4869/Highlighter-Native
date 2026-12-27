//! Interleave stale UI drafts and reminder writes at the real file commit
//! boundary using encrypted synthetic boards, isolated from active settings.
use super::*;
use crate::todo::{Filter, Repeat};

fn seed() -> (Sample, Board, u64, u64) {
    let sample = Sample::new();
    let commit = write_at(&sample.0, |b| {
        let one = Task {
            title: "First".into(),
            remind: Some(100),
            due: Some(200),
            repeat: Some(Repeat::Daily),
            ..Task::default()
        };
        let a = b.add(one.clone())?;
        let z = b.add(Task {
            title: "Second".into(),
            repeat: None,
            ..one
        })?;
        Ok((a, z))
    })
    .unwrap();
    (sample, commit.after, commit.value.0, commit.value.1)
}

fn claim(s: &Sample, id: u64) -> Board {
    write_at(&s.0, |b| {
        let task = b.get_mut(id).unwrap();
        task.notified = task.remind;
        Ok(())
    })
    .unwrap()
    .after
}

fn edit(s: &Sample, base: &Board, changed: &Board) -> Commit<()> {
    let committed = write_at(&s.0, |b| apply(b, Some(base), changed)).unwrap();
    assert_eq!(load_at(&s.0).unwrap(), committed.after);
    committed
}

fn undo(s: &Sample, commit: &Commit<()>) -> Board {
    let mut revert = commit.after.clone();
    revert.undo_from(&commit.before);
    edit(s, &commit.after, &revert).after
}

#[test]
fn reviewed_availability_waits_until_the_exact_minute_after_reload_and_undo() {
    let (s, base, _, _) = seed();
    let mut draft = base.clone();
    let row = Task {
        id: 1,
        title: "检查演示服务".into(),
        start: Some(2160),
        ..Default::default()
    };
    let id = draft.import_drafts(&[row], &Task::default()).unwrap()[0];
    let commit = edit(&s, &base, &draft);
    let saved = load_at(&s.0).unwrap();
    let task = saved.get(id).unwrap();
    assert_eq!(task.start, Some(2160));
    assert!(task.due.is_none() && task.remind.is_none() && task.alarms.is_empty());
    assert!(!saved.ready(id, 2159));
    assert!(saved.ready(id, 2160));
    assert_eq!(undo(&s, &commit).tasks, base.tasks);
}

#[test]
fn reviewed_file_batch_reloads_unlocks_and_undo_preserves_prior_edges() {
    let (s, initial, a, z) = seed();
    let mut linked = initial.clone();
    linked.link(z, a).unwrap();
    let base = edit(&s, &initial, &linked).after;
    let path = s.0.join("synthetic.csv");
    fs::write(
        &path,
        "标题,备注,截止时间\r\n整理报价,\"分列税费,保留\"\"含税价\"\"\r\n核对数量\",2030-05-15 12:00\r\n发给采购,等报价确认,\r\n",
    )
    .unwrap();
    let mut drafts: Vec<_> = crate::todo::import_file::read(&path)
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.task)
        .collect();
    fs::remove_file(&path).unwrap();
    // The temporary IDs happen to overlap the existing graph.
    assert_eq!([drafts[0].id, drafts[1].id], [a, z]);
    drafts[1].deps.push(a);
    let mut incoming = base.clone();
    let ids = incoming.import_drafts(&drafts, &Task::default()).unwrap();
    let commit = edit(&s, &base, &incoming);
    let mut saved = load_at(&s.0).unwrap();
    assert_eq!(saved.revision, base.revision + 1);
    assert_eq!(
        saved.get(ids[0]).unwrap().notes,
        "分列税费,保留\"含税价\"\n核对数量"
    );
    assert_eq!(saved.get(ids[1]).unwrap().deps, [ids[0]]);
    assert_eq!(saved.get(z).unwrap().deps, [a]);
    assert!(!saved.ready(ids[1], 1));
    assert_eq!(saved.complete(ids[0], 1).unwrap(), [ids[1]]);
    assert!(saved.ready(ids[1], 1));
    assert!(!saved.ready(z, 1));
    // A duplicate submission from the old snapshot must not append again.
    assert_eq!(
        write_at(&s.0, |b| apply(b, Some(&base), &incoming)).unwrap_err(),
        CONFLICT
    );
    assert_eq!(load_at(&s.0).unwrap(), commit.after);
    let reverted = undo(&s, &commit);
    assert_eq!(reverted.tasks, base.tasks);
    assert!(reverted.high_water >= ids[1]);
}

#[test]
fn content_comparison_ignores_receipts_but_never_user_edits_or_order() {
    let (_, b, a, z) = seed();
    let mut delivered = b.clone();
    delivered.revision += 1;
    delivered.get_mut(a).unwrap().notified = Some(100);
    assert!(b.same_content(&delivered) && delivered.same_content(&b));
    assert!(b.get(a).unwrap().same_content(delivered.get(a).unwrap()));
    let check = |f: &dyn Fn(&mut Board)| {
        let mut other = delivered.clone();
        f(&mut other);
        assert!(!b.same_content(&other));
    };
    check(&|b| b.tasks.swap(0, 1));
    check(&|b| b.tasks[0].notes = "edited".into());
    check(&|b| b.get_mut(a).unwrap().remind = Some(101));
    check(&|b| b.get_mut(a).unwrap().due = Some(201));
    check(&|b| b.get_mut(a).unwrap().done = Some(200));
    check(&|b| b.get_mut(z).unwrap().deps.push(a));
    check(&|b| b.trash(z, 200, true).unwrap());
    check(&|b| {
        b.add_list("New", 1).unwrap();
    });
    check(&|b| {
        b.make_template("New", &[a]).unwrap();
    });
    check(&|b| {
        b.filters.push(Filter {
            name: "Saved".into(),
            ..Filter::default()
        })
    });
    check(&|b| b.hide_title = !b.hide_title);
    check(&|b| b.high_water += 1);
}

#[test]
fn stale_edit_merges_receipts_noop_is_stable_and_real_changes_conflict() {
    let (s, base, a, z) = seed();
    let mut draft = base.clone();
    draft.get_mut(a).unwrap().star = true;
    let delivered = claim(&s, a);
    // A revision without a corresponding base cannot establish compatibility.
    assert_eq!(
        write_at(&s.0, |b| apply(b, None, &draft)).unwrap_err(),
        CONFLICT
    );
    let commit = edit(&s, &base, &draft);
    assert_eq!(commit.before, delivered);
    assert_eq!(commit.after.revision, delivered.revision + 1);
    assert!(commit.after.get(a).unwrap().star);
    assert_eq!(commit.after.due_reminders(100), vec![z]);
    let mut stale = commit.after.clone();
    stale.get_mut(a).unwrap().notified = None;
    let noop = write_at(&s.0, |b| apply(b, None, &stale)).unwrap();
    assert_eq!(noop.after, commit.after);
    let mut actual = commit.after.clone();
    actual.get_mut(z).unwrap().notes = "OTHER WINDOW".into();
    let saved = edit(&s, &commit.after, &actual);
    assert_eq!(
        write_at(&s.0, |b| apply(b, Some(&commit.after), &stale)).unwrap_err(),
        CONFLICT
    );
    assert_eq!(load_at(&s.0).unwrap(), saved.after);
}

#[test]
fn same_deadline_different_reminders_and_receipts_crossing_undo_stay_distinct() {
    let (s, base, a, z) = seed();
    let mut draft = base.clone();
    draft.get_mut(a).unwrap().remind = Some(130);
    claim(&s, a);
    let changed = edit(&s, &base, &draft);
    assert_eq!(changed.before.get(a).unwrap().notified, Some(100));
    assert_eq!(changed.after.get(a).unwrap().notified, None);
    assert_eq!(changed.after.due_reminders(130), vec![z, a]);
    // An unrelated receipt arrives after the undo button was shown.
    claim(&s, z);
    let restored = undo(&s, &changed);
    assert_eq!(restored.get(a).unwrap().remind, Some(100));
    assert!(restored.due_reminders(130).is_empty());
    assert!(restored.same_content(&base));
}

#[test]
fn trash_restore_erase_and_undo_keep_receipts_for_the_right_identity() {
    let (s, base, a, z) = seed();
    let mut trash = base.clone();
    trash.trash(a, 110, true).unwrap();
    claim(&s, a);
    let removed = edit(&s, &base, &trash);
    assert_eq!(undo(&s, &removed).due_reminders(110), vec![z]);

    let current = load_at(&s.0).unwrap();
    let mut trash = current.clone();
    trash.trash(z, 111, true).unwrap();
    let trashed = edit(&s, &current, &trash).after;
    let mut restore = trashed.clone();
    restore.restore(z).unwrap();
    let restored = edit(&s, &trashed, &restore);
    claim(&s, z);
    let back_in_trash = undo(&s, &restored);
    assert!(back_in_trash.get(z).unwrap().trash.is_some());
    assert_eq!(back_in_trash.get(z).unwrap().notified, Some(100));
    let mut erase = back_in_trash.clone();
    erase.erase(z).unwrap();
    let erased = edit(&s, &back_in_trash, &erase);
    let mut untrashed = undo(&s, &erased);
    untrashed.restore(z).unwrap();
    assert!(untrashed.due_reminders(120).is_empty());
}

#[test]
fn completion_and_undo_of_repeat_keep_original_receipt_off_new_occurrence() {
    let (s, base, a, z) = seed();
    let mut done = base.clone();
    done.complete(a, 150).unwrap();
    let generated = done.tasks[0].id;
    claim(&s, a);
    let completed = edit(&s, &base, &done);
    assert_eq!(completed.after.get(a).unwrap().notified, Some(100));
    assert_eq!(completed.after.get(generated).unwrap().notified, None);
    assert_eq!(completed.after.due_reminders(1540), vec![z, generated]);
    let mut restored = undo(&s, &completed);
    assert_eq!(restored.due_reminders(150), vec![z]);
    restored.complete(a, 150).unwrap();
    assert_ne!(restored.tasks[0].id, generated);
    assert_eq!(restored.tasks[0].notified, None);
}

#[test]
fn v1_tasks_without_snooze_data_round_trip_and_preserve_the_original_alarm() {
    let (s, base, a, z) = seed();
    let path = s.0.join(FOLDER).join(FILE);
    let original = Blob::transform(&fs::read(&path).unwrap(), false).unwrap();
    let json: serde_json::Value = serde_json::from_slice(original.data()).unwrap();
    assert_eq!(json["version"], 1);
    for row in json["board"]["tasks"].as_array().unwrap() {
        assert!(row.get("snoozed_from").is_none());
    }
    let mut draft = load_at(&s.0).unwrap();
    assert_eq!(base, draft);
    draft.get_mut(a).unwrap().snooze(100);
    draft.get_mut(z).unwrap().snooze(101);
    // The original notification was delivered while the UI was saving.
    claim(&s, a);
    let saved = edit(&s, &base, &draft);
    let sealed = fs::read(&path).unwrap();
    assert_eq!(verify_sealed(&sealed).unwrap().tasks, 2);
    let mut reloaded = decode(&sealed).unwrap();
    assert_eq!(reloaded.get(a).unwrap().snoozed_from, Some(100));
    assert_eq!(reloaded.get(z).unwrap().snoozed_from, Some(100));
    assert_eq!(reloaded.due_reminders(110), [a]);
    reloaded.get_mut(a).unwrap().snooze(110);
    let delayed = edit(&s, &saved.after, &reloaded);
    let mut finished = load_at(&s.0).unwrap();
    assert_eq!(finished.due_reminders(119), [z]);
    assert_eq!(finished.due_reminders(120), [z, a]);
    finished.complete(a, 121).unwrap();
    let completed = edit(&s, &delayed.after, &finished);
    assert_eq!(completed.after.tasks[0].remind, Some(1540));
    assert_eq!(completed.after.tasks[0].snoozed_from, None);
}

#[test]
fn malformed_snoozes_fail_live_and_backup_validation_without_overwriting_the_file() {
    let (s, base, _, _) = seed();
    let path = s.0.join(FOLDER).join(FILE);
    for (field, bad) in [
        ("snoozed_from", serde_json::json!("90")),
        ("snoozed_from", serde_json::json!(i64::MIN)),
        ("snoozed_from", serde_json::json!(100)),
        ("snoozed_from", serde_json::json!(95)),
        ("snoozed_from", serde_json::json!(110)),
        ("remind", serde_json::Value::Null),
        ("notified", serde_json::json!(90)),
        ("unknown_snooze_flag", serde_json::json!(true)),
    ] {
        let mut value = serde_json::to_value(Document {
            version: VERSION,
            board: &base,
        })
        .unwrap();
        let row = &mut value["board"]["tasks"][0];
        row["snoozed_from"] = serde_json::json!(90);
        row[field] = bad;
        let bytes = Blob::transform(&serde_json::to_vec(&value).unwrap(), true).unwrap();
        fs::write(&path, bytes.data()).unwrap();
        assert!(load_at(&s.0).is_err());
        assert!(verify_sealed(bytes.data()).is_err());
        assert!(write_at(&s.0, |_| Ok(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes.data());
    }
}

#[test]
fn shutdown_after_a_busy_writer_commits_once_to_the_original_version() {
    let (s, base, a, z) = seed();
    let (_, publication) = load_versioned(&s.0).unwrap();
    let publication = publication.unwrap();
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(s.0.join(FOLDER).join(WRITER))
        .unwrap();
    assert!(
        publication
            .finish_at(&s.0, |_| panic!("writer is busy"))
            .is_err()
    );
    assert_eq!(load_at(&s.0).unwrap(), base);
    drop(busy);
    publication
        .finish_at(&s.0, |b| {
            let t = b.get_mut(a).unwrap();
            t.notified = t.remind;
        })
        .unwrap();
    let saved = load_at(&s.0).unwrap();
    assert_eq!(saved.revision, base.revision + 1);
    assert_eq!(saved.due_reminders(100), [z]);
    assert!(
        publication
            .finish_at(&s.0, |_| panic!("already replaced"))
            .is_err()
    );
    assert_eq!(load_at(&s.0).unwrap(), saved);
}

#[test]
fn shutdown_never_redirects_receipts_to_a_restored_moved_or_missing_library() {
    let (source, _, _, _) = seed();
    let (other, other_board, _, _) = seed();
    let (_, publication) = load_versioned(&source.0).unwrap();
    let publication = publication.unwrap();
    let refuse = |root: &Path| {
        assert!(
            publication
                .finish_at(root, |_| panic!("wrong library"))
                .is_err()
        );
    };
    refuse(&other.0);
    assert_eq!(load_at(&other.0).unwrap(), other_board);

    let path = source.0.join(FOLDER).join(FILE);
    let saved = path.with_extension("prior");
    fs::rename(&path, &saved).unwrap();
    refuse(&source.0);
    assert!(!path.exists());
    // A different file may contain identical IDs, times and board revision.
    let replacement = fs::read(other.0.join(FOLDER).join(FILE)).unwrap();
    fs::write(&path, &replacement).unwrap();
    refuse(&source.0);
    assert_eq!(fs::read(&path).unwrap(), replacement);

    let (_, mut changed) = load_versioned(&source.0).unwrap();
    let wrong_version = changed.as_mut().unwrap();
    wrong_version.revision += 1;
    assert!(
        wrong_version
            .finish_at(&source.0, |_| panic!("stale revision"))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), replacement);
}

#[test]
fn multiple_receipts_merge_at_the_encrypted_commit_boundary() {
    use crate::todo::{Alarm, AlarmTime};
    let (s, base, id, _) = seed();
    let mut extra = base.clone();
    extra.get_mut(id).unwrap().alarms = vec![
        Alarm::new(AlarmTime::BeforeDue(90)),
        Alarm::new(AlarmTime::Fixed(175)),
    ];
    let saved = edit(&s, &base, &extra).after;
    write_at(&s.0, |board| {
        board
            .get_mut(id)
            .unwrap()
            .acknowledge(&std::collections::HashSet::from([(id, 110), (id, 175)]));
        Ok(())
    })
    .unwrap();
    let mut stale = saved.clone();
    stale.get_mut(id).unwrap().title = "updated elsewhere".into();
    let written = edit(&s, &saved, &stale);
    let t = written.after.get(id).unwrap();
    assert_eq!(t.pending_reminders().collect::<Vec<_>>(), [100]);
    let current = undo(&s, &written);
    let mut rescheduled = current.clone();
    let mut t = rescheduled.get(id).unwrap().clone();
    t.due = Some(250);
    rescheduled.replace(t).unwrap();
    let moved = edit(&s, &current, &rescheduled);
    let t = moved.after.get(id).unwrap();
    assert_eq!(t.pending_reminders().collect::<Vec<_>>(), [100, 160]);
    assert_eq!(t.alarms[1].delivered(), Some(175));
    assert_eq!(
        undo(&s, &moved)
            .get(id)
            .unwrap()
            .pending_reminders()
            .collect::<Vec<_>>(),
        [100]
    );
}
