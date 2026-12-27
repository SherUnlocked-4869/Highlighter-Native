use super::*;

fn minute(s: &str) -> i64 {
    parse_time(s, false).unwrap().unwrap()
}

fn range(page: &Entity<Page>, cx: &mut VisualTestContext, from: &str, to: &str) {
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            input::sync_text(&p.form.date, from, w, cx);
            input::sync_text(&p.form.title, to, w, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn open(app: &mut TestAppContext) -> (Entity<Page>, &mut VisualTestContext) {
    fixture();
    let noon = minute("2030-05-15 12:00");
    let at = minute("2030-05-15 18:00");
    let old = minute("2030-05-10");
    let mut board = Board::default();
    let list = board.add_list("验收样例", 1).unwrap();
    let task = |id, title: &str, created, due| Task {
        id,
        title: title.into(),
        created,
        due,
        list,
        ..Task::default()
    };
    board.tasks = vec![
        task(2, "A", Some(minute("2030-05-14 23:59")), Some(noon)),
        task(3, "B", None, Some(noon)),
        Task {
            repeat: Some(Repeat::Daily),
            ..task(4, "C", Some(old), Some(noon))
        },
    ];
    board.complete(2, noon + 1).unwrap();
    board.complete(3, noon).unwrap();
    board.skip(4, at).unwrap(); // D is the real next instance (id 5).
    board.tasks.push(task(6, "E", Some(noon), None));
    board.trash(6, at, false).unwrap();
    board
        .tasks
        .push(task(7, "F", Some(old), Some(minute("2030-05-12"))));
    board.high_water = 7;
    board.validate().unwrap();
    *LOCAL.lock().unwrap() = board;
    let (page, cx) = panel(app, Surface::Main);
    cx.simulate_resize(size(px(1320.), px(1060.)));
    cx.update(|_, cx| page.update(cx, |p, _| p.at = at));
    click(cx, "更多操作");
    click(cx, "回顾与导出");
    range(&page, cx, "2030-05-14", "2030-05-15");
    assert!(cx.debug_bounds("review-row-0").is_some());
    click(cx, "趋势统计");
    (page, cx)
}

fn details(cx: &mut VisualTestContext, ids: &[usize]) {
    for (i, selector) in [
        "trend-task-2",
        "trend-task-3",
        "trend-task-4",
        "trend-task-5",
        "trend-task-6",
        "trend-task-7",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            cx.debug_bounds(selector).is_some(),
            ids.contains(&(i + 2)),
            "{selector}"
        );
    }
    assert_eq!(cx.debug_bounds("trend-empty").is_some(), ids.is_empty());
}

#[test]
fn footer_opens_the_exact_completed_set_without_changing_the_regular_report_or_filters() {
    fixture();
    let at = now();
    let today = day(at);
    {
        let mut b = LOCAL.lock().unwrap();
        b.complete(2, at).unwrap();
        b.complete(4, at).unwrap();
        b.get_mut(3).unwrap().repeat = Some(Repeat::Daily);
        b.skip(3, at).unwrap();
        let yesterday = b
            .add(Task {
                title: "昨日".into(),
                ..Task::default()
            })
            .unwrap();
        b.complete(yesterday, at - 1440).unwrap();
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1320.), px(1060.)));
    click(cx, "本地合成");
    click(cx, "只看星标");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.rows.ids.is_empty());
        assert_eq!(p.rows.today_done, 2);
    });
    click(cx, "今日完成");
    details(cx, &[2, 4]);
    assert!(cx.debug_bounds("trend-count-2").is_some());
    cx.update(|_, cx| {
        let f = &page.read(cx).form;
        assert!(f.all_lists);
        assert_eq!(f.title.read(cx).query(), format_day(today));
        assert_eq!(f.date.read(cx).query(), format_day(today));
    });
    cx.simulate_keystrokes("escape");
    click(cx, "更多操作");
    click(cx, "回顾与导出");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.filter.star);
        assert_eq!(p.filter.list, Some(1));
        assert!(!p.form.all_lists && p.form.list == 1);
        assert_eq!(p.form.date.read(cx).query(), format_day(today - 6));
        assert_eq!(p.form.title.read(cx).query(), format_day(today));
    });
    assert!(cx.debug_bounds("trend-task-2").is_none());
    assert!(cx.debug_bounds("review-row-0").is_some());
}

#[test]
fn daily_counts_and_details_agree_and_returning_to_review_preserves_the_range() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    details(cx, &[2, 3, 4, 5]);
    let original = cx.debug_bounds("2030-05-15").unwrap();
    for (label, ids) in [
        ("2030-05-14 · 新增 1", &[2][..]),
        ("2030-05-14 · 完成 0", &[]),
        ("2030-05-15 · 新增 1", &[5]),
        ("2030-05-15 · 完成 2", &[2, 3]),
        ("2030-05-15 · 逾期完成 1", &[2]),
        ("2030-05-15 · 跳过 1", &[4]),
        ("2030-05-15", &[2, 3, 4, 5]),
    ] {
        click(cx, label);
        details(cx, ids);
        assert_eq!(
            cx.debug_bounds("2030-05-15"),
            Some(original),
            "{label} moved the chart"
        );
    }
    click(cx, "所属清单");
    click(cx, "filter-option-1"); // Empty inbox.
    details(cx, &[]);
    click(cx, "所属清单");
    click(cx, "filter-option-2");
    details(cx, &[2, 3, 4, 5]);
    click(cx, "回顾");
    assert!(cx.debug_bounds("review-row-0").is_some());
    assert!(cx.debug_bounds("trend-task-2").is_none());
    for label in ["复制 Markdown", "导出 CSV"] {
        assert!(cx.debug_bounds(label).is_some());
    }
    cx.update(|_, cx| {
        let f = &page.read(cx).form;
        assert_eq!(f.date.read(cx).query(), "2030-05-14");
        assert_eq!(f.title.read(cx).query(), "2030-05-15");
        assert!(!f.all_lists && f.list == 1);
    });
}

