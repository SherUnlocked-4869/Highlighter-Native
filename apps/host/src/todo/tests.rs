use super::*;

fn minute(text: &str) -> i64 {
    parse_time(text, true).unwrap().unwrap()
}
fn task(name: &str) -> Task {
    Task {
        title: name.to_owned(),
        ..Task::default()
    }
}
#[test]
fn creation_is_immutable_and_new_occurrences_are_stamped_at_generation() {
    let mut b = Board::default();
    let list = b.add_list("项目", 1).unwrap();
    let list_created = b.lists[0].created.unwrap();
    b.rename_list(list, "项目二", 3).unwrap();
    assert_eq!(b.lists[0].created, Some(list_created));
    let id = b
        .add(Task {
            created: Some(0),
            list,
            repeat: Some(Repeat::Daily),
            ..task("新任务")
        })
        .unwrap();
    let mut t = b.get(id).unwrap().clone();
    let stamp = t.created.unwrap();
    assert_ne!(stamp, 0);
    t.created = Some(17);
    t.notes = "修改".into();
    b.replace(t).unwrap();
    assert_eq!(b.get(id).unwrap().created, Some(stamp));
    let at = minute("2030-03-12 14:02");
    b.complete(id, at).unwrap();
    assert_eq!(b.tasks[0].previous, Some(id));
    assert_eq!(b.tasks[0].created, Some(at));
    let from = b
        .import(
            "一\n二",
            ImportMode::Split,
            Task {
                created: Some(0),
                ..Task::default()
            },
        )
        .unwrap();
    let first = b.get(from[0]).unwrap().created.unwrap();
    assert_ne!(first, 0);
    assert_eq!(b.get(from[1]).unwrap().created, Some(first));
    let template = b.make_template("复用", &from).unwrap();
    assert!(b.templates[0].tasks.iter().all(|t| t.created.is_none()));
    for key in b.use_template(template).unwrap() {
        assert!(b.get(key).unwrap().created.is_some());
    }
}

#[test]
fn inclusive_ranges_filter_due_and_created_independently_and_keep_old_records_readable() {
    let mut b = Board::default();
    let start = minute("2026-12-31 00:00");
    let end = minute("2027-01-01 23:59");
    let mut ids = Vec::new();
    for (i, (created, due)) in [
        (Some(start), Some(end)),
        (Some(end), Some(start)),
        (None, Some(start)),
        (Some(start), None),
        (Some(end + 1), Some(start)),
        (Some(start), Some(start - 1)),
    ]
    .into_iter()
    .enumerate()
    {
        let id = b
            .add(Task {
                due,
                tags: vec!["日程".into()],
                ..task(&format!("跨年 {i}"))
            })
            .unwrap();
        b.get_mut(id).unwrap().created = created;
        ids.push(id);
    }
    let range = DateRange::between(day(end), day(start));
    let mut f = Filter {
        query: "跨年".into(),
        tag: "日程".into(),
        due_range: Some(range),
        ..Default::default()
    };
    let results = |f: &Filter| {
        let mut hits = b.ids(View::All, Sort::Due, f, start);
        hits.sort();
        hits
    };
    assert_eq!(results(&f), [ids[0], ids[1], ids[2], ids[4]]);
    f.created_range = Some(range);
    assert_eq!(results(&f), ids[..2]);
    f.due_range = None;
    assert_eq!(results(&f), [ids[0], ids[1], ids[3], ids[5]]);
    f.created_range = Some(DateRange::between(day(end), day(end)));
    assert_eq!(results(&f), [ids[1]]);
    f.name = "跨年创建".into();
    b.filters.push(f);
    let old = b.get(ids[2]).unwrap();
    let wire = serde_json::to_string(old).unwrap();
    assert!(!wire.contains("\"created\""));
    let roundtrip: Board = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
    assert_eq!(roundtrip, b);
    roundtrip.validate().unwrap();
    b.filters[0].created_range = Some(DateRange {
        start: day(end),
        end: day(start),
    });
    assert!(b.validate().is_err());
    b.filters[0].created_range = None;
    b.get_mut(ids[0]).unwrap().created = Some(i64::MAX);
    assert!(b.validate().is_err());
}

fn chain(b: &mut Board) -> [u64; 3] {
    b.import(
        "设计\n\n  开发  \r\n验收",
        ImportMode::Chain,
        Task::default(),
    )
    .unwrap()
    .try_into()
    .unwrap()
}

