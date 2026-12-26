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
