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
