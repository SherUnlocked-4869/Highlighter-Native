use super::*;

fn slide(cx: &mut VisualTestContext, axis: &'static str, n: i32, max: i32) {
    let track = cx.debug_bounds(axis).expect("visible slider");
    assert!(track.size.width > px(170.));
    let to = gpui::point(
        track.left() + track.size.width * (n as f32 / max as f32),
        track.center().y,
    );
    cx.simulate_mouse_down(track.center(), MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_move(to, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_up(to, MouseButton::Left, Default::default());
    cx.run_until_parked();
}

#[test]
fn composer_detail_and_edit_share_the_same_minute_picker() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(880.)));
    let tomorrow = day(now()) + 1;
    click(cx, "新建待办");
    cx.simulate_input("复查排期");
    cx.run_until_parked();
    let field = cx.debug_bounds("截止日期").unwrap();
    click(cx, "截止日期");
    assert_eq!(field, cx.debug_bounds("截止日期").unwrap());
    let panel = cx.debug_bounds("date-picker").unwrap();
    assert!(
        panel.size.width <= px(300.) && panel.size.height <= px(340.),
        "{panel:?}"
    );
    click(cx, "明天");
    click(cx, "选择时间");
    slide(cx, "hour-slider", 8, 23);
    slide(cx, "minute-slider", 17, 59);
    click(cx, "增加小时");
    click(cx, "减少分钟");
    let at = tomorrow * 1440 + 9 * 60 + 16;
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.form.picker.as_ref().unwrap().value, Some(at));
        assert_eq!(p.form.due, editor::Deadline::Suggested);
    });
    click(cx, "选择日期");
    click(cx, "确定");
    assert!(cx.debug_bounds("date-picker").is_none());
    click(cx, "创建待办");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(
            p.board
                .tasks
                .iter()
                .find(|t| t.title == "复查排期")
                .unwrap()
                .due,
            Some(at)
        );
    });
    click(cx, "全部 4");
    click(cx, "复查排期");
    click(cx, "截止时间");
    assert!(cx.debug_bounds("todo-dialog-body").is_none());
    click(cx, "选择时间");
    slide(cx, "hour-slider", 0, 23);
    slide(cx, "minute-slider", 0, 59);
    click(cx, "确定");
    let committed = load()
        .unwrap()
        .tasks
        .iter()
        .find(|t| t.title == "复查排期")
        .unwrap()
        .clone();
    assert_eq!(committed.due, Some(tomorrow * 1440));
    click(cx, "更多任务操作");
    click(cx, "编辑标题和备注");
    click(cx, "截止日期");
    click(cx, "选择时间");
    slide(cx, "hour-slider", 23, 23);
    slide(cx, "minute-slider", 59, 59);
    click(cx, "确定");
    click(cx, "保存");
    assert_eq!(
        load().unwrap().get(committed.id).unwrap().due,
        Some(tomorrow * 1440 + 1439)
    );
}

#[test]
fn clear_recognized_date_preserves_tags_and_cancel_keeps_the_draft() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(780.)));
    click(cx, "新建待办");
    cx.simulate_input("明天下午三点交稿 #工作");
    click(cx, "截止日期");
    let suggestion = cx.update(|_, cx| page.read(cx).form.picker.as_ref().unwrap().value);
    assert!(suggestion.is_some());
    click(cx, "选择时间");
    slide(cx, "minute-slider", 41, 59);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("date-picker").is_none());
    click(cx, "截止日期");
    cx.update(|_, cx| {
        assert_eq!(
            page.read(cx).form.picker.as_ref().unwrap().value,
            suggestion
        )
    });
    click(cx, "清除");
    click(cx, "确定");
    click(cx, "创建待办");
    let disk = load().unwrap();
    let t = disk.tasks.iter().find(|t| t.title == "交稿").unwrap();
    assert!(t.due.is_none());
    assert_eq!(t.tags, ["工作"]);
}

