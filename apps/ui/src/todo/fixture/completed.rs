use super::*;

#[test]
fn finish_and_reopen_in_the_same_list_without_leaving_the_list_or_counting_twice() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1120.), px(810.)));
    click(cx, "本地合成");
    assert!(cx.debug_bounds("已完成 1").is_none());
    click(cx, "完成任务 · 准备材料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(1));
        assert_eq!(p.rows.ids, [3]);
        assert_eq!(p.rows.lists[&1], 1);
        assert_eq!(p.rows.counts[&View::Done], 1);
        assert_eq!(p.rows.today_done, 1);
    });
    let header = cx
        .debug_bounds("已完成 1")
        .expect("completed group in the original list");
    assert!(cx.debug_bounds("核对订单").unwrap().bottom() <= header.top());
    assert!(header.bottom() <= cx.debug_bounds("准备材料").unwrap().top());
    click(cx, "已完成 1");
    assert!(cx.debug_bounds("重新打开 · 准备材料").is_none());
    click(cx, "已完成 1");
    click(cx, "准备材料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.selected, Some(2));
        assert_eq!((p.view, p.filter.list), (View::All, Some(1)));
    });
    click(cx, "已完成 1");
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.selected.is_none());
        assert_eq!(p.rows.completions, [2]);
    });
    click(cx, "已完成 1");
    click(cx, "重新打开 · 准备材料");
    assert!(cx.debug_bounds("已完成 1").is_none());
    assert!(cx.debug_bounds("完成任务 · 准备材料").is_some());
    assert!(cx.debug_bounds("查看等待原因 · 核对订单").is_some());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(1));
        assert_eq!(p.rows.lists[&1], 2);
        assert_eq!(p.rows.today_done, 0);
    });
    click(cx, "撤销上次操作");
    assert!(cx.debug_bounds("重新打开 · 准备材料").is_some());
    click(cx, "已完成");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.view, View::Done);
        assert_eq!(p.rows.ids, [2]);
    });
}

#[test]
fn inbox_history_survives_reopening_and_filters_without_leaking_other_lists() {
    fixture();
    let at = now();
    {
        let mut b = LOCAL.lock().unwrap();
        b.get_mut(4).unwrap().star = true;
        b.complete(4, at - 1440).unwrap();
        b.complete(2, at).unwrap();
    }
    for width in [680., 1280.] {
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, Surface::Main);
        cx.simulate_resize(size(px(width), px(720.)));
        cx.run_until_parked();
        for tab in ["接下来 1", "今天 1"] {
            click(cx, tab);
            assert!(cx.debug_bounds("重新打开 · 准备材料").is_some());
            assert!(cx.debug_bounds("重新打开 · 待录入").is_none());
        }
        click(cx, "未分类 0");
        assert!(cx.debug_bounds("重新打开 · 准备材料").is_none());
        assert!(cx.debug_bounds("重新打开 · 待录入").is_some());
        click(cx, "全部 1");
        let first = cx.debug_bounds("准备材料").unwrap();
        let second = cx.debug_bounds("待录入").unwrap();
        assert!(first.bottom() < second.top());
        click(cx, "只看星标");
        assert!(cx.debug_bounds("已完成 1").is_some());
        assert!(cx.debug_bounds("重新打开 · 准备材料").is_none());
        click(cx, "未分类 0");
        cx.simulate_keystrokes("ctrl-f");
        cx.simulate_input("录入");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert_eq!((p.view, p.selected), (View::Inbox, Some(4)));
            assert!(p.filter.star && p.rows.ids.is_empty());
            assert_eq!(p.filter.query, "录入");
        });
        cx.simulate_keystrokes("escape");
        click(cx, "清除筛选");
        click(cx, "日历");
        assert!(cx.debug_bounds("重新打开 · 待录入").is_none());
        click(cx, "列表");
        assert!(cx.debug_bounds("重新打开 · 待录入").is_some());
    }
}

#[test]
fn completed_task_moves_with_its_list_and_returns_from_the_bin_only_once() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(820.)));
    click(cx, "未分类 1");
    click(cx, "完成任务 · 待录入");
    click(cx, "更多操作");
    assert!(cx.debug_bounds("多选任务").is_none());
    cx.simulate_keystrokes("escape");
    click(cx, "查看任务");
    click(cx, "所属清单");
    click(cx, "本地合成");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.view, View::Inbox);
        assert!(p.selected.is_none() && p.rows.completions.is_empty());
        assert_eq!(p.board.get(4).unwrap().list, 1);
        assert_eq!(p.rows.lists[&1], 2);
    });
    click(cx, "本地合成");
    click(cx, "待录入");
    click(cx, "删除任务");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(1));
        assert!(p.rows.completions.is_empty());
        assert_eq!(p.rows.counts[&View::Done], 0);
        assert_eq!(p.rows.today_done, 0);
    });
    click(cx, "回收站");
    click(cx, "恢复任务 · 待录入");
    click(cx, "本地合成");
    assert!(cx.debug_bounds("重新打开 · 待录入").is_some());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.completions, [4]);
        assert_eq!(p.rows.counts[&View::Done], 1);
        assert_eq!(p.rows.today_done, 1);
        assert_eq!(p.board.tasks.len(), 3);
    });
}

