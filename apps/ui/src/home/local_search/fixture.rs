//! In-memory settings, hand-fed status and no Everything or registry calls.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use platform_win::locale::{Language, with_test_language};
use std::cell::RefCell;

thread_local! {
    static WRITES: RefCell<Vec<u32>> = const {RefCell::new(Vec::new())};
}

fn save_limit(_: &SearchSettings, value: u32) -> Option<u32> {
    WRITES.with_borrow_mut(|writes| writes.push(value));
    (value != 444).then_some(value)
}

fn window(app: &mut TestAppContext) -> (Entity<Page>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(|w, cx| {
        // TestPlatform only delivers blur callbacks for an active test window.
        w.activate_window();
        let mut h = crate::home::fixture::sample(w, cx);
        let owner = cx.weak_entity();
        let p = cx.new(|cx| {
            Page::from_settings(
                w,
                cx,
                owner,
                search_settings::default_settings(),
                save_limit,
            )
        });
        h.page = 10;
        h.local_search_scroll = p.read(cx).scroll_handle();
        h.local_search = Some(p);
        h
    });
    cx.simulate_resize(size(px(680.), px(900.)));
    cx.run_until_parked();
    (
        cx.read(|cx| home.read(cx).local_search.clone().unwrap()),
        cx,
    )
}

fn edit(page: &Entity<Page>, cx: &mut VisualTestContext, value: &str, key: &str) {
    let input = cx.read(|cx| page.read(cx).max_results.clone());
    cx.update(|w, cx| {
        input.update(cx, |f, cx| {
            f.focus_and_select_all(w, cx);
            f.replace_all(value, w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

#[test]
fn invalid_limit_does_not_write_escape_restores_and_enter_saves_exactly_once() {
    let mut app = TestAppContext::single();
    let (page, cx) = window(&mut app);
    WRITES.take();
    edit(&page, cx, "15.9", "enter");
    assert!(cx.debug_bounds("local-search-limit-error").is_some());
    cx.update(|w, cx| assert!(page.read(cx).max_results.focus_handle(cx).is_focused(w)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("local-search-limit-error").is_none());
    edit(&page, cx, "140", "escape");
    cx.read(|cx| assert_eq!(page.read(cx).max_results.read(cx).query(), "600"));
    edit(&page, cx, "100", "enter");
    edit(&page, cx, "100", "enter");
    edit(&page, cx, "444", "enter");
    assert_eq!(WRITES.take(), [100, 444]);
    cx.read(|cx| {
        let p = page.read(cx);
        assert_eq!(p.settings.max_results, 100);
        assert_eq!(p.max_results.read(cx).query(), "444");
        assert_eq!(p.limit_error, Some(SAVE_ERROR));
    });
    edit(&page, cx, "", "tab");
    assert!(WRITES.take().is_empty());
    assert!(cx.debug_bounds("local-search-limit-error").is_some());
}

#[test]
fn save_receipt_stays_inside_the_window_without_moving_downstream_controls() {
    let mut app = TestAppContext::single();
    let (page, cx) = window(&mut app);
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.status = Some(host_search::Status {
                running: false,
                ipc_available: false,
                db_loaded: false,
                query_answered: false,
                version: None,
                instance: None,
                probe_total: 0,
                bundled_available: false,
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let help = cx.debug_bounds("local-search-help").unwrap();
    let scroll = cx.read(|cx| page.read(cx).scroll_handle());
    let max = scroll.max_offset();
    assert!(max.y > px(0.));
    edit(&page, cx, "200", "enter");
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert_eq!(p.settings.max_results, 200);
        assert!(p.save_receipt().unwrap().view(w, cx).is_some());
    });
    let receipt = cx.debug_bounds("save-confirmed").unwrap();
    assert!(
        receipt.top() > px(0.) && receipt.bottom() <= px(450.),
        "{receipt:?}"
    );
    assert_eq!(cx.debug_bounds("local-search-help"), Some(help));
    assert_eq!(scroll.max_offset(), max);
    cx.update(|w, _| {
        scroll.set_offset(gpui::point(px(0.), -max.y));
        w.refresh();
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("save-confirmed"), Some(receipt));
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.receipt.clear();
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("save-confirmed"), None);
    assert_eq!(scroll.max_offset(), max);
}

#[test]
fn first_probe_and_all_following_statuses_keep_the_same_form_origin() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = window(&mut app);
            for width in [680., 800., 960., 1440.] {
                cx.simulate_resize(size(px(width), px(900.)));
                let controls = [
                    "local-search-check",
                    "open-local-search",
                    "local-search-add",
                ];
                let mut initial = None;
                for phase in 0..=5 {
                    cx.update(|_, cx| {
                        page.update(cx, |p, cx| {
                            p.checking = phase == 0;
                            p.status = (phase != 0).then_some(host_search::Status {
                                running: phase >= 3,
                                ipc_available: phase >= 4,
                                db_loaded: phase == 5,
                                query_answered: phase >= 4,
                                version: Some("1.5.0.1234".into()),
                                instance: None,
                                probe_total: 0,
                                bundled_available: phase >= 2,
                            });
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    let next = controls.map(|name| cx.debug_bounds(name).unwrap());
                    assert_eq!(
                        *initial.get_or_insert(next),
                        next,
                        "{language:?} width={width} phase={phase}"
                    );
                }
            }
        });
    }
}

#[test]
fn refreshing_keeps_settings_errors_and_controls_in_place() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = window(&mut app);
            for bundled_available in [false, true] {
                cx.update(|_, cx| {
                    page.update(cx, |p, cx| {
                        p.status = Some(host_search::Status {
                            running: false,
                            ipc_available: false,
                            db_loaded: false,
                            query_answered: false,
                            version: None,
                            instance: None,
                            probe_total: 0,
                            bundled_available,
                        });
                        p.message = Some("至少保留一个分类".to_owned());
                        p.limit_error = Some(INVALID_LIMIT);
                        p.checking = false;
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                let controls = [
                    "local-search-check",
                    "local-search-limit",
                    "local-search-add",
                    "local-search-help",
                ];
                let before = controls.map(|name| {
                    cx.debug_bounds(name)
                        .unwrap_or_else(|| panic!("missing {name}"))
                });
                cx.update(|_, cx| {
                    page.update(cx, |p, cx| {
                        assert!(p.begin_check());
                        assert!(!p.begin_check());
                        assert_eq!(p.message.as_deref(), Some("至少保留一个分类"));
                        assert_eq!(p.limit_error, Some(INVALID_LIMIT));
                        assert_eq!(
                            p.status.as_ref().unwrap().bundled_available,
                            bundled_available
                        );
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                assert_eq!(before, controls.map(|name| cx.debug_bounds(name).unwrap()));
            }
        });
    }
}
