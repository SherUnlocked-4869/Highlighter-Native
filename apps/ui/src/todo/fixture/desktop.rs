use super::*;

#[test]
fn conversion_caption_reaches_windows_only_for_tool_windows() {
    for surface in [Surface::Import, Surface::Main] {
        fixture();
        let mut app = TestAppContext::single();
        let (page, cx) = panel(&mut app, surface);
        cx.simulate_resize(if surface == Surface::Main {
            size(px(1100.), px(740.))
        } else {
            size(px(436.), px(360.))
        });
        cx.update(|w, cx| {
            page.update(cx, |p, cx| {
                p.begin_import(
                    runtime::Transfer {
                        source: "划词".into(),
                        text: "准备样品".into(),
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let title = cx.debug_bounds("conversion-title").unwrap();
        assert!(title.size.width > px(240.) && title.size.height >= px(36.));
        assert!(title.right() <= cx.debug_bounds("关闭").unwrap().left());
        let result = cx.update(|w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button: MouseButton::Left,
                    position: title.center(),
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            )
        });
        assert_eq!(result.propagate, surface == Surface::Import);
        cx.simulate_mouse_up(title.center(), MouseButton::Left, Default::default());
        cx.update(|_, cx| assert!(page.read(cx).editor.is_some()));
    }
}

#[test]
fn widget_handoff_does_not_block_drafting_or_submit_a_duplicate() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    let (release, gate) = async_channel::bounded(1);
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            p.request_widget(async move { gate.recv().await.unwrap() }, w, cx);
            p.request_widget(async { panic!("duplicate widget request") }, w, cx);
        })
    });
    click(cx, "新建待办");
    cx.simulate_input("保持响应");
    cx.update(|_, cx| assert!(page.read(cx).widget.opening));
    release.try_send(Err("托盘暂时无响应，请稍后重试")).unwrap();
    cx.run_until_parked();
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert!(!p.widget.opening);
            assert!(p.error.is_some());
            assert_eq!(p.form.title.read(cx).query(), "保持响应");
            p.request_widget(async { Ok(()) }, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert!(!page.read(cx).widget.opening));
}

#[test]
fn desktop_settings_are_independent_of_tasks_and_guard_unsaved_text() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Widget);
    cx.simulate_resize(size(px(300.), px(224.)));
    click(cx, "小窗设置");
    for key in [
        "0%",
        "15%",
        "30%",
        "45%",
        "60%",
        "贴边收起",
        "恢复默认",
        "返回待办",
    ] {
        let b = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            b.right() <= px(300.) && b.bottom() <= px(224.) && b.size.width >= px(24.),
            "{key} {b:?}"
        );
    }
    click(cx, "60%");
    click(cx, "贴边收起");
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert_eq!(p.widget.options.transparency, 60);
            assert!((p.widget.alpha() - 0.4).abs() < 0.01);
            assert!(p.widget.options.tuck);
            assert!(!widget::preview_fold(p, w, cx));
            assert!(p.undo.is_none());
            assert_eq!(p.board.revision, 0);
        })
    });
    click(cx, "返回待办");
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            input::sync_text(&p.inline, "保留草稿", w, cx);
            w.focus(&p.focus, cx);
            assert!(!widget::preview_fold(p, w, cx));
            input::sync_text(&p.inline, "", w, cx);
            assert!(widget::preview_fold(p, w, cx));
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("待录入").is_none());
    let grip = cx.debug_bounds("展开小窗").unwrap();
    let mark = cx.debug_bounds("widget-grip-mark").unwrap();
    assert_eq!(grip.size, size(px(12.), px(60.)));
    assert_eq!(mark.size, size(px(3.), px(30.)));
    assert!(grip.contains(&mark.center()) && grip.right() == px(300.));
    click(cx, "展开小窗");
    cx.update(|_, cx| assert!(!page.read(cx).widget.folded()));
    click(cx, "小窗设置");
    click(cx, "恢复默认");
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            input::sync_text(&p.inline, "仍在输入", w, cx);
            assert!(!p.can_leave(Leave::Close, w, cx));
            assert_eq!(p.discard, Some(Leave::Close));
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.discard.is_none());
        assert!(p.widget.settings);
        assert_eq!(p.inline.read(cx).query(), "仍在输入");
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.widget.options, runtime::WidgetOptions::default());
        assert!(!p.widget.settings);
        assert_eq!(p.widget.alpha(), 1.);
        assert_eq!(p.board.revision, 0);
    });
}
