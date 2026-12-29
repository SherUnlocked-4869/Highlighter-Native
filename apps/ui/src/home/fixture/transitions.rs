//! Frame boundaries matter here. Do not advance TestPlatform's frame clock
//! between the action and the first assertion.
use super::*;
use std::collections::BTreeMap;
mod dashboard;
mod host;
mod popups;

#[test]
fn delayed_preferences_create_one_ready_window_with_the_requested_page() {
    let app = TestAppContext::single();
    let (tx, rx) = async_channel::bounded(1);
    let _opening = app.update(|cx| {
        input::bind(cx);
        let display = cx.primary_display().unwrap();
        let preferences = cx.background_spawn(async move { rx.recv().await.unwrap() });
        open_when_ready(cx, display, preferences, |w, cx, route| {
            let mut home = sample(w, cx);
            home.page = Home::requested_page(route).unwrap().0;
            home
        })
    });
    app.run_until_parked();
    assert!(app.windows().is_empty());
    tx.try_send(((1024, 730), OPEN_GALLERY)).unwrap();
    app.run_until_parked();
    assert_eq!(app.windows().len(), 1);
    let window = app.windows()[0];
    app.update(|cx| {
        window
            .update(cx, |_, w, cx| {
                let home = w.root::<Home>().unwrap().unwrap();
                assert_eq!(home.read(cx).page, 6);
            })
            .unwrap();
    });
    for (command, expected) in [
        (OPEN_MODELS, 4),
        (OPEN_RECORDING, 11),
        (OPEN_RECORDED, 11),
        (OPEN_TODO, TODO_PAGE),
        (OPEN_TODO_ITEM, TODO_PAGE),
    ] {
        assert_eq!(Home::requested_page(command).unwrap().0, expected);
    }
    assert!(Home::requested_page(0).is_none());
}

