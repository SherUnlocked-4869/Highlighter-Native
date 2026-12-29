//! Render the actual main window with in-memory inputs. Do not call Home::new,
//! navigate, show or refresh here. Those are native integration boundaries.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use highlighter_host::recording as record;
use highlighter_host::settings::search::default_settings;
use platform_win::locale::{Language, with_test_language};
use std::cell::RefCell;
mod transitions;
mod latency;

type Rect = Bounds<gpui::Pixels>;
thread_local! {
    static CONTROLS: RefCell<Option<Vec<(String, Rect)>>> = const { RefCell::new(None) };
    static WRAPPED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn measure_label(button: Div, name: String) -> Div {
    if !CONTROLS.with_borrow(Option::is_some) {
        return controls::tab_row(button);
    }
    controls::measured_tab_row(button, move |children| {
        // track() places the measuring canvas directly after the label.
        if let [text, area, ..] = children
            && text.size.width > px(0.)
            && (text.size.height > area.size.height + px(1.)
                || text.left() + px(1.) < area.left()
                || text.right() > area.right() + px(1.))
        {
            WRAPPED
                .with_borrow_mut(|lines| lines.push(format!("{name} text {text:?} in {area:?}")));
        }
    })
}

/// The absolute canvas occupies no space. Record every instance, including
/// repeated IDs within list rows, on the synthetic window only.
pub(super) fn track(button: Stateful<Div>, name: String) -> Stateful<Div> {
    if !CONTROLS.with_borrow(Option::is_some) {
        return button;
    }
    button.child(
        gpui::canvas(
            move |bounds, _, _| {
                CONTROLS.with_borrow_mut(|items| {
                    if let Some(items) = items {
                        items.push((name.clone(), bounds));
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

pub(super) fn compact_field(
    cx: &mut App,
    w: &mut Window,
    name: &'static str,
    value: &str,
) -> Entity<input::TextInput> {
    let field = input::field(cx, w, name, "", 0, value.to_owned());
    field.update(cx, |field, _| field.compact = true);
    field
}

pub(super) fn sample(w: &mut Window, cx: &mut Context<Home>) -> Home {
    let search = input::field(cx, w, "搜索功能或设置", "搜索功能或设置", 1, String::new());
    search.update(cx, |field, _| field.compact = true);
    let initial = Initial {
        favorites: Favorites::default(),
        general: general::General::synthetic(w, cx),
        capture_form: capture::CaptureForm::synthetic(w, cx),
        folders: [Folder::Export, Folder::History]
            .map(|kind| output::Output::synthetic(kind, w, cx)),
        double_copy: true,
        keep_shots: true,
        manual_selection: toolbar::Manual::synthetic(),
    };
    let mut home = Home::assemble(initial, search, cx.focus_handle(), w, cx);
    home.states = 64;
    home.keys.fill(1 << 33);
    home.rail_model = chrome::RailModel::Read(Some("synthetic model ".repeat(20)));
    home.prompts = Some(prompts::Prompts::from_settings(
        w,
        cx,
        Ok(Default::default()),
        None,
        false,
    ));
    home.clips = Some(history::Controls::from_policy(
        w,
        cx,
        ClipboardPolicy {
            options: 0,
            limits: Default::default(),
            storage: Default::default(),
            excluded: Vec::new(),
        },
    ));
    home.synthetic_bridge(w, cx);
    let owner = cx.weak_entity();
    home.about =
        Some(cx.new(|cx| about::Page::from_source(w, cx, owner.clone(), Ok(String::new()))));
    home.local_search = Some(cx.new(|cx| {
        local_search::Page::from_settings(
            w,
            cx,
            owner,
            default_settings(),
            |_, _| panic!("unexpected limit save"),
            |_, _| panic!("unexpected category save"),
        )
    }));
    home.models = Some(cx.new(|cx| models::Models::from_settings(w, cx, Ok(Default::default()))));
    home.video_page =
        Some(cx.new(|cx| {
            recording::Page::with_settings(w, cx, std::ptr::null_mut(), Default::default())
        }));
    home.shots = Some(cx.new(|cx| {
        let query = compact_field(cx, w, "搜索截图", "");
        shots::Gallery::empty(w, cx, None, query, 0)
    }));
    home.battery = Some(cx.new(battery::Page::new));
    home.usage = Some(cx.new(|cx| usage::Usage::new(w, cx)));
    home.todo = Some(cx.new(|cx| todo::Page::new(w, cx)));
    w.focus(&home.focus, cx);
    home
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<gpui::Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn search_window(app: &mut TestAppContext) -> (Entity<Home>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.update(|w, _| w.activate_window());
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    cx.update(|w, cx| w.focus(&home.read(cx).quick_focus[0].clone(), cx));
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("设置");
    cx.run_until_parked();
    (home, cx)
}

#[test]
fn tabbing_through_quick_actions_reveals_the_ends_and_leaves_modal_scroll_alone() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.update(|w, cx| {
        w.activate_window();
        w.focus(&home.read(cx).quick_focus[0].clone(), cx);
    });
    cx.run_until_parked();
    let scroll = cx.read(|cx| home.read(cx).settings_scroll().unwrap().clone());
    let max = scroll.max_offset().y;
    assert!(max > px(0.));
    let mut traveled = 0;
    for _ in 0..100 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        traveled += 1;
        if traveled <= 2 {
            let i = if traveled == 1 { 1 } else { FAVORITES_TAB };
            cx.update(|w, cx| assert!(home.read(cx).quick_focus[i].is_focused(w)));
        }
        if max + scroll.offset().y < px(28.) {
            break;
        }
    }
    assert!(
        max + scroll.offset().y < px(28.),
        "{:?} max={max:?}",
        scroll.offset()
    );
    let before = scroll.offset();
    let invoker = cx.update(|w, cx| w.focused(cx).unwrap());
    cx.update(|w, cx| home.update(cx, |h, cx| h.ask_delay(w, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("tab tab shift-tab escape");
    cx.run_until_parked();
    assert_eq!(scroll.offset(), before);
    cx.update(|w, _| assert!(invoker.is_focused(w)));
    cx.read(|cx| assert!(home.read(cx).delay.is_none()));
    for _ in 0..traveled {
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
    }
    cx.update(|w, cx| assert!(home.read(cx).quick_focus[0].is_focused(w)));
    // The heading above the tabs need not be scrolled into view.
    let tab = bounds(cx, "quick-tab-0");
    let visible = scroll.bounds();
    assert!(
        tab.top() >= visible.top() && tab.bottom() <= visible.bottom(),
        "tab={tab:?} visible={visible:?}"
    );
}

#[test]
fn search_pages_without_resetting_on_caret_changes_and_restores_focus() {
    let mut app = TestAppContext::single();
    let (home, cx) = search_window(&mut app);
    let list = bounds(cx, "home-search-results");
    let first = bounds(cx, "home-selected-hit");
    assert!(list.contains(&first.center()));
    let n = cx.read(|cx| home.read(cx).hits.len());
    assert!(n > search::RESULT_PAGE);
    cx.simulate_keystrokes("pagedown pagedown");
    cx.run_until_parked();
    let index = cx.read(|cx| home.read(cx).active);
    assert!(index >= search::RESULT_PAGE && index < n);
    let selected = bounds(cx, "home-selected-hit");
    assert!(
        list.contains(&selected.center()),
        "{selected:?} outside {list:?}"
    );
    cx.simulate_keystrokes("left right ctrl-k");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| home.read(cx).active), index);
    assert_eq!(bounds(cx, "home-selected-hit"), selected);
    cx.simulate_keystrokes("pageup pageup up");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| home.read(cx).active), n - 1);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| home.read(cx).active), 0);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-search-results").is_none());
    cx.update(|w, cx| {
        let h = home.read(cx);
        assert!(h.search.read(cx).query().is_empty() && h.hits.is_empty());
        assert!(h.quick_focus[0].is_focused(w));
    });
}

#[test]
fn search_hides_stale_hits_during_composition_and_resets_only_on_commit() {
    use gpui::EntityInputHandler;
    let mut app = TestAppContext::single();
    let (home, cx) = search_window(&mut app);
    let input = cx.read(|cx| home.read(cx).search.clone());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| home.read(cx).active), 1);
    cx.update(|w, cx| {
        input.update(cx, |v, cx| {
            v.replace_and_mark_text_in_range(Some(0..2), "jietu", Some(5..5), w, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-search-results").is_none());
    assert_eq!(cx.read(|cx| home.read(cx).active), 1);
    cx.update(|w, cx| {
        input.update(cx, |v, cx| {
            v.replace_text_in_range(None, "截图", w, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-selected-hit").is_some());
    cx.read(|cx| {
        let h = home.read(cx);
        assert_eq!(h.search_query, "截图");
        assert_eq!(h.active, 0);
        assert_eq!(h.result_limit, search::RESULT_PAGE);
    });
}

#[test]
fn every_page_fits_between_caption_navigation_and_status() {
    for (theme, contrast) in [(1, false), (2, false), (1, true), (2, true)] {
        let mut issues = std::collections::BTreeSet::new();
        let colors = contrast.then(|| crate::tones::Tones::sample_contrast(theme == 2));
        crate::tones::with_sample_colors(colors, || {
            for language in Language::ALL {
                with_test_language(language, || check_pages(language, theme, &mut issues));
            }
        });
        assert!(
            issues.is_empty(),
            "theme={theme}, contrast={contrast}\n{}",
            issues.into_iter().collect::<Vec<_>>().join("\n")
        );
    }
}

#[test]
fn a_long_model_name_never_hides_the_ocr_or_shortcut_status() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (_, cx) = app.add_window_view(|w, cx| {
                let mut h = sample(w, cx);
                // A completed synthetic read bypasses the lazy host lookup.
                h.rail_model = chrome::RailModel::Read(Some("test-model-".repeat(24)));
                h.models = None;
                h
            });
            for width in [680., 799., 800., 959., 960., 1024., 1440.] {
                cx.simulate_resize(size(px(width), px(450.)));
                cx.run_until_parked();
                let bar = bounds(cx, "home-status-rail");
                let ocr = bounds(cx, "home-status-文字识别");
                let model = bounds(cx, "home-status-模型");
                let keys = bounds(cx, "home-status-快捷键");
                assert!(
                    ocr.left() >= bar.left()
                        && ocr.right() <= model.left()
                        && model.right() <= keys.left()
                        && keys.right() <= bar.right()
                        && model.size.width >= px(30.),
                    "{language:?} {width} bar={bar:?} ocr={ocr:?} model={model:?} keys={keys:?}"
                );
            }
        });
    }
}

fn check_pages(language: Language, theme: u32, issues: &mut std::collections::BTreeSet<String>) {
    #[derive(Clone, Copy)]
    enum State {
        Default,
        Dashboard,
        Recording(u8),
    }
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(sample);
    let routes: Vec<_> = navigation::pages()
        .chain([
            (Route(0, 1), "桌面工具"),
            (Route(0, FAVORITES_TAB), "常用"),
            (Route(4, 1), "功能模型"),
        ])
        .map(|(route, label)| (route, label, State::Default))
        .chain([
            (Route(9, 0), "用量报表", State::Dashboard),
            (
                Route(11, 0),
                "准备中",
                State::Recording(record::PHASE_STARTING),
            ),
            (
                Route(11, 0),
                "录制中",
                State::Recording(record::PHASE_RECORDING),
            ),
            (
                Route(11, 0),
                "已暂停",
                State::Recording(record::PHASE_PAUSED),
            ),
            (
                Route(11, 0),
                "正在停止",
                State::Recording(record::PHASE_STOPPING),
            ),
        ])
        .collect();
    assert_eq!(routes.len(), 28);
    for (width, height) in [
        (680., 450.),
        (799., 600.),
        (800., 450.),
        (959., 620.),
        (960., 620.),
        (1024., 730.),
        (1440., 900.),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        let rail = navigation::sidebar_width(width);
        for compact in [false, true] {
            for &(Route(page, tab), label, state) in &routes {
                CONTROLS.set(Some(Vec::new()));
                cx.update(|_, cx| {
                    home.update(cx, |home, cx| {
                        home.page = page;
                        home.tab = tab;
                        if page == 4 {
                            home.models.as_ref().unwrap().update(cx, |m, cx| {
                                m.synthetic_features(tab == 1);
                                cx.notify();
                            });
                        }
                        if page == 9 {
                            home.usage.as_ref().unwrap().update(cx, |u, cx| {
                                u.synthetic_dashboard(matches!(state, State::Dashboard));
                                cx.notify();
                            });
                        }
                        if page == 11 {
                            let phase = match state {
                                State::Recording(phase) => phase,
                                _ => record::PHASE_IDLE,
                            };
                            home.video_page.as_ref().unwrap().update(cx, |v, cx| {
                                v.synthetic_phase(phase);
                                cx.notify();
                            });
                        }
                        home.general.appearance.compact = compact;
                        home.general.appearance.theme = theme;
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                let controls = CONTROLS.take().unwrap();
                assert_eq!(general::is_dark(), theme == 2);
                assert_eq!(general::compact(), compact);
                let tones = general::colors();
                assert_eq!(
                    tones.dark_caption().is_none(),
                    crate::tones::high_contrast()
                );
                assert_eq!(rgb(0xffffff), gpui::rgb(tones.surface));
                assert_eq!(rgb(0x637486), gpui::rgb(tones.secondary));
                assert_eq!(rgb(0xb42318), gpui::rgb(tones.danger));
                if page == 11 {
                    let expected = match state {
                        State::Recording(record::PHASE_STOPPING) => "record-stopping",
                        State::Recording(_) => "record-stop",
                        _ => "record-start",
                    };
                    assert!(
                        controls.iter().any(|(name, _)| name == expected),
                        "missing {expected}"
                    );
                }
                for issue in WRAPPED.take() {
                    issues.insert(format!("{language:?} {label} {width} {issue}"));
                }
                let title = bounds(cx, "home-titlebar");
                let pane = bounds(cx, "home-pane");
                let body = bounds(cx, "home-page");
                let search = bounds(cx, "home-search-box");
                let minimize = bounds(cx, "minimize");
                let close = bounds(cx, "close-home");
                if search.right() > minimize.left()
                    || minimize.right() > close.left()
                    || close.right() > title.right()
                {
                    issues.insert(format!(
                        "{language:?} {label} {width} title {search:?} {minimize:?} {close:?}"
                    ));
                }
                if let Some(back) = cx.debug_bounds("home-back")
                    && (back.right() > search.left()
                        || cx
                            .debug_bounds("open-nav")
                            .is_some_and(|nav| nav.right() > back.left()))
                {
                    issues.insert(format!(
                        "{language:?} {label} {width} back {back:?} search {search:?}"
                    ));
                }
                for (i, (name, rect)) in controls.iter().enumerate() {
                    if rect.top() < body.top() {
                        continue;
                    }
                    if rect.left() < body.left()
                        || rect.right() > body.right()
                        || rect.size.width <= px(5.)
                        || rect.size.height <= px(5.)
                    {
                        issues.insert(format!(
                            "{language:?} {label} {width} {name} {rect:?} in {body:?}"
                        ));
                    }
                    for (other, b) in &controls[..i] {
                        if name == other && rect == b {
                            continue;
                        }
                        let overlap = rect.intersect(b);
                        if overlap.size.width > px(1.) && overlap.size.height > px(1.) {
                            issues.insert(format!("{language:?} {label} {width} {name} {rect:?} overlaps {other} {b:?}"));
                        }
                    }
                }
                assert!(
                    pane.left() >= px(rail) && pane.right() <= px(width),
                    "{label} {width} {pane:?}"
                );
                assert_eq!(title.bottom(), pane.top(), "{label} {width}");
                assert!(
                    body.left() >= pane.left() && body.right() <= pane.right(),
                    "{label} {width} {body:?} in {pane:?}"
                );
                assert!(
                    body.top() >= pane.top()
                        && body.bottom() <= pane.bottom()
                        && body.size.height > px(300.),
                    "{label} {width} {body:?} in {pane:?}"
                );
                if rail > 0. {
                    let nav = bounds(cx, "home-nav");
                    assert_eq!(nav.size.width, px(rail));
                    assert!(nav.right() <= pane.left());
                }
                if matches!(page, 0 | 3 | 4) && !(page == 3 && tab == 2) {
                    let bar = bounds(cx, "home-status-rail");
                    assert!(
                        body.bottom() <= bar.top() && bar.bottom() <= pane.bottom(),
                        "{label} {width}"
                    );
                }
                cx.update(|_, cx| {
                    if let Some(scroll) = home.read(cx).settings_scroll() {
                        assert!(
                            scroll.max_offset().x <= px(1.),
                            "horizontal scroll in {label} at {width}: {:?}",
                            scroll.max_offset()
                        );
                    }
                });
            }
        }
    }
}