#[test]
fn chain_waiting_deadline_reopen_undo_and_bulk_rollback() {
    let mut b = Board::default();
    let original = b.clone();
    let [a, c, d] = chain(&mut b);
    let at = minute("2026-12-25 09:30");
    b.get_mut(d).unwrap().due = Some(at);
    let filter = Filter::default();
    assert_eq!(b.ids(View::Next, Sort::Manual, &filter, at), vec![a]);
    assert!(b.today(d, at));
    assert!(b.overdue(d, at + 1));
    assert_eq!(b.waiting(d, at), "等待「开发」");
    assert!(b.complete(c, at).is_err());
    assert_eq!(b.complete(a, at).unwrap(), vec![c]);
    let completed = b.clone();
    b.reopen(a).unwrap();
    assert!(!b.ready(c, at));
    b.undo_from(&completed);
    assert!(b.ready(c, at));
    assert_eq!(b.complete(c, at).unwrap(), vec![d]);
    b.reopen(a).unwrap();
    assert_eq!(b.get(c).unwrap().done, Some(at));
    assert!(b.ready(d, at));
    b.undo_from(&original);
    assert!(b.tasks.is_empty());
    assert!(b.add(task("新建")).unwrap() > d);
}

#[test]
fn preconditions_release_only_after_all_sources_and_time() {
    let mut b = Board::default();
    let ids = b
        .import("资料\n图标\n发布\n文档", ImportMode::Split, Task::default())
        .unwrap();
    let (a, p, r, d) = (ids[0], ids[1], ids[2], ids[3]);
    b.link(r, a).unwrap();
    b.link(r, p).unwrap();
    b.link(d, r).unwrap();
    b.get_mut(d).unwrap().start = Some(160);
    assert!(b.link(a, a).is_err());
    assert!(b.link(r, p).is_err());
    assert_eq!(b.cycle(a, d), Some(vec![a, d, r, a]));
    let baseline = b.clone();
    let err = b.link(a, d).unwrap_err();
    assert!(err.contains("资料 → 文档 → 发布 → 资料"));
    assert_eq!(b, baseline);
    assert!(b.complete(p, 100).unwrap().is_empty());
    assert_eq!(b.complete(a, 100).unwrap(), vec![r]);
    assert!(b.complete(r, 100).unwrap().is_empty());
    assert!(!b.ready(d, 159));
    assert!(b.ready(d, 160));
    assert_eq!(b.before(r), vec![a, p]);
    b.unlink(r, a).unwrap();
    assert_eq!(b.before(r), vec![p]);
}

#[test]
fn deletion_protects_children_and_restoring_never_drops_unrelated_predecessors() {
    let mut b = Board::default();
    let [a, c, d] = chain(&mut b);
    let snapshot = b.clone();
    assert!(b.trash(c, 10, false).is_err());
    assert_eq!(b, snapshot);
    assert!(b.erase(a).is_err());
    b.trash(c, 10, true).unwrap();
    assert!(b.ready(d, 10));
    assert!(!b.ready(c, 10));
    assert!(b.link(d, c).is_err());
    assert!(b.complete(c, 10).is_err());
    b.restore(c).unwrap();
    assert_eq!(b.blocked_by(c), vec![a]);
    assert_eq!(b.after(c), Vec::<u64>::new());
    b.undo_from(&snapshot);
    assert_eq!(b.after(c), vec![d]);
    b.trash(d, 15, false).unwrap();
    b.erase(d).unwrap();
    assert!(b.get(d).is_none());
    b.validate().unwrap();
}

#[test]
fn deleting_a_prerequisite_also_protects_dependents_in_the_recycle_bin() {
    let mut b = Board::default();
    let [a, other, child] = chain(&mut b);
    b.unlink(other, a).unwrap();
    b.link(child, a).unwrap();
    b.trash(child, 10, false).unwrap();
    assert!(b.after(a).is_empty());
    assert_eq!(b.deletion_dependents(a), vec![child]);
    let before = b.clone();
    assert!(b.trash(a, 11, false).is_err());
    assert_eq!(b, before);
    b.trash(a, 11, true).unwrap();
    b.validate().unwrap();
    b.restore(child).unwrap();
    assert_eq!(b.before(child), vec![other]);
    b.undo_from(&before);
    b.restore(child).unwrap();
    assert_eq!(b.before(child), vec![other, a]);
    b.validate().unwrap();
}

