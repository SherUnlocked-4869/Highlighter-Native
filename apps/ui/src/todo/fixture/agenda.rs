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
    assert_ne!(due, format_day(day(now())));
    click(cx, "新建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(!p.form.plan);
        assert_eq!(p.form.date.read(cx).query(), due);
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
        assert_eq!(t.due, parse_time(&due, true).unwrap());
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
        assert_eq!(t.plan, parse_time(&due, false).unwrap().map(day));
        assert_eq!(t.due, None);
    });
    cx.simulate_keystrokes("escape");
    click(cx, "列表");
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).view, View::Next);
        assert!(!page.read(cx).rows.ids.contains(&3));
    });
}
