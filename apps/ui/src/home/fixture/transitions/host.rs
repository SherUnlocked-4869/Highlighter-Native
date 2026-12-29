use super::*;

#[test]
fn unconfirmed_settings_never_paint_a_false_switch_or_accept_edits() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(false);
            });
            let (home, cx) = app.add_window_view(sample);
            cx.simulate_resize(size(px(800.), px(600.)));
            cx.update(|w, _| w.activate_window());
            for (page, placeholder, name) in [
                (STARTUP_PAGE, "pending-游戏模式", "游戏模式"),
                (1, "pending-启用自动划词", "启用自动划词"),
                (2, "pending-启用剪贴板历史", "启用剪贴板历史"),
            ] {
                CONTROLS.set(Some(Vec::new()));
                cx.update(|_, cx| {
                    home.update(cx, |h, cx| {
                        h.page = page;
                        h.tab = 0;
                        h.states = 0;
                        h.settings_sync = refresh::SettingsSync::synthetic_reading(true);
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                let pending = bounds(cx, placeholder);
                assert!(!CONTROLS.take().unwrap().iter().any(|(id, _)| id == name));
                let clip_row = (page == 2).then(|| bounds(cx, "clip-option-1"));
                if page == 2 {
                    assert!(cx.debug_bounds("save-clips").is_none());
                }
                cx.simulate_click(pending.center(), Default::default());
                cx.run_until_parked();
                CONTROLS.set(Some(Vec::new()));
                cx.update(|_, cx| {
                    home.update(cx, |h, cx| {
                        assert!(h.message.is_none() && h.draft.is_none());
                        h.states = 64 | 128 | (1 << 8) | (1 << 16);
                        h.settings_sync = Default::default();
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                let controls = CONTROLS.take().unwrap();
                assert!(cx.debug_bounds(placeholder).is_none());
                if let Some(row) = clip_row {
                    assert_eq!(row, bounds(cx, "clip-option-1"), "{language:?}");
                    assert!(cx.debug_bounds("save-clips").is_some());
                } else {
                    let field = controls.iter().find(|(id, _)| id == name).unwrap().1;
                    assert_eq!(pending.center(), field.center(), "{language:?} {name}");
                }
            }
        });
    }
}

#[test]
fn shortcut_rows_are_present_but_read_only_until_the_first_snapshot() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (home, cx) = app.add_window_view(sample);
            let first = "shortcut-key-4"; // CAPTURE
            for width in [680., 800., 960., 1300.] {
                cx.simulate_resize(size(px(width), px(540.)));
                cx.run_until_parked();
                let mut anchor = None;
                for (ready, reading) in [(false, true), (false, false), (true, false)] {
                    cx.update(|_, cx| {
                        home.update(cx, |h, cx| {
                            h.tab = SHORTCUTS_TAB;
                            h.states = if ready { 64 } else { 0 };
                            h.settings_sync = refresh::SettingsSync::synthetic_reading(reading);
                            h.message = None;
                            h.keys.fill(if ready { 1 << 33 } else { 0 });
                            h.key_labels.fill("未设置".into());
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    let key = bounds(cx, first);
                    let position = (key.right(), key.top());
                    assert_eq!(
                        *anchor.get_or_insert(position),
                        position,
                        "{language:?} {width}"
                    );
                    assert!(bounds(cx, "home-page").contains(&key.center()));
                    if !ready {
                        cx.simulate_click(key.center(), Default::default());
                        cx.simulate_mouse_down(
                            key.center(),
                            MouseButton::Right,
                            Default::default(),
                        );
                        cx.simulate_mouse_up(key.center(), MouseButton::Right, Default::default());
                        cx.run_until_parked();
                        cx.read(|cx| {
                            let h = home.read(cx);
                            assert!(h.recording.is_none() && h.message.is_none());
                            assert!(h.keys.iter().all(|key| *key == 0));
                        });
                    }
                }
                let issues = bounds(cx, "shortcut-issues").center();
                cx.simulate_click(issues, Default::default());
                cx.run_until_parked();
                assert!(cx.read(|cx| home.read(cx).shortcut_issues));
                cx.update(|_, cx| {
                    home.update(cx, |h, cx| {
                        h.states = 0;
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                assert!(cx.debug_bounds(first).is_none());
                cx.update(|_, cx| {
                    home.update(cx, |h, cx| {
                        h.shortcut_issues = false;
                        cx.notify();
                    })
                });
            }
        });
    }
}

#[test]
fn host_warnings_keep_the_page_anchor_and_retry_targets_clear() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (home, cx) = app.add_window_view(sample);
            for width in [680., 799., 800., 960., 1440.] {
                cx.simulate_resize(size(px(width), px(450.)));
                cx.run_until_parked();
                let mut anchor = None;
                for (flags, error, reading) in [
                    (0, false, false),
                    (128, false, false),
                    (TRAY_UNAVAILABLE, false, false),
                    (TRAY_UNAVAILABLE | 128, false, false),
                    (TRAY_UNAVAILABLE | TRAY_PENDING, true, true),
                    (TRAY_UNAVAILABLE, true, false),
                    (0, false, false),
                ] {
                    cx.update(|_, cx| {
                        home.update(cx, |h, cx| {
                            h.tab = 0;
                            h.states = 64 | flags;
                            h.message = error.then_some(refresh::UNAVAILABLE);
                            h.settings_sync = refresh::SettingsSync::synthetic_reading(reading);
                            if !error {
                                h.receipt.confirm("快捷键已更新", cx);
                            }
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    let body = bounds(cx, "home-page");
                    let rail = bounds(cx, "home-status-rail");
                    let tab = bounds(cx, "quick-tab-0");
                    assert_eq!(
                        *anchor.get_or_insert(tab),
                        tab,
                        "{language:?} width={width} flags={flags}"
                    );
                    assert!(body.size.height > px(150.) && body.bottom() <= rail.top());
                    if !error {
                        assert!(bounds(cx, "save-confirmed").bottom() <= body.bottom());
                    }
                    let mut bottom = body.bottom();
                    for (name, expected) in [
                        (
                            "tray-retry",
                            flags & TRAY_UNAVAILABLE != 0 && flags & TRAY_PENDING == 0,
                        ),
                        ("open-game-settings", flags & 128 != 0),
                        ("retry-host", error),
                    ] {
                        let button = cx.debug_bounds(name);
                        assert_eq!(button.is_some(), expected, "{name}");
                        if let Some(rect) = button {
                            assert!(
                                rect.top() >= bottom
                                    && rect.bottom() <= rail.top()
                                    && rect.left() >= rail.left()
                                    && rect.right() <= rail.right(),
                                "{language:?} {width} {name} {rect:?} {body:?} {rail:?}"
                            );
                            bottom = rect.bottom();
                        }
                    }
                }
            }
        });
    }
}
