use super::*;
use crate::todo::parse_time;

fn at(value: &str) -> i64 {
    parse_time(value, false).unwrap().unwrap()
}

fn example(due: Option<i64>, remind: Option<i64>) -> Board {
    let mut board = Board::default();
    board.tasks.push(Task {
        id: 1,
        title: "Synthetic".to_owned(),
        due,
        remind,
        notified: remind,
        ..Task::default()
    });
    board
}

fn compare(board: &Board, id: u64, rule: Repeat, minute: i64) -> Board {
    let original = board.clone();
    let preview = board
        .preview_repeat(id, Some(rule), minute)
        .unwrap()
        .unwrap();
    assert_eq!(board, &original);
    assert!(!preview.existing);
    let mut real = original;
    real.set_repeat(id, Some(rule)).unwrap();
    real.complete(id, minute).unwrap();
    assert_eq!(real.tasks[0], preview.task);
    real
}

#[test]
fn leap_month_preview_matches_completion_and_keeps_the_preferred_day() {
    let start = at("2032-01-31 14:00");
    let first = example(Some(start), Some(start - 15));
    let second = compare(&first, 1, Repeat::Monthly, start);
    let feb = at("2032-02-29 14:00");
    assert_eq!(second.tasks[0].due, Some(feb));
    assert_eq!(second.tasks[0].pending_reminders().min(), Some(feb - 15));
    let third = compare(&second, second.tasks[0].id, Repeat::Monthly, feb);
    assert_eq!(third.tasks[0].due, Some(at("2032-03-31 14:00")));
    assert_eq!(first.get(1).unwrap().notified, Some(start - 15));
}

#[test]
fn early_completion_weekend_plans_and_reminder_only_results_match_real_tasks() {
    let fri = at("2026-12-25 13:20");
    let early = compare(
        &example(Some(fri + 2 * DAY), None),
        1,
        Repeat::After(3),
        fri,
    );
    assert_eq!(early.tasks[0].due, Some(fri + 3 * DAY));
    let weekday = compare(&example(Some(fri), None), 1, Repeat::Weekdays, fri);
    assert_eq!(weekday.tasks[0].due, Some(at("2026-12-28 13:20")));
    let reminder = compare(&example(None, Some(fri)), 1, Repeat::Daily, fri);
    assert_eq!(reminder.tasks[0].start, Some(fri + DAY));
    assert_eq!(reminder.tasks[0].due, None);
    assert_eq!(reminder.tasks[0].pending_reminders().min(), Some(fri + DAY));
    let mut plan = example(None, None);
    plan.tasks[0].plan = Some(day(fri));
    let weekly = compare(&plan, 1, Repeat::Weekly, fri);
    assert_eq!(weekly.tasks[0].plan, Some(day(fri) + 7));
    assert_eq!(weekly.tasks[0].due, None);
}

#[test]
fn stopping_or_reopening_shows_the_actual_child_even_if_removed() {
    let now = at("2032-08-03 18:30");
    let base = example(Some(now), None);
    assert!(base.preview_repeat(1, None, now).unwrap().is_none());
    let mut board = compare(&base, 1, Repeat::Daily, now);
    board.tasks[0].due = Some(now + 5 * DAY);
    board.reopen(1).unwrap();
    for trash in [None, Some(now)] {
        board.tasks[0].trash = trash;
        let original = board.clone();
        for rule in [None, Some(Repeat::Monthly)] {
            let result = board.preview_repeat(1, rule, now).unwrap().unwrap();
            assert!(result.existing);
            assert_eq!(result.task, board.tasks[0]);
            assert_eq!(original, board);
        }
    }
}

#[test]
fn waiting_overflow_and_bad_intervals_have_no_side_effects() {
    let end = at("9999-12-31 12:00");
    let mut board = example(Some(end), None);
    let original = board.clone();
    assert!(board.preview_repeat(1, Some(Repeat::Daily), end).is_err());
    assert!(
        board
            .preview_repeat(1, Some(Repeat::After(0)), end)
            .is_err()
    );
    assert_eq!(board, original);
    board.tasks[0].start = Some(end);
    assert!(
        board
            .preview_repeat(1, Some(Repeat::Weekly), end - DAY)
            .is_err()
    );
    board.tasks.push(Task {
        id: 2,
        title: "Blocked".into(),
        deps: vec![1],
        ..Task::default()
    });
    assert_eq!(
        board
            .preview_repeat(2, Some(Repeat::Daily), end - DAY)
            .err(),
        board.complete(2, end - DAY).err()
    );
}