#[test]
fn quick_and_conversion_reuse_the_chosen_time_without_forcing_a_save() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Quick(0));
    cx.simulate_resize(size(px(490.), px(399.)));
    cx.simulate_input("准备验收");
    click(cx, "截止日期");
    let tomorrow = day(now()) + 1;
    click(cx, "明天");
    click(cx, "选择时间");
    slide(cx, "hour-slider", 6, 23);
    slide(cx, "minute-slider", 12, 59);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("date-picker").is_none());
    assert_eq!(load().unwrap().tasks.len(), 3);
    click(cx, "保存并继续");
    let at = tomorrow * 1440 + 372;
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.form.due.resolve(None), Some(at));
        assert_eq!(
            p.board
                .tasks
                .iter()
                .find(|t| t.title == "准备验收")
                .unwrap()
                .due,
            Some(at)
        );
    });
    paste(cx, "甲方确认\r\n乙方确认");
    click(cx, "整理后创建");
    click(cx, "按顺序做");
    // The two-line preview pushes the last row below the fold in Quick.
    let before = cx.debug_bounds("截止日期").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(px(5.), px(205.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-480.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let after = cx.debug_bounds("截止日期").unwrap();
    assert!(after.bottom() < px(354.), "{before:?} -> {after:?}");
    click(cx, "截止日期");
    click(cx, "清除");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("date-picker").is_none());
    click(cx, "截止日期");
    click(cx, "选择时间");
    click(cx, "增加分钟");
    click(cx, "确定");
    click(cx, "创建 2 项");
    let disk = load().unwrap();
    for title in ["甲方确认", "乙方确认"] {
        assert_eq!(
            disk.tasks.iter().find(|t| t.title == title).unwrap().due,
            Some(at + 1)
        );
    }
}

#[test]
fn batch_picker_only_changes_selected_deadlines_after_preview() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(720.)));
    click(cx, "全部 3");
    click(cx, "更多操作");
    click(cx, "多选任务");
    click(cx, "全选");
    click(cx, "批量整理");
    click(cx, "修改截止时间");
    click(cx, "明天");
    click(cx, "选择时间");
    slide(cx, "hour-slider", 13, 23);
    slide(cx, "minute-slider", 36, 59);
    click(cx, "预览改动");
    assert_eq!(load().unwrap().revision, 0);
    click(cx, "确认改动");
    let at = (day(now()) + 1) * 1440 + 13 * 60 + 36;
    cx.update(|_, cx| assert!(page.read(cx).board.tasks.iter().all(|t| t.due == Some(at))));
}

#[test]
fn picker_stays_in_small_windows_and_dismisses_without_touching_the_form() {
    for (surface, width, height) in [
        (Surface::Quick(0), 380., 316.),
        (Surface::Quick(0), 490., 399.),
        (Surface::Main, 680., 450.),
        (Surface::Main, 960., 640.),
    ] {
        fixture();
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, surface);
        cx.simulate_resize(size(px(width), px(height)));
        if surface == Surface::Main {
            click(cx, "新建待办");
        }
        cx.simulate_input("保留原文和日期");
        cx.run_until_parked();
        let body = cx.debug_bounds("todo-dialog-body").unwrap();
        if cx.debug_bounds("截止日期").unwrap().bottom() > body.bottom() {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(body.left() + px(4.), body.center().y),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-230.))),
                ..Default::default()
            });
            cx.run_until_parked();
        }
        let field = cx.debug_bounds("截止日期").unwrap();
        assert!(body.contains(&field.center()), "{width} {body:?} {field:?}");
        click(cx, "截止日期");
        let picker = cx.debug_bounds("date-picker").unwrap();
        assert!(
            picker.left() >= px(0.)
                && picker.right() <= px(width)
                && picker.top() >= px(0.)
                && picker.bottom() <= px(height),
            "{width} {picker:?}"
        );
        assert!(picker.contains(&cx.debug_bounds("明天").unwrap().center()));
        click(cx, "明天");
        click(cx, "选择时间");
        for key in ["hour-slider", "minute-slider", "确定"] {
            assert!(
                picker.contains(&cx.debug_bounds(key).unwrap().center()),
                "{width} {key}"
            );
        }
        cx.simulate_click(gpui::point(px(2.), px(12.)), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("date-picker").is_none());
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert_eq!(p.dialog, Some(Dialog::Compose));
            assert_eq!(p.form.due, editor::Deadline::Suggested);
            assert_eq!(p.form.title.read(cx).query(), "保留原文和日期");
        });
    }
}

#[test]
fn conversion_picker_does_not_cover_the_leave_confirmation() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1100.), px(900.)));
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.begin_import(
                runtime::Transfer {
                    text: "保留转入".into(),
                    source: "剪贴板".into(),
                    ..Default::default()
                },
                w,
                cx,
            )
        })
    });
    click(cx, "截止日期");
    click(cx, "明天");
    cx.update(|w, cx| page.update(cx, |p, cx| assert!(!p.can_leave(Leave::Close, w, cx))));
    cx.run_until_parked();
    assert!(cx.debug_bounds("date-picker").is_none());
    click(cx, "继续编辑");
    cx.update(|_, cx| assert!(page.read(cx).discard.is_none()));
    click(cx, "确定");
    click(cx, "创建 1 项");
    assert_eq!(
        load()
            .unwrap()
            .tasks
            .iter()
            .find(|t| t.title == "保留转入")
            .unwrap()
            .due,
        Some((day(now()) + 1) * 1440 + 1439)
    );
}
