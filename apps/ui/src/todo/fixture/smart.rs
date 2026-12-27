use super::*;

#[test]
fn smart_list_rules_counts_calendar_delete_and_undo() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1320.), px(906.)));
    click(cx, "新建智能清单");
    cx.simulate_input("候选任务");
    click(cx, "创建智能清单");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_some());
        assert!(p.board.smart_lists.is_empty());
        assert_eq!(p.dialog, Some(Dialog::Smart(0)));
    });
    click(cx, "满足任一");
    click(cx, "等待中");
    click(cx, "无截止");
    click(cx, "创建智能清单");
    let id = cx.update(|_, cx| {
        let p = page.read(cx);
        let id = p.smart.unwrap();
        assert_eq!(p.rows.smart.count(id), 2);
        assert_eq!(p.rows.ids, vec![3, 4]);
        assert_eq!(p.board.smart_lists[0].name, "候选任务");
        id
    });
    click(cx, "日历");
    click(cx, "未排期");
    assert!(cx.debug_bounds("待录入").is_some());
    assert!(cx.debug_bounds("核对订单").is_some());
    click(cx, "列表");
    click(cx, "清除筛选");
    click(cx, "候选任务");
    cx.update(|_, cx| assert_eq!(page.read(cx).smart, Some(id)));
    click(cx, "编辑智能清单");
    click(cx, "满足全部");
    click(cx, "等待中");
    click(cx, "保存");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.ids, vec![4]);
        assert!(p.board.smart_lists[0].rules[0].exclude);
    });
    click(cx, "完成任务 · 待录入");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.smart.count(id), 0);
        assert!(p.rows.ids.is_empty());
        assert_eq!(p.rows.completions, [4]);
    });
    assert!(cx.debug_bounds("重新打开 · 待录入").is_some());
    click(cx, "编辑智能清单");
    click(cx, "删除智能清单");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).dialog, Some(Dialog::Smart(id))));
    click(cx, "删除智能清单");
    click(cx, "确认删除");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.board.smart_lists.is_empty());
        assert!(p.smart.is_none());
        assert_eq!(p.board.tasks.len(), 3);
    });
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).board.smart_lists[0].id, id));
}

#[test]
fn smart_conditions_can_be_set_in_a_compact_dialog() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(450.)));
    click(cx, "更多操作");
    click(cx, "新建智能清单");
    cx.simulate_input("排除星标");
    click(cx, "已星标");
    click(cx, "已星标");
    click(cx, "创建智能清单");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.ids.len(), 3);
        assert!(p.board.smart_lists[0].rules[0].exclude);
    });
    cx.simulate_resize(size(px(800.), px(450.)));
    cx.run_until_parked();
    let area = cx.debug_bounds("todo-task-area").unwrap();
    let mut edge = area.left();
    for label in [
        "今日完成",
        "只看星标",
        "近 7 天（含逾期）",
        "编辑智能清单",
        "撤销上次操作",
    ] {
        let rect = cx.debug_bounds(label).unwrap();
        assert!(
            rect.left() >= edge - px(1.)
                && rect.size.width >= px(25.)
                && rect.right() <= area.right() + px(1.),
            "{label} {rect:?} {area:?}"
        );
        edge = rect.right();
    }
    click(cx, "只看星标");
    cx.update(|_, cx| assert!(page.read(cx).rows.ids.is_empty()));
    click(cx, "清除筛选");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.smart.is_some() && !p.filter.star);
        assert_eq!(p.rows.ids.len(), 3);
    });
}