#[test]
fn collapsed_history_is_not_an_open_batch_and_returns_on_cancel_finish_and_undo() {
    fixture();
    LOCAL.lock().unwrap().complete(2, now()).unwrap();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1120.), px(860.)));
    click(cx, "全部 2");
    click(cx, "已完成 1");
    for cancel in ["escape", "取消", "完成"] {
        click(cx, "更多操作");
        click(cx, "多选任务");
        assert!(cx.debug_bounds("已完成 1").is_none());
        click(cx, "全选");
        cx.update(|_, cx| assert_eq!(page.read(cx).checked, HashSet::from([3, 4])));
        match cancel {
            "escape" => cx.simulate_keystrokes("escape"),
            "取消" => click(cx, "取消"),
            _ => {
                click(cx, "批量整理");
                click(cx, "全部完成");
                click(cx, "确认改动");
                break;
            }
        }
        cx.run_until_parked();
        assert!(cx.debug_bounds("已完成 1").is_some());
        assert!(cx.debug_bounds("重新打开 · 准备材料").is_none());
    }
    click(cx, "已完成 3");
    for label in [
        "重新打开 · 准备材料",
        "重新打开 · 核对订单",
        "重新打开 · 待录入",
    ] {
        assert!(cx.debug_bounds(label).is_some());
    }
    click(cx, "撤销上次操作");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.completions, [2]);
        assert_eq!(p.rows.ids, [3, 4]);
        assert!(!p.multi && p.checked.is_empty());
    });
}

#[test]
fn finishing_does_not_scroll_a_long_list_to_the_bottom_unless_requested() {
    fixture();
    let mut b = Board::default();
    let list = b.add_list("长列表", 1).unwrap();
    for i in 0..80 {
        b.add(Task {
            title: format!("资料 {i}"),
            list,
            ..Default::default()
        })
        .unwrap();
    }
    *LOCAL.lock().unwrap() = b;
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1200.), px(710.)));
    click(cx, "长列表");
    click(cx, "完成任务 · 资料 79");
    assert!(cx.debug_bounds("资料 78").is_some());
    assert!(cx.debug_bounds("重新打开 · 资料 79").is_none());
    click(cx, "查看任务");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(list));
        assert_eq!(p.selected, Some(81));
    });
    let reopened = cx.debug_bounds("重新打开 · 资料 79").unwrap();
    assert!(
        cx.debug_bounds("todo-task-area")
            .unwrap()
            .contains(&reopened.center())
    );
    cx.simulate_keystrokes("escape");
    click(cx, "已完成 1");
    click(cx, "完成任务 · 资料 0");
    assert!(cx.debug_bounds("重新打开 · 资料 0").is_none());
    click(cx, "查看任务");
    assert!(cx.debug_bounds("重新打开 · 资料 0").is_some());
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert!(load().unwrap().get(2).unwrap().active());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(list));
        assert_eq!(p.rows.completions, [81]);
        assert!(p.rows.ids.contains(&2));
    });
}

#[test]
fn adding_above_a_full_screen_of_history_keeps_the_new_open_task_in_view() {
    fixture();
    let at = now();
    let mut b = Board::default();
    let list = b.add_list("样例清单", 1).unwrap();
    for n in 1..=30 {
        let id = b
            .add(Task {
                title: format!("已核对 {n}"),
                list,
                ..Default::default()
            })
            .unwrap();
        b.complete(id, at - n).unwrap();
    }
    *LOCAL.lock().unwrap() = b;
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(510.)));
    click(cx, "样例清单");
    assert!(cx.debug_bounds("已完成 30").is_some());
    cx.update(|w, cx| w.focus(&page.read(cx).inline.focus_handle(cx), cx));
    cx.simulate_input("待核对");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.rows.ids.len(), 1);
        assert_eq!(p.board.get(p.rows.ids[0]).unwrap().list, list);
    });
    let task = cx
        .debug_bounds("完成任务 · 待核对")
        .expect("new task remains visible");
    let area = cx.debug_bounds("todo-task-area").unwrap();
    assert!(
        area.contains(&task.center()),
        "task {task:?}, area {area:?}"
    );
    assert!(task.bottom() <= cx.debug_bounds("已完成 30").unwrap().top());
    click(cx, "完成任务 · 待核对");
    assert!(cx.debug_bounds("已完成 31").is_some());
    assert!(cx.debug_bounds("重新打开 · 待核对").is_some());
    click(cx, "撤销");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(list));
        assert_eq!(p.rows.completions.len(), 30);
        assert_eq!(p.rows.ids.len(), 1);
    });
    let restored = cx.debug_bounds("完成任务 · 待核对").expect("restored task");
    assert!(area.contains(&restored.center()));
}