#[test]
fn static_forms_do_not_replay_content_effects_on_return() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.update(|w, cx| {
        w.activate_window();
        home.read(cx)
            .usage
            .clone()
            .unwrap()
            .update(cx, |u, _| u.synthetic_dashboard(true));
    });
    cx.run_until_parked();
    let mut issues = Vec::new();
    for (Route(page, tab), label) in navigation::pages() {
        cx.update(|_, cx| {
            home.update(cx, |h, cx| {
                h.page = page;
                h.tab = tab;
                cx.notify();
            })
        });
        cx.run_until_parked();
        CONTROLS.set(Some(Vec::new()));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        let repeats: Vec<_> = CONTROLS
            .take()
            .unwrap()
            .into_iter()
            .filter(|(id, _)| id != "home-back")
            .map(|(id, _)| id)
            .collect();
        if !repeats.is_empty() {
            issues.push((label, repeats.len(), repeats[0].clone()));
        }
    }
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn moving_the_nav_indicator_reuses_the_page_until_its_content_changes() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    for page in [7, 3] {
        CONTROLS.set(Some(Vec::new()));
        cx.update(|_, cx| {
            home.update(cx, |h, cx| {
                h.page = page;
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(CONTROLS.take().unwrap().len() > 1);
    }
    let viewport = bounds(cx, "home-page");
    let form = painted_in(cx, viewport);
    CONTROLS.set(Some(Vec::new()));
    let animations = cx.update(|w, cx| w.simulate_next_frame(cx));
    cx.run_until_parked();
    assert!(animations > 0);
    let repeats = CONTROLS.take().unwrap();
    // The caption's Back button belongs to the window, not the form.
    assert!(
        repeats.iter().all(|(id, _)| id == "home-back"),
        "{repeats:?}"
    );
    assert_eq!(form, painted_in(cx, viewport));
    // A real edit to the same controller still needs a new layout.
    CONTROLS.set(Some(Vec::new()));
    cx.update(|_, cx| {
        home.update(cx, |h, cx| {
            h.general.appearance.compact = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(CONTROLS.take().unwrap().len() > 1);
    assert_ne!(form, surfaces(cx));
}

#[test]
fn hovering_between_nav_items_does_not_lay_out_the_form() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.update(|w, cx| {
        w.activate_window();
        home.update(cx, |h, cx| {
            h.page = 3;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let items = ["nav-item-0", "nav-item-1", "nav-item-2"].map(|id| bounds(cx, id).center());
    cx.simulate_mouse_move(items[0], None, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| home.read(cx).pointed), Some(("nav", 0)));
    CONTROLS.set(Some(Vec::new()));
    for i in [1, 2, 0, 2, 1] {
        cx.simulate_mouse_move(items[i], None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| home.read(cx).pointed), Some(("nav", i)));
    }
    let repeats = CONTROLS.take().unwrap();
    assert!(
        repeats.iter().all(|(id, _)| id == "home-back"),
        "{repeats:?}"
    );
}

#[test]
fn reused_buttons_hit_the_current_page_and_open_a_fresh_draft() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    for (page, tab) in [(6, 0), (0, FAVORITES_TAB)] {
        cx.update(|_, cx| {
            home.update(cx, |h, cx| {
                h.page = page;
                h.tab = tab;
                cx.notify();
            })
        });
        cx.run_until_parked();
    }
    let edit = bounds(cx, "edit-favorites");
    for _ in 0..3 {
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    cx.simulate_click(edit.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.read(|cx| home.read(cx).favorite_draft.is_some()));
    assert!(cx.debug_bounds("edit-favorites").is_none());
}

#[test]
fn refresh_does_not_report_a_recording_error_or_a_proxy_command() {
    use highlighter_host::proxy::{Action, Status};
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (home, cx) = app.add_window_view(sample);
            cx.simulate_resize(size(px(680.), px(450.)));
            let running = Some(Status::Running {
                port: 8080,
                lan: false,
            });
            cx.update(|_, cx| {
                home.update(cx, |h, cx| {
                    assert_eq!(
                        h.synthetic_recording_action(false, true),
                        ("正在读取…", false)
                    );
                    assert_eq!(
                        h.synthetic_recording_action(true, false),
                        ("无法读取录制状态", false)
                    );
                    h.tab = 1;
                    h.synthetic_proxy(None, Some(Action::Status));
                    assert_eq!(h.bridge_action(), ("正在读取…", false));
                    h.synthetic_proxy(running, None);
                    assert_eq!(h.bridge_stop_enabled(), Some(true));
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let stop = bounds(cx, "stop-active-proxy");
            cx.update(|_, cx| {
                home.update(cx, |h, cx| {
                    h.synthetic_proxy(running, Some(Action::Status));
                    assert_eq!(h.bridge_action(), ("停止翻译代理", false));
                    assert_eq!(h.bridge_stop_enabled(), Some(false));
                    cx.notify();
                })
            });
            cx.run_until_parked();
            assert_eq!(stop, bounds(cx, "stop-active-proxy"));
            cx.update(|_, cx| {
                home.update(cx, |h, cx| {
                    h.synthetic_proxy(running, Some(Action::Stop));
                    assert_eq!(h.bridge_action(), ("正在切换…", false));
                    h.page = PROXY_PAGE;
                    h.tab = 0;
                    h.synthetic_proxy(None, Some(Action::Status));
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let anchors = ["proxy-local", "proxy-copy"];
            let loading = anchors.map(|name| bounds(cx, name));
            for (state, request) in [
                (Some(Status::Idle), None),
                (running, None),
                (running, Some(Action::Status)),
            ] {
                cx.update(|_, cx| {
                    home.update(cx, |h, cx| {
                        h.synthetic_proxy(state, request);
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                assert_eq!(
                    loading,
                    anchors.map(|name| bounds(cx, name)),
                    "{language:?}"
                );
            }
        });
    }
}

fn quick_frame(
    home: &Entity<Home>,
    cx: &mut VisualTestContext,
    tab: usize,
    ready: bool,
) -> BTreeMap<String, Rect> {
    CONTROLS.set(Some(Vec::new()));
    cx.update(|_, cx| {
        home.update(cx, |h, cx| {
            h.tab = tab;
            h.states = if ready { 64 } else { 0 };
            h.settings_sync = refresh::SettingsSync::synthetic_reading(!ready);
            h.models = None;
            h.rail_model = if ready {
                chrome::RailModel::Read(Some("test-model-".repeat(12)))
            } else {
                chrome::RailModel::Loading
            };
            h.capture_form.ocr.checking = !ready;
            for (i, key) in h.keys.iter_mut().enumerate() {
                *key = if ready { (1 << 33) | 65 } else { 0 };
                h.key_labels[i] = if i % 2 == 0 {
                    "Ctrl+Shift+F10"
                } else {
                    "Ctrl+Alt+S"
                }
                .into();
            }
            cx.notify();
        });
    });
    cx.run_until_parked();
    CONTROLS
        .take()
        .unwrap()
        .into_iter()
        .filter(|(id, _)| id.starts_with("quick-"))
        .collect()
}

#[test]
fn quick_actions_and_status_columns_stay_put_when_the_host_answers() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (home, cx) = app.add_window_view(sample);
            let mut issues = Vec::new();
            for width in [680., 800., 959., 960., 1024., 1440.] {
                cx.simulate_resize(size(px(width), px(730.)));
                cx.run_until_parked();
                for tab in [0, 1, FAVORITES_TAB] {
                    let first = quick_frame(&home, cx, tab, false);
                    let status = [
                        "home-status-文字识别",
                        "home-status-模型",
                        "home-status-快捷键",
                    ];
                    let before = status.map(|id| bounds(cx, id).origin);
                    let last = quick_frame(&home, cx, tab, true);
                    let after = status.map(|id| bounds(cx, id).origin);
                    assert!(!first.is_empty());
                    if first != last {
                        let delta = first
                            .iter()
                            .filter_map(|(id, r)| {
                                Some(f32::from(last.get(id)?.top() - r.top()).abs())
                            })
                            .fold(0_f32, f32::max);
                        issues.push(format!("{width} tab {tab} buttons, max dy {delta}"));
                    }
                    if before != after {
                        issues.push(format!("{width} tab {tab} status {before:?} -> {after:?}"));
                    }
                }
            }
            assert!(
                issues.is_empty(),
                "{language:?} {} changes: {:?}",
                issues.len(),
                &issues[..issues.len().min(6)]
            );
        });
    }
}

// TestPlatform records the painted geometry and color before rasterization.
// Exclude the rail, the title bar and small moving highlights. When data is
// unchanged, the large solid surfaces in the page must already be final.
fn surfaces(cx: &mut VisualTestContext) -> Vec<(Bounds<gpui::ScaledPixels>, gpui::Hsla)> {
    let page = bounds(cx, "home-page");
    painted_in(cx, page)
}

fn painted_in(
    cx: &mut VisualTestContext,
    page: Rect,
) -> Vec<(Bounds<gpui::ScaledPixels>, gpui::Hsla)> {
    cx.update(|w, _| {
        let scale = w.scale_factor();
        let rect = page.scale(scale);
        w.painted_quads()
            .into_iter()
            .filter(|q| {
                rect.contains(&q.bounds.center())
                    && q.bounds.size.width.0 >= 108. * scale
                    && q.bounds.size.height.0 >= 24. * scale
            })
            .filter_map(|q| {
                let fill = q.background.as_solid()?;
                (fill.a > 0.).then_some((q.bounds, fill))
            })
            .collect()
    })
}

#[test]
fn all_page_surfaces_have_their_final_contrast_and_geometry_on_entry() {
    let mut failures = Vec::new();
    let mut visits = 0;
    for (width, theme) in [(680., 1), (1024., 2)] {
        let mut app = TestAppContext::single();
        app.update(|cx| input::bind(cx));
        let (home, cx) = app.add_window_view(sample);
        cx.simulate_resize(size(px(width), px(600.)));
        cx.update(|w, _| w.activate_window());
        cx.run_until_parked();
        let routes: Vec<_> = navigation::pages().collect();
        assert_eq!(routes.len(), 20);
        // Visit once in each direction, starting with a different page.
        for &(Route(page, tab), label) in routes.iter().rev().chain(routes.iter().skip(1)) {
            cx.update(|w, cx| {
                assert!(w.is_window_active());
                cx.set_reduce_motion(false);
                home.update(cx, |h, cx| {
                    h.page = page;
                    h.tab = tab;
                    h.general.appearance.theme = theme;
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let first = surfaces(cx);
            assert!(!first.is_empty(), "{width} {label}");
            cx.update(|w, cx| {
                cx.set_reduce_motion(true);
                w.simulate_next_frame(cx);
                w.refresh();
            });
            cx.run_until_parked();
            let settled = surfaces(cx);
            if first != settled {
                let change = first
                    .iter()
                    .zip(&settled)
                    .find(|(a, b)| a != b)
                    .map(|(a, b)| (a.1.a, b.1.a));
                failures.push(format!("{width} {label} {change:?}"));
            }
            visits += 1;
        }
    }
    assert_eq!(visits, 78);
    assert!(
        failures.is_empty(),
        "{} of {visits}: {failures:?}",
        failures.len()
    );
}

#[test]
fn a_search_hit_is_in_view_on_the_first_frame_and_does_not_scroll_again() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (home, cx) = app.add_window_view(sample);
            for width in [680., 960., 1440.] {
                cx.simulate_resize(size(px(width), px(450.)));
                cx.run_until_parked();
                let scroll = cx.update(|w, cx| {
                    home.update(cx, |h, cx| {
                        h.page = 3;
                        h.tab = 0;
                        let scroll = h.settings_scroll().unwrap().clone();
                        scroll.set_offset(Default::default());
                        h.highlight_hit(3, 0, "水印不透明度", w, cx);
                        scroll
                    })
                });
                cx.run_until_parked();
                let rect = bounds(cx, "capture-input-水印不透明度");
                cx.update(|w, cx| {
                    let field = home
                        .read(cx)
                        .capture_form
                        .input_for("水印不透明度")
                        .unwrap();
                    assert!(field.focus_handle(cx).is_focused(w));
                });
                let viewport = scroll.bounds();
                let at = scroll.offset();
                assert!(
                    rect.top() >= viewport.top() && rect.bottom() <= viewport.bottom(),
                    "{language:?} {width}: {rect:?} outside {viewport:?}, offset {at:?}"
                );
                cx.update(|w, cx| w.simulate_next_frame(cx));
                cx.run_until_parked();
                assert_eq!(scroll.offset(), at);
                assert_eq!(bounds(cx, "capture-input-水印不透明度"), rect);
                // A user scroll after the jump must not be undone by a repaint.
                cx.update(|w, _| {
                    scroll.set_offset(Default::default());
                    w.refresh();
                });
                cx.run_until_parked();
                assert_eq!(scroll.offset().y, px(0.));
            }
        });
    }
}

#[test]
fn a_deferred_report_hit_waits_for_its_own_layout_and_never_moves_a_new_page() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(680.), px(450.)));
    let (usage, scroll) = cx.update(|w, cx| {
        home.update(cx, |h, cx| {
            h.page = 9;
            let usage = h.usage.clone().unwrap();
            h.usage_scroll = usage.read(cx).scroll_handle();
            usage.update(cx, |u, cx| {
                u.synthetic_loading();
                u.focus_hit("模型单价", w, cx);
            });
            cx.notify();
            (usage, h.usage_scroll.clone())
        })
    });
    cx.run_until_parked();
    assert_eq!(scroll.offset().y, px(0.));
    assert!(cx.debug_bounds("usage-pricing-toggle").is_none());
    cx.update(|_, cx| {
        usage.update(cx, |u, cx| {
            u.synthetic_dashboard(true);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let target = bounds(cx, "usage-pricing-toggle");
    assert!(scroll.bounds().contains(&target.center()), "{target:?}");
    let at = scroll.offset();
    assert!(at.y < px(0.));
    cx.update(|_, cx| {
        home.update(cx, |h, cx| {
            h.page = 0;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let first = bounds(cx, "quick-tab-0");
    cx.update(|w, cx| w.simulate_next_frame(cx));
    cx.run_until_parked();
    assert_eq!(first, bounds(cx, "quick-tab-0"));
    assert_eq!(at, scroll.offset());
}