#[test]
fn deletion_counts_completed_active_and_trashed_tasks_in_board_order() {
    let mut b = Board::default();
    let ids = b
        .import("A\nB\nC\nD", ImportMode::Split, Task::default())
        .unwrap();
    for &id in &ids[1..] {
        b.link(id, ids[0]).unwrap();
    }
    b.complete(ids[0], 10).unwrap();
    b.complete(ids[1], 11).unwrap();
    b.trash(ids[2], 12, false).unwrap();
    assert_eq!(b.after(ids[0]), vec![ids[1], ids[3]]);
    assert_eq!(b.deletion_dependents(ids[0]), ids[1..]);
    b.trash(ids[0], 13, true).unwrap();
    assert!(b.deletion_dependents(ids[0]).is_empty());
    b.validate().unwrap();
}

#[test]
fn old_list_named_uncategorized_does_not_block_loading_or_move_tasks() {
    let mut b = Board::default();
    let list = b.add_list("已有清单", 1).unwrap();
    let task = b
        .add(Task {
            title: "保留旧归属".into(),
            list,
            ..Task::default()
        })
        .unwrap();
    b.lists[0].name = "未分类".into();
    b.validate().unwrap();
    b.rename_list(list, "未分类", 2).unwrap();
    assert_eq!(b.count(View::Inbox, 0), 0);
    assert_eq!(b.get(task).unwrap().list, list);
    b.rename_list(list, "收件箱", 0).unwrap();
    for name in [" 未分类 ", "未分類", "uncategorized"] {
        assert!(b.add_list(name, 2).is_err());
    }
    b.remove_list(list).unwrap();
    assert_eq!(b.count(View::Inbox, 0), 1);
}

#[test]
fn list_edits_order_saved_filters_and_search_survive_move_to_inbox() {
    let mut b = Board::default();
    let l = b.add_list("产品", 2).unwrap();
    assert!(b.add_list(" 产品 ", 2).is_err());
    assert!(b.add_list("未分类", 2).is_err());
    let ids = b
        .import(
            "甲\n乙\n丙",
            ImportMode::Split,
            Task {
                list: l,
                notes: "Screen".into(),
                tags: vec!["工作".into()],
                ..Task::default()
            },
        )
        .unwrap();
    b.rename_list(l, "设计", 1).unwrap();
    b.reorder(ids[2], ids[0], false).unwrap();
    let f = Filter {
        list: Some(l),
        name: "组合".into(),
        tag: "工作".into(),
        query: "sCReen".into(),
        ..Filter::default()
    };
    assert_eq!(
        b.ids(View::All, Sort::Manual, &f, 100),
        vec![ids[2], ids[0], ids[1]]
    );
    b.reorder(ids[2], ids[1], true).unwrap();
    assert_eq!(b.ids(View::All, Sort::Manual, &f, 100), ids);
    b.filters.push(f);
    b.remove_list(l).unwrap();
    assert_eq!(b.filters[0].list, Some(0));
    assert_eq!(b.count(View::Inbox, 100), 3);
    b.validate().unwrap();
}

#[test]
fn import_never_silently_discards_body_or_keeps_other_lines() {
    let mut b = Board::default();
    let mut base = Task {
        source: "截图识字".into(),
        original: "确认的三行文字".into(),
        notes: "补充".into(),
        ..Task::default()
    };
    let ids = b.import(" A\n\nB ", ImportMode::One, base.clone()).unwrap();
    let item = b.get(ids[0]).unwrap();
    assert_eq!(item.title, "A");
    assert_eq!(item.notes, "B\n\n补充");
    assert_eq!(item.original, "A\n\nB");
    let ids = b
        .import("一\n二\n三", ImportMode::Split, base.clone())
        .unwrap();
    assert_eq!(b.get(ids[1]).unwrap().original, "二");
    assert_eq!(b.count(View::Next, 0), 4);
    base.original.clear();
    let body = "字".repeat(TITLE_LIMIT + 1);
    let ids = b.import(&body, ImportMode::One, base.clone()).unwrap();
    let long = b.get(ids[0]).unwrap();
    assert_eq!(long.title.chars().count(), TITLE_LIMIT);
    assert_eq!(long.notes, format!("{body}\n\n补充"));
    assert_eq!(long.original, "");
    let before = b.clone();
    for text in [
        "任务\n".repeat(501),
        "\t\n".into(),
        "A".repeat(32_769),
        "OK\nBAD\0".into(),
    ] {
        assert!(b.import(&text, ImportMode::Chain, base.clone()).is_err());
        assert_eq!(b, before);
    }
}