#[test]
fn long_details_scroll_independently_and_deduplicate_same_day_events() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let at = minute("2030-05-15 17:00");
    {
        let mut board = LOCAL.lock().unwrap();
        for id in 8..=507 {
            board.tasks.push(Task {
                id,
                title: format!("合成记录 {id}"),
                created: Some(at),
                done: Some(at + 1),
                ..Task::default()
            });
        }
        board.high_water = 507;
        board.revision += 1;
    }
    cx.update(|w, cx| page.update(cx, |p, cx| p.load(w, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("2030-05-15 · 新增 501").is_some());
    assert!(cx.debug_bounds("2030-05-15 · 完成 502").is_some());
    assert!(cx.debug_bounds("trend-task-507").is_none());
    assert!(cx.debug_bounds("trend-count-504").is_some());
    let position = cx.debug_bounds("trend-task-5").unwrap().center();
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-20000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("trend-task-507").is_some());
    click(cx, "2030-05-15 · 跳过 1");
    details(cx, &[4]);
    assert!(cx.debug_bounds("trend-task-507").is_none());
}

#[test]
fn a_new_snapshot_recomputes_completions_in_an_open_report() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    let original = load().unwrap();
    let refresh = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| page.update(cx, |p, cx| p.load(w, cx)));
        cx.run_until_parked();
    };
    click(cx, "2030-05-15 · 完成 2");
    details(cx, &[2, 3]);
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.reopen(2).unwrap();
        disk.revision += 1;
    }
    refresh(cx);
    assert!(cx.debug_bounds("2030-05-15 · 逾期完成 0").is_some());
    click(cx, "2030-05-15 · 完成 1");
    details(cx, &[3]);
    {
        let mut disk = LOCAL.lock().unwrap();
        disk.undo_from(&original);
        disk.revision += 1;
    }
    refresh(cx);
    click(cx, "2030-05-15 · 完成 2");
    details(cx, &[2, 3]);
}

#[test]
fn presets_and_custom_ranges_replace_the_old_selection_and_aggregate_long_spans() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    for (label, days) in [("今天", 1), ("近 7 天", 7), ("近 30 天", 30)] {
        click(cx, label);
        cx.update(|_, cx| {
            let f = &page.read(cx).form;
            let from = day(minute(f.date.read(cx).query()));
            let to = day(minute(f.title.read(cx).query()));
            assert_eq!(to - from + 1, days);
        });
    }
    range(&page, cx, "2030-05-16", "2030-05-15");
    assert!(cx.debug_bounds("trend-task-2").is_none());
    range(&page, cx, "2030-01-01", "2030-05-15");
    click(cx, "2030-05 · 完成 2");
    details(cx, &[2, 3]);
    range(&page, cx, "1900-01-01", "2030-05-15");
    click(cx, "2030 · 跳过 1");
    details(cx, &[4]);
    assert!(cx.debug_bounds("1900").is_none());
    let position = cx.debug_bounds("2030").unwrap().center();
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-5000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    click(cx, "1900");
    details(cx, &[]);
    range(&page, cx, "2030-05-14", "2030-05-14");
    details(cx, &[2]);
}

#[test]
fn a_narrow_window_scrolls_to_the_metric_and_details_without_hiding_export() {
    let mut app = TestAppContext::single();
    let (_page, cx) = open(&mut app);
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    let reveal = |cx: &mut VisualTestContext, selector: &'static str| {
        for _ in 0..8 {
            let body = cx.debug_bounds("todo-dialog-body").unwrap();
            if cx
                .debug_bounds(selector)
                .is_some_and(|b| body.contains(&b.center()))
            {
                return;
            }
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(body.left() + px(4.), body.center().y),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-75.))),
                ..Default::default()
            });
            cx.run_until_parked();
        }
        panic!("could not reveal {selector}");
    };
    reveal(cx, "2030-05-15 · 逾期完成 1");
    click(cx, "2030-05-15 · 逾期完成 1");
    reveal(cx, "trend-task-2");
    details(cx, &[2]);
    assert!(cx.debug_bounds("导出 CSV").unwrap().bottom() < px(450.));
}

#[test]
fn csv_exports_the_review_even_when_a_single_trend_metric_is_selected() {
    let mut app = TestAppContext::single();
    let (page, cx) = open(&mut app);
    click(cx, "2030-05-15 · 逾期完成 1");
    details(cx, &[2]);
    let at = minute("2030-05-15 18:00");
    let board = load().unwrap();
    let ids = board.review_ids(day(at) - 1, day(at), at, None);
    assert!(
        ids.contains(&7),
        "review must include the currently overdue task"
    );
    let expected = format!("\u{feff}{}", board.export_at(&ids, true, at));
    // The isolated test manifest directory belongs to this run only.
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("待办回顾-2030-05-15.csv");
    assert!(!path.exists());
    click(cx, "导出 CSV");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.multiple);
        Some(vec![dir])
    });
    cx.run_until_parked();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(bytes, expected.as_bytes());
    cx.update(|_, cx| assert!(page.read(cx).dialog.is_none()));
    assert_eq!(load().unwrap(), board);
}
