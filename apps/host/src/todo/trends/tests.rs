use super::*;
use crate::todo::{List, Repeat, Task, clock::DAY, parse_time};

fn minute(time: &str) -> i64 {
    parse_time(time, false).unwrap().unwrap()
}

fn date(time: &str) -> i64 {
    day(minute(time))
}

fn task(id: u64, created: Option<i64>, done: Option<i64>) -> Task {
    Task {
        id,
        title: format!("Task {id}"),
        created,
        done,
        ..Task::default()
    }
}

#[test]
fn daily_snapshot_counts_instances_reopens_and_undo() {
    let from = date("2030-05-14");
    let to = date("2030-05-15");
    let noon = minute("2030-05-15 12:00");
    let at = minute("2030-05-15 18:00");
    let mut board = Board {
        tasks: vec![
            Task {
                due: Some(noon),
                ..task(1, Some(from * DAY), None)
            },
            Task {
                due: Some(noon),
                ..task(2, None, None)
            },
            Task {
                due: Some(noon),
                repeat: Some(Repeat::Daily),
                ..task(3, Some((from - 1) * DAY), None)
            },
            task(5, Some(noon), None),
            Task {
                due: Some(minute("2030-05-12")),
                ..task(6, Some(minute("2030-05-11")), None)
            },
        ],
        high_water: 6,
        ..Board::default()
    };
    board.complete(1, noon + 1).unwrap();
    board.complete(2, noon).unwrap();
    board.trash(5, at, false).unwrap();
    let before = board.clone();
    board.skip(3, noon + 2).unwrap();
    assert_eq!(board.get(7).unwrap().previous, Some(3));
    let report_ids = board.review_ids(from, to, at, None);
    assert!(report_ids.contains(&6));
    let csv = board.export_at(&report_ids, true, at);
    let md = board.review(from, to, at);
    let result = board.trends(from, to, Some(0));
    assert_eq!(result.unit, Unit::Day);
    assert_eq!(
        result.buckets,
        [
            Bucket {
                from,
                to: from,
                created: vec![1],
                ..Bucket::default()
            },
            Bucket {
                from: to,
                to,
                created: vec![7],
                completed: vec![1, 2],
                late: vec![1],
                skipped: vec![3],
            },
        ]
    );
    assert_eq!(board.review_ids(from, to, at, None), report_ids);
    assert_eq!(board.export_at(&report_ids, true, at), csv);
    assert_eq!(board.review(from, to, at), md);

    board.reopen(1).unwrap();
    let reopened = board.trends(from, to, None);
    assert_eq!(reopened.buckets[1].completed, [2]);
    assert!(reopened.buckets[1].late.is_empty());
    board.reopen(3).unwrap();
    let reopened = board.trends(from, to, None);
    assert!(reopened.buckets[1].created.is_empty());
    assert!(reopened.buckets[1].skipped.is_empty());
    board.undo_from(&before);
    assert_eq!(board.trends(from, to, None), before.trends(from, to, None));
    board.complete(3, noon + 2).unwrap();
    let repeated = board.trends(to, to, None);
    assert_eq!(repeated.buckets[0].created, [8]);
    assert_eq!(repeated.buckets[0].completed, [1, 2, 3]);
    assert_eq!(repeated.buckets[0].late, [1, 3]);
    board.undo_from(&before);
    let undone = board.trends(to, to, None);
    assert!(undone.buckets[0].created.is_empty());
    assert_eq!(undone.buckets[0].completed, [1, 2]);
}

#[test]
fn wall_clock_edges_include_both_local_days_and_allow_empty_days() {
    let board = Board {
        tasks: vec![
            task(1, Some(-DAY - 1), Some(-DAY)),
            task(2, Some(-1), Some(0)),
            task(3, Some(1), Some(DAY - 1)),
            task(4, Some(DAY - 1), Some(DAY)),
            task(5, Some(DAY), None),
        ],
        ..Board::default()
    };
    let range = board.trends(-1, 0, None);
    assert_eq!(range.buckets[0].created, [2]);
    assert_eq!(range.buckets[0].completed, [1]);
    assert_eq!(range.buckets[1].created, [3, 4]);
    assert_eq!(range.buckets[1].completed, [2, 3]);
    assert!(range.buckets.iter().all(|b| b.late.is_empty()));
    let empty = board.trends(2, 2, None);
    assert_eq!(
        empty.buckets,
        [Bucket {
            from: 2,
            to: 2,
            ..Bucket::default()
        }]
    );
}