#[test]
fn new_records_never_inherit_another_occurrences_snooze_or_receipt() {
    let mut b = Board::default();
    let mut draft = Task {
        remind: Some(100),
        ..task("开始")
    };
    draft.snooze(101);
    draft.notified = draft.remind;
    b.add(draft.clone()).unwrap();
    b.import("一\n二", ImportMode::Split, draft).unwrap();
    assert_eq!(b.tasks.len(), 3);
    for task in b.tasks {
        assert_eq!(task.remind, Some(100));
        assert_eq!(task.snoozed_from, None);
        assert_eq!(task.notified, None);
    }
}

#[test]
fn template_detaches_old_times_claims_and_external_dependencies() {
    let mut b = Board::default();
    let [a, c, d] = chain(&mut b);
    let orig = b.get_mut(c).unwrap();
    orig.remind = Some(200);
    orig.source = "选文".into();
    orig.original = "原文".into();
    orig.steps.push(Step {
        title: "第一步".into(),
        done: true,
    });
    b.complete(a, 100).unwrap();
    b.complete(c, 100).unwrap();
    let template = b.make_template("日常", &[d, c]).unwrap();
    let made = b.use_template(template).unwrap();
    let first = b.get(made[1]).unwrap();
    assert!(first.active() && first.deps.is_empty());
    assert!(first.original.is_empty() && first.source.is_empty() && first.remind.is_none());
    assert!(!first.steps[0].done);
    assert_eq!(b.blocked_by(made[0]), vec![made[1]]);
    assert!(b.get(c).unwrap().steps[0].done);
}

#[test]
fn recurring_monthly_maintains_calendar_anchor_and_reopen_does_not_duplicate() {
    let mut b = Board::default();
    let at = minute("2028-01-31 14:00");
    let id = b
        .add(Task {
            repeat: Some(Repeat::Monthly),
            due: Some(at),
            remind: Some(at - 15),
            ..task("月末核对")
        })
        .unwrap();
    b.complete(id, at).unwrap();
    let child = b.tasks[0].id;
    assert_eq!(b.get(child).unwrap().due, Some(minute("2028-02-29 14:00")));
    assert_eq!(
        b.get(child).unwrap().remind,
        Some(minute("2028-02-29 13:45"))
    );
    assert!(!b.ready(child, at));
    b.reopen(id).unwrap();
    assert_eq!(b.tasks.len(), 1);
    b.complete(id, at).unwrap();
    let child = b.tasks[0].id;
    b.get_mut(child).unwrap().title = "用户已修改".into();
    b.reopen(id).unwrap();
    assert_eq!(b.get(child).unwrap().title, "用户已修改");
    b.complete(id, at).unwrap();
    assert_eq!(b.tasks.len(), 2);
    b.skip(child, minute("2028-02-29 12:00")).unwrap();
    assert_eq!(b.tasks[0].due, Some(minute("2028-03-31 14:00")));
    assert!(b.get(child).unwrap().skipped);
    b.tasks[0].repeat = None;
    b.complete(b.tasks[0].id, minute("2028-03-31 14:00"))
        .unwrap();
    assert_eq!(b.tasks.len(), 3);
}

#[test]
fn weekday_gap_fixed_weekly_and_after_completion_are_distinct() {
    let anchor = minute("2026-12-25 10:00"); // Friday
    let at = minute("2027-01-02 12:40"); // Saturday
    for (rule, expected) in [
        (Repeat::Daily, "2027-01-03 10:00"),
        (Repeat::Weekdays, "2027-01-04 10:00"),
        (Repeat::Weekly, "2027-01-08 10:00"),
        (Repeat::After(2), "2027-01-04 12:40"),
    ] {
        let mut b = Board::default();
        let id = b
            .add(Task {
                repeat: Some(rule),
                due: Some(anchor),
                ..task("核对")
            })
            .unwrap();
        b.complete(id, at).unwrap();
        assert_eq!(b.tasks[0].due, Some(minute(expected)));
        assert_eq!(b.tasks.len(), 2);
    }
}

#[test]
fn repeated_reminders_and_plans_do_not_invent_deadlines() {
    let mut b = Board::default();
    let at = minute("2026-12-26 09:30");
    let id = b
        .add(Task {
            repeat: Some(Repeat::Daily),
            remind: Some(at),
            ..task("伸展")
        })
        .unwrap();
    b.complete(id, at).unwrap();
    let next = b.tasks[0].id;
    assert_eq!(b.tasks[0].due, None);
    assert_eq!(b.tasks[0].remind, Some(at + 1440));
    assert!(!b.ready(next, at + 1439));
    assert!(b.ready(next, at + 1440));
    assert!(!b.overdue(next, at + 2880));
    b.complete(next, at + 1440).unwrap();
    assert_eq!(b.tasks[0].remind, Some(at + 2880));
    assert_eq!(b.tasks[0].due, None);
    let plan = b
        .add(Task {
            repeat: Some(Repeat::Weekly),
            plan: Some(day(at)),
            ..task("周报")
        })
        .unwrap();
    b.complete(plan, at).unwrap();
    assert_eq!(b.tasks[0].plan, Some(day(at) + 7));
    assert_eq!(b.tasks[0].due, None);
    assert_eq!(b.tasks[0].remind, None);
}

