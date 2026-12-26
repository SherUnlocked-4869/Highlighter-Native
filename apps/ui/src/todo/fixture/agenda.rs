use super::*;

#[test]
fn week_month_backlog_filters_and_date_defaults() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1024.), px(730.)));
    click(cx, "日历");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.ids.len(), 3);
        assert_eq!(p.agenda.default_plan(), Some(day(now())));
    });
    for (width, height) in [(680., 450.), (800., 500.), (1024., 730.), (1440., 920.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        for tab in ["周历", "月历"] {
            click(cx, tab);
            for key in ["按计划", "按截止", "列表", "准备材料", "未排期", "调整日期"]
            {
                let b = cx
                    .debug_bounds(key)
                    .unwrap_or_else(|| panic!("missing {key} at {width}"));
                assert!(
                    f32::from(b.size.height) > 12. && f32::from(b.size.width) > 18.,
                    "{key} {width} {b:?}"
                );
                assert!(
                    b.right() <= px(width) && b.bottom() <= px(height),
                    "{key} {width} {b:?}"
                );
            }
        }
    }
    click(cx, "未排期");
    assert!(cx.debug_bounds("待录入").is_some());
    assert!(cx.debug_bounds("核对订单").is_some());
    click(cx, "按截止");
    click(cx, "下个月");
    let due = cx.update(|_, cx| page.read(cx).agenda.default_due());
    assert_ne!(due.map(day), Some(day(now())));
    click(cx, "新建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(!p.form.plan);
        assert_eq!(p.form.due.resolve(None), due);
    });
    cx.simulate_input("排期测试");
    click(cx, "创建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p
            .board
            .tasks
            .iter()
            .find(|t| t.title == "排期测试")
            .unwrap();
        assert_eq!(t.due, due);
        assert_eq!(t.plan, None);
        assert!(p.agenda.open);
    });
    cx.simulate_keystrokes("escape");
    click(cx, "按计划");
    click(cx, "新建待办");
    cx.simulate_input("计划测试");
    click(cx, "创建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p
            .board
            .tasks
            .iter()
            .find(|t| t.title == "计划测试")
            .unwrap();
        assert_eq!(t.plan, due.map(day));
        assert_eq!(t.due, None);
    });
    cx.simulate_keystrokes("escape");
    click(cx, "列表");
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).view, View::Next);
        assert!(!page.read(cx).rows.ids.contains(&3));
    });
}

fn drag(cx: &mut VisualTestContext, source: &'static str, target: &'static str) {
    cx.run_until_parked();
    let from = cx
        .debug_bounds(source)
        .unwrap_or_else(|| panic!("missing {source}"))
        .center();
    let to = cx
        .debug_bounds(target)
        .unwrap_or_else(|| panic!("missing {target}"))
        .center();
    let button = MouseButton::Left;
    cx.simulate_mouse_down(from, button, Default::default());
    cx.simulate_mouse_move(
        from + gpui::point(px(7.), px(2.)),
        button,
        Default::default(),
    );
    cx.run_until_parked();
    cx.simulate_mouse_move(to, button, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_up(to, button, Default::default());
    cx.run_until_parked();
}

#[test]
fn drag_across_month_boundary_undo_and_drop_on_backlog() {
    fixture();
    let start = parse_time("2024-02-29 15:37", false).unwrap().unwrap();
    {
        let mut board = LOCAL.lock().unwrap();
        let t = board.get_mut(2).unwrap();
        t.due = Some(start);
        t.plan = Some(day(start));
        t.remind = Some(start - 15);
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1024.), px(730.)));
    click(cx, "日历");
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.agenda.reveal(p.board.get(2).unwrap());
            cx.notify();
        })
    });
    drag(cx, "准备材料", "2024-03-01");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p.board.get(2).unwrap();
        assert_eq!(t.plan, Some(day(start) + 1));
        assert_eq!(p.agenda.default_plan(), t.plan);
        assert_eq!(t.due, Some(start));
        assert_eq!(t.remind, Some(start - 15));
        assert!(p.selected.is_none());
    });
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().plan, Some(day(start))));
    click(cx, "周历");
    click(cx, "按截止");
    drag(cx, "agenda-chip-2", "2024-03-02");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p.board.get(2).unwrap();
        assert_eq!(t.due, Some(start + 2 * 1440));
        assert_eq!(t.plan, Some(day(start)));
        assert_eq!(t.remind, Some(start - 15));
    });
    drag(cx, "准备材料", "无截止");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().due, None));
    drag(cx, "待录入", "2024-03-03");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(
            p.board.get(4).unwrap().due,
            parse_time("2024-03-03", true).unwrap()
        );
    });
}

#[test]
fn invalid_drop_does_not_move_the_deadline_or_the_selection() {
    fixture();
    let start = parse_time("2030-04-10 11:00", false).unwrap().unwrap();
    {
        let mut b = LOCAL.lock().unwrap();
        let t = b.get_mut(2).unwrap();
        t.start = Some(start);
        t.due = Some(start + 90);
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1150.), px(830.)));
    click(cx, "日历");
    click(cx, "按截止");
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.agenda.reveal(p.board.get(2).unwrap());
            cx.notify();
        })
    });
    drag(cx, "准备材料", "2030-04-09");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(
            p.agenda.default_due(),
            parse_time("2030-04-10", true).unwrap()
        );
        assert_eq!(p.board.get(2).unwrap().due, Some(start + 90));
        assert!(p.error.is_some() && !p.saving);
        assert_eq!(p.board.revision, 0);
        assert!(p.undo.is_none());
    });
}