#[test]
fn scoped_events_follow_current_list_even_if_the_report_omits_creation() {
    let mut board = Board {
        tasks: vec![
            task(1, Some(0), None),
            Task {
                list: 9,
                deps: vec![1],
                ..task(2, Some(1), None)
            },
        ],
        lists: vec![List {
            id: 9,
            created: None,
            name: "Project".into(),
            color: 0,
        }],
        ..Board::default()
    };
    let expected = board.trends(0, 0, Some(9));
    assert_eq!(expected.buckets[0].created, [2]);
    assert_eq!(board.review_ids(0, 0, 10, Some(9)), [2]);
    board.complete(1, 3).unwrap();
    assert!(board.review_ids(0, 0, 10, Some(9)).is_empty());
    assert_eq!(board.trends(0, 0, Some(9)), expected);
    board.complete(2, 6).unwrap();
    assert_eq!(board.trends(0, 0, Some(9)).buckets[0].completed, [2]);
    let mut moved = board.get(2).unwrap().clone();
    moved.list = 0;
    board.replace(moved).unwrap();
    assert_eq!(board.trends(0, 0, Some(9)).buckets, [Bucket::default()]);
    let inbox = board.trends(0, 0, Some(0));
    assert_eq!(inbox.buckets[0].created, [1, 2]);
    assert_eq!(inbox.buckets[0].completed, [1, 2]);
}

#[test]
fn calendar_periods_clip_partial_edges_and_include_leap_day() {
    let from = date("2023-11-30");
    let end = date("2024-03-01");
    let board = Board {
        tasks: vec![
            task(1, Some(from * DAY - 1), Some(minute("2024-02-29 23:59"))),
            task(2, Some(end * DAY), Some((end + 1) * DAY)),
        ],
        ..Board::default()
    };
    assert_eq!(board.trends(from, end - 1, None).unit, Unit::Day);
    let monthly = board.trends(from, end, None);
    assert_eq!(monthly.unit, Unit::Month);
    assert_eq!(monthly.buckets.len(), 5);
    assert_eq!(
        monthly.buckets[0],
        Bucket {
            from,
            to: from,
            ..Bucket::default()
        }
    );
    assert_eq!(monthly.buckets[3].from, date("2024-02-01"));
    assert_eq!(monthly.buckets[3].to, date("2024-02-29"));
    assert_eq!(monthly.buckets[3].completed, [1]);
    assert_eq!(
        monthly.buckets[4],
        Bucket {
            from: end,
            to: end,
            created: vec![2],
            ..Bucket::default()
        }
    );
    let from = date("2014-03-14");
    assert_eq!(board.trends(from, end - 1, None).buckets.len(), 120);
    let yearly = board.trends(from, end, None);
    assert_eq!(yearly.unit, Unit::Year);
    assert_eq!(yearly.buckets.len(), 11);
    assert_eq!(yearly.buckets[0].from, from);
    assert_eq!(yearly.buckets[0].to, date("2014-12-31"));
    assert_eq!(yearly.buckets[10].from, date("2024-01-01"));
    assert_eq!(yearly.buckets[10].to, end);
    assert_eq!(yearly.buckets[10].created, [2]);
    assert_eq!(yearly.buckets[10].completed, [1]);
}

#[test]
fn extreme_bounds_are_safe_even_on_a_full_board() {
    let first = *DAYS.start();
    let last = *DAYS.end();
    let board = Board {
        tasks: (1..=50_000)
            .map(|id| {
                let start = (id as i64 % 92) * DAY;
                Task {
                    due: Some(start),
                    skipped: id % 5 == 0,
                    repeat: (id % 5 == 0).then_some(Repeat::Daily),
                    ..task(id, Some(start), Some(start + 1))
                }
            })
            .collect(),
        ..Board::default()
    };
    for (from, to) in [(1, 0), (first - 1, 0), (0, last + 1), (i64::MIN, i64::MAX)] {
        assert!(board.trends(from, to, None).buckets.is_empty());
    }
    let days = board.trends(0, 91, None);
    assert_eq!(days.buckets.len(), 92);
    assert_eq!(
        days.buckets.iter().map(|b| b.created.len()).sum::<usize>(),
        50_000
    );
    for b in days.buckets {
        assert_eq!(b.completed, b.late);
        assert_eq!(b.created.len(), b.completed.len() + b.skipped.len());
        assert!(b.created.iter().all(|id| *id as i64 % 92 == b.from));
    }
    let years = board.trends(first, last, None);
    assert_eq!(years.buckets.len(), 8100);
    assert_eq!(years.buckets[0].from, first);
    assert_eq!(years.buckets.last().unwrap().to, last);
    let epoch = &years.buckets[70];
    assert_eq!(epoch.created.len(), 50_000);
    assert_eq!(epoch.completed.len(), 40_000);
    assert_eq!(epoch.late.len(), 40_000);
    assert_eq!(epoch.skipped.len(), 10_000);
}