#[test]
fn skipping_an_upcoming_interval_never_schedules_an_earlier_occurrence() {
    let mut b = Board::default();
    let id = b
        .add(Task {
            repeat: Some(Repeat::After(2)),
            start: Some(5000),
            ..task("检查")
        })
        .unwrap();
    b.skip(id, 1).unwrap();
    assert_eq!(b.tasks[0].start, Some(5000 + 2880));
    assert_eq!(b.tasks[0].due, None);
    b.reopen(id).unwrap();
    assert_eq!(b.tasks.len(), 1);
    b.complete(id, 5100).unwrap();
    assert_eq!(b.tasks[0].start, Some(5100 + 2880));
}

#[test]
fn undo_keeps_claim_of_same_reminder_and_rescheduling_clears_it() {
    let mut b = Board::default();
    let id = b
        .add(Task {
            remind: Some(42),
            ..task("提醒")
        })
        .unwrap();
    let snapshot = b.clone();
    b.get_mut(id).unwrap().notified = Some(42);
    b.get_mut(id).unwrap().star = true;
    b.undo_from(&snapshot);
    assert!(b.due_reminders(60).is_empty());
    let mut changed = b.get(id).unwrap().clone();
    changed.remind = Some(43);
    b.replace(changed).unwrap();
    assert_eq!(b.due_reminders(60), vec![id]);
}

#[test]
fn snoozing_once_or_twice_does_not_move_the_next_calendar_reminder() {
    let at = minute("2028-01-31 09:00");
    for due in [None, Some(at + 60)] {
        let mut b = Board::default();
        let id = b
            .add(Task {
                repeat: Some(Repeat::Monthly),
                remind: Some(at),
                due,
                ..task("月末核对")
            })
            .unwrap();
        for current in [at, at + 10] {
            b.get_mut(id).unwrap().notified = Some(current);
            let mut edit = b.get(id).unwrap().clone();
            edit.snooze(current);
            b.replace(edit).unwrap();
            let t = b.get(id).unwrap();
            assert_eq!(t.remind, Some(current + 10));
            assert_eq!(t.notified, None);
            assert_eq!(t.snoozed_from, Some(at));
            assert!(b.due_reminders(current + 9).is_empty());
            assert_eq!(b.due_reminders(current + 10), [id]);
        }
        b.complete(id, at + 21).unwrap();
        let next = &b.tasks[0];
        assert_eq!(next.remind, Some(minute("2028-02-29 09:00")));
        assert_eq!(next.snoozed_from, None);
        assert_eq!(next.due, due.map(|_| minute("2028-02-29 10:00")));
        b.reopen(id).unwrap();
        assert_eq!(b.tasks.len(), 1);
        b.skip(id, at + 21).unwrap();
        assert_eq!(b.tasks[0].remind, Some(minute("2028-02-29 09:00")));
    }
}

#[test]
fn stale_alerts_and_manual_edits_preserve_only_the_matching_receipt() {
    let mut b = Board::default();
    let id = b
        .add(Task {
            remind: Some(100),
            ..task("普通任务")
        })
        .unwrap();
    let before = b.clone();
    b.get_mut(id).unwrap().snooze(99);
    assert_eq!(b, before);
    b.get_mut(id).unwrap().snooze(100);
    let postponed = b.clone();
    b.get_mut(id).unwrap().snooze(101);
    assert_eq!(b, postponed);
    b.undo_from(&before);
    assert!(b.due_reminders(100).is_empty());
    for value in [None, Some(100), Some(110), Some(125)] {
        let mut b = postponed.clone();
        b.get_mut(id).unwrap().notified = Some(110);
        let mut t = b.get(id).unwrap().clone();
        t.set_reminder(value);
        b.replace(t).unwrap();
        let t = b.get(id).unwrap();
        assert_eq!(t.snoozed_from, None);
        assert_eq!(t.remind, value);
        assert_eq!(t.notified, value.filter(|&m| m <= 110));
        b.complete(id, 130).unwrap();
        let done = b.clone();
        b.get_mut(id).unwrap().snooze(135);
        assert_eq!(b, done);
    }
}
