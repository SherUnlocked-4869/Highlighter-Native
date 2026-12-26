use super::*;

#[test]
fn graph_nodes_navigation_edit_refresh_and_return_to_detail() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(880.)));
    click(cx, "准备材料");
    click(cx, "关系图");
    for (width, height) in [(680., 450.), (800., 480.), (1024., 730.), (1280., 880.)] {
        cx.simulate_resize(size(px(width), px(height)));
        click(cx, "适应窗口");
        let plane = cx.debug_bounds("graph-plane").unwrap();
        let a = cx.debug_bounds("准备材料").expect("prerequisite node");
        let b = cx.debug_bounds("核对订单").expect("blocked node");
        assert!(
            plane.contains(&a.center()) && plane.contains(&b.center()),
            "{width} {plane:?} {a:?} {b:?}"
        );
        assert!(a.right() < b.left() && a.size.height > px(28.));
        assert!(cx.debug_bounds("设置前置").unwrap().right() <= px(width));
        assert!(cx.debug_bounds("查看任务").unwrap().bottom() <= px(height));
    }
    let from = cx.debug_bounds("graph-plane").unwrap().center() + gpui::point(px(0.), px(112.));
    let before = cx.debug_bounds("准备材料").unwrap().center();
    cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
    let to = from + gpui::point(px(62.), px(0.));
    cx.simulate_mouse_move(to, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Default::default());
    cx.run_until_parked();
    let after = cx.debug_bounds("准备材料").unwrap().center();
    assert!(after.x > before.x + px(40.));
    click(cx, "定位当前任务");
    click(cx, "核对订单");
    click(cx, "放大");
    click(cx, "缩小");
    cx.simulate_keystrokes("left");
    click(cx, "设置前置");
    cx.update(|_, cx| assert_eq!(page.read(cx).dialog, Some(Dialog::Relation(2))));
    click(cx, "核对订单");
    click(cx, "保存关系");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_some() && p.graph.is_some());
        assert!(p.board.get(2).unwrap().deps.is_empty());
    });
    click(cx, "核对订单");
    click(cx, "待录入");
    click(cx, "保存关系");
    click(cx, "适应窗口");
    assert!(cx.debug_bounds("待录入").is_some());
    assert!(cx.debug_bounds("核对订单").is_some());
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input("核对");
    click(cx, "查看任务");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.selected, Some(3));
        assert!(p.graph.is_none());
        assert_eq!(p.board.get(2).unwrap().deps, vec![4]);
    });
}

#[test]
fn overview_shows_separate_components_and_keeps_unlinked_tasks_out() {
    fixture();
    {
        let mut b = LOCAL.lock().unwrap();
        let other = b
            .add(Task {
                title: "第二条链".into(),
                ..Task::default()
            })
            .unwrap();
        b.add(Task {
            title: "第二步".into(),
            deps: vec![other],
            ..Task::default()
        })
        .unwrap();
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1200.), px(870.)));
    click(cx, "更多操作");
    click(cx, "依赖关系图");
    click(cx, "适应窗口");
    assert!(cx.debug_bounds("准备材料").is_some());
    assert!(cx.debug_bounds("第二步").is_some());
    assert!(cx.debug_bounds("待录入").is_none());
    click(cx, "第二条链");
    click(cx, "只看当前关系");
    assert!(cx.debug_bounds("准备材料").is_none());
    click(cx, "全部关系");
    assert!(cx.debug_bounds("准备材料").is_some());
    click(cx, "返回待办");
    cx.update(|_, cx| assert!(page.read(cx).graph.is_none()));
}
