use super::*;

fn check_popup(cx: &mut VisualTestContext) {
    let field = cx.debug_bounds("所属清单").unwrap();
    let panel = cx.debug_bounds("filter-panel").expect("floating menu");
    let dialog = cx.debug_bounds("todo-dialog-panel").unwrap();
    assert!(
        dialog.contains(&panel.origin) && dialog.contains(&panel.bottom_right()),
        "{dialog:?} {panel:?}"
    );
    assert!(
        f32::from(panel.left() - field.left()).abs() < 1.1,
        "{field:?} {panel:?}"
    );
    let gap = (panel.top() - field.bottom()).max(field.top() - panel.bottom());
    assert!(f32::from(gap - px(5.)).abs() < 1.1, "{field:?} {panel:?}");
}

#[test]
fn composer_list_popup_keeps_the_dialog_and_fields_in_place() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(730.)));
    click(cx, "新建待办");
    cx.simulate_input("下拉测试");
    cx.run_until_parked();
    let labels = [
        "todo-dialog-panel",
        "todo-dialog-body",
        "所属清单",
        "截止日期",
        "添加关系",
        "compose-tags",
        "保存并继续",
        "创建待办",
    ];
    let before = labels.map(|label| cx.debug_bounds(label).unwrap());
    let check_layout = |cx: &mut VisualTestContext| {
        for (label, bounds) in labels.into_iter().zip(before) {
            assert_eq!(cx.debug_bounds(label), Some(bounds), "{label} moved");
        }
    };
    click(cx, "所属清单");
    check_layout(cx);
    check_popup(cx);
    // Only the inbox and the named list are available in a task.
    assert!(cx.debug_bounds("filter-option-2").is_none());
    click(cx, "filter-option-1");
    assert!(cx.debug_bounds("filter-panel").is_none());
    check_layout(cx);
    let list = load().unwrap().lists[0].id;
    cx.update(|_, cx| assert_eq!(page.read(cx).form.list, list));
    click(cx, "所属清单");
    cx.simulate_keystrokes("up escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_none());
    check_layout(cx);
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Compose));
        assert_eq!(p.form.list, list);
        assert!(p.form.list_picker.trigger_focused(w));
        assert_eq!(p.form.title.read(cx).query(), "下拉测试");
    });
    click(cx, "所属清单");
    click(cx, "创建待办");
    assert!(cx.debug_bounds("filter-panel").is_none());
    assert_eq!(load().unwrap().tasks.len(), 3, "outside click went through");
    click(cx, "创建待办");
    let b = load().unwrap();
    assert_eq!(
        b.tasks.iter().find(|t| t.title == "下拉测试").unwrap().list,
        list
    );
}

#[test]
fn long_lists_search_in_scrolled_forms_without_submitting_the_draft() {
    for (surface, width, height) in [
        (Surface::Main, 680., 450.),
        (Surface::Quick(0), 380., 316.),
        (Surface::Quick(0), 490., 399.),
    ] {
        fixture();
        let target = {
            let mut b = LOCAL.lock().unwrap();
            for i in 0..12 {
                b.add_list(&format!("项目 {i}"), 1).unwrap();
            }
            b.add_list("目标清单名称很长也不能改变相邻字段的位置", 2)
                .unwrap()
        };
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, surface);
        cx.simulate_resize(size(px(width), px(height)));
        if surface == Surface::Main {
            click(cx, "新建待办");
        }
        cx.simulate_input("保留草稿");
        cx.run_until_parked();
        let body = cx.debug_bounds("todo-dialog-body").unwrap();
        if cx.debug_bounds("所属清单").unwrap().bottom() > body.bottom() {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(body.left() + px(4.), body.center().y),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-230.))),
                ..Default::default()
            });
            cx.run_until_parked();
        }
        let labels = [
            "所属清单",
            "截止日期",
            "添加关系",
            "compose-tags",
            "创建待办",
        ];
        let before = labels.map(|label| cx.debug_bounds(label).unwrap());
        click(cx, "所属清单");
        check_popup(cx);
        cx.simulate_input("目标");
        cx.run_until_parked();
        check_popup(cx);
        assert!(cx.debug_bounds("filter-option-0").is_some());
        assert!(cx.debug_bounds("filter-option-1").is_none());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("filter-panel").is_none());
        assert_eq!(load().unwrap().tasks.len(), 3);
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert_eq!(p.form.list, target);
            assert_eq!(p.form.title.read(cx).query(), "保留草稿");
        });
        assert_eq!(labels.map(|label| cx.debug_bounds(label).unwrap()), before);
        click(cx, "所属清单");
        check_popup(cx);
        click(cx, "所属清单");
        assert!(cx.debug_bounds("filter-panel").is_none());
        assert_eq!(cx.debug_bounds("todo-dialog-body"), Some(body));
    }
}

#[test]
fn editing_returns_to_the_list_field_after_a_leave_prompt() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(880.)));
    click(cx, "准备材料");
    click(cx, "更多任务操作");
    click(cx, "编辑标题和备注");
    let bounds = cx.debug_bounds("todo-dialog-panel").unwrap();
    click(cx, "所属清单");
    check_popup(cx);
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.form.list, 0);
        assert!(p.form.list_picker.trigger_focused(w));
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    check_popup(cx);
    cx.update(|w, cx| page.update(cx, |p, cx| assert!(!p.can_leave(Leave::Close, w, cx))));
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_none());
    click(cx, "继续编辑");
    assert_eq!(cx.debug_bounds("todo-dialog-panel"), Some(bounds));
    cx.update(|w, cx| assert!(page.read(cx).form.list_picker.trigger_focused(w)));
    click(cx, "保存");
    let b = load().unwrap();
    assert_eq!(b.get(2).unwrap().list, 0);
}

#[test]
fn list_filter_distinguishes_all_from_the_inbox() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1320.), px(920.)));
    for dialog in [Dialog::Smart(0), Dialog::Review] {
        cx.update(|w, cx| page.update(cx, |p, cx| p.open_dialog(dialog, w, cx)));
        click(cx, "所属清单");
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let f = &page.read(cx).form;
            assert!(!f.all_lists);
            assert_eq!(f.list, 0);
        });
        click(cx, "所属清单");
        click(cx, "filter-option-0");
        cx.update(|_, cx| assert!(page.read(cx).form.all_lists));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}
