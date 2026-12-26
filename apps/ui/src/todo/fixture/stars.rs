use super::*;

#[test]
fn star_keeps_the_viewport_and_undo_without_a_saving_overlay() {
    fixture();
    let id = {
        let mut b = LOCAL.lock().unwrap();
        b.tasks.truncate(1);
        b.tasks[0].id
    };
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(730.)));
    cx.run_until_parked();
    let before = cx.debug_bounds("标星").unwrap();
    let bottom = cx.debug_bounds("添加");
    click(cx, "标星");
    assert_eq!(cx.debug_bounds("取消星标"), Some(before));
    assert_eq!(bottom, cx.debug_bounds("添加"));
    assert!(load().unwrap().get(id).unwrap().star);
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert!(p.message.is_none() && p.selected.is_none() && p.undo.is_some());
            p.toggle_star(id, w, cx);
            assert!(p.saving && !p.blocking_save());
            assert!(!p.starred(p.board.get(id).unwrap()));
            assert!(p.board.get(id).unwrap().star);
            p.toggle_star(id, w, cx);
            assert!(p.starred(p.board.get(id).unwrap()));
        })
    });
    cx.run_until_parked();
    assert!(load().unwrap().get(id).unwrap().star);
    assert_eq!(cx.debug_bounds("取消星标"), Some(before));
    click(cx, "撤销上次操作");
    assert!(!load().unwrap().get(id).unwrap().star);
    FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
    click(cx, "标星");
    FAIL.store(false, std::sync::atomic::Ordering::Relaxed);
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(!p.saving && p.pending_stars.is_empty());
        assert!(p.error.is_some() && !p.board.get(id).unwrap().star);
        assert!(p.message.is_none());
    });
}

fn long_list() -> u64 {
    fixture();
    let mut b = Board::default();
    let mut middle = 0;
    for i in 0..80 {
        let id = b
            .add(Task {
                title: format!("长列表任务 {i}"),
                star: i == 40,
                ..Task::default()
            })
            .unwrap();
        if i == 40 {
            middle = id;
        }
    }
    *LOCAL.lock().unwrap() = b;
    middle
}

#[test]
fn opening_an_unmeasured_task_reveals_the_selected_row() {
    let middle = long_list();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1392.), px(710.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("长列表任务 40").is_none());
    let first = cx.update(|_, cx| page.read(cx).rows.ids[0]);
    for _ in 0..2 {
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(middle, w, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(page.read(cx).selected, Some(middle)));
        let selected = cx.debug_bounds("长列表任务 40").unwrap();
        assert!(selected.top() >= px(70.) && selected.bottom() <= px(650.));
        assert!(cx.debug_bounds("取消星标").is_some());
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_task(first, w, cx)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("长列表任务 40").is_none());
    }
}

#[test]
fn starring_inside_a_scrolled_list_preserves_visible_row_bounds() {
    let middle = long_list();
    let mut app = TestAppContext::single();
    let (_page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(710.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("长列表任务 40").is_none());
    let labels = ["长列表任务 39", "长列表任务 40", "长列表任务 41"];
    let position = cx.debug_bounds("长列表任务 76").unwrap().center();
    for _ in 0..24 {
        cx.update(|w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                    position,
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-153.))),
                    ..Default::default()
                }),
                cx,
            );
        });
        cx.run_until_parked();
        if labels.iter().all(|title| cx.debug_bounds(title).is_some()) {
            break;
        }
    }
    let before = labels.map(|title| cx.debug_bounds(title).unwrap());
    let star = cx.debug_bounds("取消星标").unwrap();
    for wanted in [false, true] {
        cx.simulate_click(star.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(load().unwrap().get(middle).unwrap().star, wanted);
        assert_eq!(labels.map(|title| cx.debug_bounds(title).unwrap()), before);
    }
}

#[test]
fn bursts_on_different_rows_preserve_selection_and_recalculate_star_filters() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    let ids = cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            let ids = p.rows.ids.clone();
            assert_eq!(ids.len(), 2);
            p.multi = true;
            p.checked.insert(ids[0]);
            p.sort = Sort::Star;
            p.toggle_star(ids[0], w, cx);
            p.toggle_star(ids[1], w, cx);
            p.toggle_star(ids[0], w, cx);
            ids
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert!(p.multi && p.checked.contains(&ids[0]) && !p.saving);
            assert_eq!(p.rows.ids[0], ids[1]);
            assert!(!p.board.get(ids[0]).unwrap().star);
            assert!(p.board.get(ids[1]).unwrap().star);
            p.filter.star = true;
            p.refresh(false, cx);
            assert_eq!(p.rows.ids, vec![ids[1]]);
            p.toggle_star(ids[1], w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert!(page.read(cx).rows.ids.is_empty()));
}
