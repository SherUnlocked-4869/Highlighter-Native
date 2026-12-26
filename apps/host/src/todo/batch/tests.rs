use super::*;
use crate::todo::{Repeat, Step, parse_time};
use std::time::Instant;

fn task(id: u64) -> Task {
    Task {
        id,
        title: format!("Synthetic {id}"),
        due: Some(230),
        start: Some(100),
        ..Task::default()
    }
}

fn fixture() -> Board {
    let mut b = Board {
        tasks: (1..=7).map(task).collect(),
        ..Board::default()
    };
    b.add_list("Project", 1).unwrap();
    b.get_mut(1).unwrap().done = Some(120);
    let second = b.get_mut(2).unwrap();
    second.repeat = Some(Repeat::Monthly);
    second.month_day = Some(31);
    second.deps = vec![1];
    second.steps.push(Step {
        title: "Checklist".into(),
        done: true,
    });
    second.remind = Some(100);
    second.snooze(105);
    second.notified = second.remind;
    b.get_mut(3).unwrap().repeat = Some(Repeat::Daily);
    b.get_mut(4).unwrap().previous = Some(3);
    b.get_mut(4).unwrap().repeat = Some(Repeat::Weekly);
    b.get_mut(5).unwrap().repeat = Some(Repeat::After(3));
    b.get_mut(6).unwrap().deps = vec![2];
    b.get_mut(7).unwrap().trash = Some(140);
    b.validate().unwrap();
    b
}

#[test]
fn bulk_matches_individual_commands_including_generated_order_and_receipts() {
    let original = fixture();
    let ids = [5, 3, 4, 2];
    let at = 150;
    for action in [
        Bulk::Move(original.lists[0].id),
        Bulk::Due(None),
        Bulk::Due(Some(400)),
        Bulk::Plan,
        Bulk::Finish,
    ] {
        let mut expected = original.clone();
        for id in ids {
            if action == Bulk::Finish {
                expected.complete(id, at).unwrap();
            } else {
                let mut t = expected.get(id).unwrap().clone();
                match action {
                    Bulk::Move(id) => t.list = id,
                    Bulk::Due(d) => t.due = d,
                    Bulk::Plan => t.plan = Some(day(at)),
                    Bulk::Finish => unreachable!(),
                }
                expected.replace(t).unwrap();
            }
        }
        let mut actual = original.clone();
        let message = actual.batch(&ids, action, at).unwrap();
        assert!(message.ends_with(" 4 项"));
        assert_eq!(actual, expected, "{action:?}");
        if action == Bulk::Finish {
            assert_eq!(actual.tasks.len(), original.tasks.len() + 3);
            assert!(actual.ready(6, at));
            assert_eq!(actual.get(2).unwrap().notified, Some(115));
        }
        actual.undo_from(&original);
        assert!(actual.high_water >= expected.high_water);
        assert_eq!(actual.tasks, original.tasks);
    }
}

#[test]
fn blocked_selected_prerequisites_and_invalid_edits_always_leave_all_fields_intact() {
    let mut b = fixture();
    b.get_mut(5).unwrap().start = Some(180);
    let before = b.clone();
    for (ids, op) in [
        (vec![], Bulk::Finish),
        (vec![2, 6], Bulk::Finish),
        (vec![6, 2], Bulk::Finish),
        (vec![2, 5], Bulk::Finish),
        (vec![2, 2], Bulk::Plan),
        (vec![2, 1], Bulk::Move(0)),
        (vec![2, 7], Bulk::Finish),
        (vec![2, 9], Bulk::Plan),
        (vec![2, 5], Bulk::Due(Some(140))),
        (vec![2, 5], Bulk::Move(99)),
    ] {
        assert!(b.batch(&ids, op, 150).is_err(), "{ids:?} {op:?}");
        assert_eq!(b, before);
    }
    for op in [Bulk::Plan, Bulk::Finish] {
        assert!(b.batch(&[2], op, i64::MIN).is_err());
        assert_eq!(b, before);
    }
}

#[test]
fn late_failure_to_generate_a_successor_never_commits_earlier_items() {
    let mut b = fixture();
    b.get_mut(4).unwrap().due = parse_time("9999-12-31", true).unwrap();
    let before = b.clone();
    assert!(b.batch(&[2, 4], Bulk::Finish, 150).is_err());
    assert_eq!(b, before);
    b.get_mut(4).unwrap().due = Some(200);
    b.high_water = u64::MAX - 1;
    let before = b.clone();
    assert!(b.batch(&[2, 4], Bulk::Finish, 150).is_err());
    assert_eq!(b, before);
}

#[test]
fn large_batches_allow_more_than_the_import_limit_and_validate_once_per_action() {
    const N: u64 = 10_000;
    let mut tasks = Vec::with_capacity(N as usize + 1);
    tasks.push(Task {
        done: Some(105),
        ..task(1)
    });
    for id in 2..=N + 1 {
        let mut item = task(id);
        item.deps = vec![1];
        item.repeat = (id % 10 == 0).then_some(Repeat::Daily);
        tasks.push(item);
    }
    let mut b = Board {
        tasks,
        ..Board::default()
    };
    let project = b.add_list("Project", 3).unwrap();
    let ids = (2..=N + 1).rev().collect::<Vec<_>>();
    for op in [
        Bulk::Move(project),
        Bulk::Plan,
        Bulk::Due(Some(250)),
        Bulk::Finish,
    ] {
        let start = Instant::now();
        b.batch(&ids, op, 160).unwrap();
        eprintln!("{op:?}, {N} selected: {:?}", start.elapsed());
    }
    let generated = N as usize / 10;
    assert_eq!(b.tasks.len(), N as usize + 1 + generated);
    assert_eq!(b.high_water, project + generated as u64);
    assert!(
        b.tasks[..generated]
            .iter()
            .all(|t| t.active() && t.previous.is_some())
    );
    assert!(b.tasks[generated + 1..].iter().all(|t| t.done == Some(160)
        && t.list == project
        && t.due == Some(250)
        && t.plan == Some(0)));
    b.validate().unwrap();
}

#[test]
fn a_full_board_can_finish_tasks_without_creating_extra_rows() {
    let mut b = Board {
        tasks: (1..=MAX_TASKS as u64).map(task).collect(),
        high_water: MAX_TASKS as u64,
        ..Board::default()
    };
    b.tasks[0].repeat = Some(Repeat::Daily);
    assert!(b.batch(&[2, 1], Bulk::Finish, 150).is_err());
    assert!(b.tasks.iter().all(Task::active));
    b.tasks[0].repeat = None;
    let ids = (1..=MAX_TASKS as u64).collect::<Vec<_>>();
    let start = Instant::now();
    b.batch(&ids, Bulk::Finish, 150).unwrap();
    eprintln!("Finish, {MAX_TASKS} selected: {:?}", start.elapsed());
    assert_eq!(b.tasks.len(), MAX_TASKS);
    assert!(b.tasks.iter().all(|t| t.done == Some(150)));
}