#[test]
fn a_list_named_completed_does_not_share_its_fold_state_with_history() {
    fixture();
    {
        let mut b = LOCAL.lock().unwrap();
        b.rename_list(1, "已完成", 1).unwrap();
        b.complete(2, now()).unwrap();
        b.complete(4, now()).unwrap();
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1200.), px(780.)));
    click(cx, "全部 1");
    click(cx, "排序");
    click(cx, "按清单");
    click(cx, "已完成 1");
    assert!(cx.debug_bounds("完成任务 · 核对订单").is_none());
    assert!(cx.debug_bounds("重新打开 · 准备材料").is_some());
    click(cx, "已完成 2");
    cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(2, w, cx)));
    cx.run_until_parked();
    // The detail pane still links to 核对订单, its actual row stays folded.
    assert!(cx.debug_bounds("完成任务 · 核对订单").is_none());
    assert!(cx.debug_bounds("重新打开 · 准备材料").is_some());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.view, View::All);
        assert!(
            p.rows
                .folded
                .contains(&timeline::Group::Primary("已完成".into()))
        );
        assert!(!p.rows.folded.contains(&timeline::Group::Completed));
    });
}

#[test]
fn full_history_virtualizes_and_search_can_reveal_a_folded_match() {
    fixture();
    let at = now();
    *LOCAL.lock().unwrap() = Board {
        tasks: (1..=50_000)
            .map(|id| Task {
                id,
                title: format!("归档记录 {id}"),
                done: Some(at - id as i64),
                ..Default::default()
            })
            .collect(),
        high_water: 50_000,
        ..Default::default()
    };
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(450.)));
    click(cx, "未分类 0");
    assert!(cx.debug_bounds("归档记录 1").is_some());
    assert!(cx.debug_bounds("归档记录 50000").is_none());
    click(cx, "已完成 50000");
    assert!(cx.debug_bounds("归档记录 1").is_none());
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input("50001");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.search.focus_handle(cx).is_focused(w));
        assert_eq!(p.search.read(cx).query(), "50001");
        assert!(p.rows.completions.is_empty() && p.selected.is_none());
    });
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input("50000");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.view, View::Inbox);
        assert_eq!(p.rows.completions, [50_000]);
        assert_eq!(p.selected, Some(50_000));
        assert_eq!(p.rows.next(None, true), p.selected);
    });
}

#[test]
fn repeat_history_waits_for_save_and_reopens_without_a_duplicate_occurrence() {
    fixture();
    {
        let mut b = LOCAL.lock().unwrap();
        b.get_mut(2).unwrap().repeat = Some(Repeat::Daily);
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(680.), px(510.)));
    click(cx, "本地合成");
    FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
    click(cx, "完成任务 · 准备材料");
    FAIL.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(cx.debug_bounds("已完成 1").is_none());
    assert!(cx.debug_bounds("查看任务").is_none());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.error.as_deref(), Some("模拟保存失败"));
        assert!(p.undo.is_none() && p.rows.completions.is_empty());
        assert!(p.board.get(2).unwrap().active());
        assert_eq!(p.board.tasks.len(), 3);
    });
    click(cx, "完成任务 · 准备材料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_none(), "{:?}", p.error);
        assert_eq!(p.rows.completions, [2]);
        assert_eq!(p.rows.lists[&1], 2);
        assert_eq!(p.board.tasks.len(), 4);
        let next = p
            .board
            .tasks
            .iter()
            .find(|t| t.previous == Some(2))
            .unwrap();
        assert!(next.active() && !p.rows.status(next.id).ready);
    });
    assert!(cx.debug_bounds("查看等待原因 · 准备材料").is_some());
    click(cx, "查看任务");
    assert!(cx.debug_bounds("查看任务").is_none());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.selected, Some(2));
        assert_eq!(p.filter.list, Some(1));
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    click(cx, "重新打开 · 准备材料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.rows.completions.is_empty());
        assert_eq!(p.board.tasks.len(), 3);
        assert!(p.board.get(2).unwrap().active());
    });
}
