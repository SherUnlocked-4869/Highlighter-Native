//! GPUI TestPlatform only. Run via tools/test-todo-ui.ps1 -Suite Search.
//! No window installation, settings store, Everything query or shell icons.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::{fs, path::PathBuf};

const JSON: &str = r#"{"a":100,"a":100}"#;
const WIDTH: f32 = 620.;
const HEIGHT: f32 = 420.;

// Keep the real version checks and asynchronous preview reader, but only on
// two files created inside this invocation's isolated Cargo workspace.
struct Samples(PathBuf);

impl Samples {
    fn new() -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            ".tmp-search-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let samples = Self(dir);
        for side in ["left", "right"] {
            let folder = samples.0.join(side);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("合同.json"), JSON).unwrap();
        }
        samples
    }

    fn row(&self, side: &str) -> SearchItem {
        let folder = self.0.join(side);
        SearchItem {
            name: "合同.json".into(),
            full_path: folder.join("合同.json").to_str().unwrap().to_owned(),
            path: folder.to_str().unwrap().to_owned(),
            extension: "json".into(),
            is_folder: false,
            size: JSON.len() as u64,
            modified_at: 0,
            highlighted_name: String::new(),
            highlighted_path: String::new(),
        }
    }

    fn panel<'a>(
        &self,
        app: &'a mut TestAppContext,
    ) -> (Entity<Search>, &'a mut VisualTestContext) {
        app.update(|cx| {
            input::bind(cx);
            cx.set_reduce_motion(true);
        });
        let rows = vec![self.row("left"), self.row("right")];
        let (view, cx) = app.add_window_view(move |w, cx| {
            let mut s = Search::panel(Palette::load(w), search_settings::default_settings(), w, cx);
            w.focus(&s.input.focus_handle(cx), cx);
            s.keyword = "合同".into();
            input::sync_text(&s.input, &s.keyword, w, cx);
            s.result_keyword = Some(s.keyword.clone());
            s.icons = Rc::new(HashMap::from([("ext:json".into(), None)]));
            s.active = Some(0);
            s.total = rows.len() as u32;
            s.visible = rows.len();
            s.results = Rc::new(rows);
            s
        });
        cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
        cx.run_until_parked();
        (view, cx)
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        for side in ["left", "right"] {
            let folder = self.0.join(side);
            let _ = fs::remove_file(folder.join("合同.json"));
            let _ = fs::remove_dir(folder);
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn center(cx: &mut VisualTestContext, id: &'static str) -> gpui::Point<gpui::Pixels> {
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    assert!(
        b.size.width > px(4.)
            && b.size.height > px(4.)
            && b.left() >= px(0.)
            && b.top() >= px(0.)
            && b.right() <= px(WIDTH)
            && b.bottom() <= px(HEIGHT),
        "{id}: {b:?}"
    );
    b.center()
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = center(cx, id);
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

fn key(cx: &mut VisualTestContext, key: &str) {
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

fn held(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_event(KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
}

fn query_focused(view: &Entity<Search>, cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.input.focus_handle(cx).is_focused(w));
        assert_eq!(s.input.read(cx).query(), "合同");
        assert!(s.status_task.is_none() && s.icon_tasks.is_empty());
    });
}

fn service(ready: bool) -> Status {
    Status {
        running: true,
        ipc_available: true,
        db_loaded: ready,
        query_answered: ready,
        version: Some("1.2.3".into()),
        instance: None,
        probe_total: 0,
        bundled_available: false,
    }
}

#[test]
fn opening_keeps_the_initial_answer_and_only_slow_checks_show_progress() {
    let samples = Samples::new();
    let mut app = TestAppContext::single();
    let (panel, cx) = samples.panel(&mut app);
    let buttons = |cx: &mut VisualTestContext| {
        [
            "search-query-box",
            "search-recheck",
            "search-path",
            "search-sort",
        ]
        .map(|id| cx.debug_bounds(id).unwrap())
    };
    let initial = buttons(cx);
    let hint = "search-service-checking";
    cx.update(|w, cx| {
        panel.update(cx, |s, cx| {
            assert!(s.begin_status_check(cx));
            assert!(!s.begin_status_check(cx));
            s.accept_status(service(true), false, cx);
            assert!(s.initial_activation);
            s.on_activate(w, cx);
            assert!(!s.initial_activation);
            assert!(!s.status_busy && s.status_task.is_none());
            assert_eq!(s.status.as_ref(), Some(&service(true)));
        });
    });
    cx.run_until_parked();
    query_focused(&panel, cx);
    for elapsed in [149, 151] {
        cx.update(|_, cx| {
            panel.update(cx, |s, cx| {
                assert!(s.begin_status_check(cx));
                assert_eq!(s.status.as_ref(), Some(&service(true)));
            });
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(elapsed));
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds(hint).is_some(), elapsed > 150);
        assert_eq!(buttons(cx), initial);
        cx.update(|_, cx| panel.update(cx, |s, cx| s.accept_status(service(true), false, cx)));
        cx.run_until_parked();
        assert!(cx.debug_bounds(hint).is_none());
        assert_eq!(buttons(cx), initial);
        query_focused(&panel, cx);
    }
}

#[test]
fn identical_service_retries_do_not_redraw_or_keep_the_checking_timer_alive() {
    let samples = Samples::new();
    let mut app = TestAppContext::single();
    let (panel, cx) = samples.panel(&mut app);
    cx.update(|_, cx| {
        panel.update(cx, |s, cx| {
            assert!(s.begin_status_check(cx));
            s.accept_status(service(false), true, cx);
            assert!(s.status_text(false).1);
        });
    });
    cx.run_until_parked();
    let notifications = Rc::new(std::cell::Cell::new(0));
    let _observer = cx.update(|_, cx| {
        let count = notifications.clone();
        cx.observe(&panel, move |_, _| count.set(count.get() + 1))
    });
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_millis(800));
        cx.update(|_, cx| panel.update(cx, |s, cx| s.accept_status(service(false), true, cx)));
        cx.run_until_parked();
    }
    assert_eq!(notifications.get(), 0);
    cx.update(|_, cx| panel.update(cx, |s, cx| s.accept_status(service(true), false, cx)));
    cx.run_until_parked();
    assert_eq!(notifications.get(), 1);
    assert!(cx.debug_bounds("search-service-checking").is_none());
    query_focused(&panel, cx);
}

#[test]
fn query_and_footer_targets_stay_in_place_for_empty_busy_long_count_and_error() {
    use platform_win::locale::{Language, with_test_language};
    let samples = Samples::new();
    let mut issues = Vec::new();
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (view, cx) = samples.panel(&mut app);
            let data = cx.read(|cx| view.read(cx).results.clone());
            for width in [620., 739., 740., 781., 782., 840., 911., 912., 1100.] {
                cx.simulate_resize(size(px(width), px(HEIGHT)));
                let mut initial = None;
                for phase in 0..6 {
                    cx.update(|w, cx| {
                        view.update(cx, |s, cx| {
                            // Check both button labels when the initial service
                            // probe returns with the field still empty.
                            let empty = matches!(phase, 0 | 4 | 5);
                            s.status = (phase != 0).then(|| service(phase != 4));
                            s.status_busy = phase == 0;
                            s.keyword = if empty {
                                String::new()
                            } else {
                                "合同".into()
                            };
                            input::sync_text(&s.input, &s.keyword, w, cx);
                            s.searching = phase == 1;
                            s.results = if empty {
                                Rc::default()
                            } else {
                                data.clone()
                            };
                            s.visible = s.results.len();
                            s.total = if phase == 2 {
                                u32::MAX
                            } else {
                                s.visible as u32
                            };
                            s.error = (phase == 3).then(|| "Test error ".repeat(32));
                            s.active = (!s.results.is_empty()).then_some(0);
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    let [field, bar, status, refresh, path, sort] = [
                        "search-query-box",
                        "search-footer",
                        "search-service-status",
                        "search-recheck",
                        "search-path",
                        "search-sort",
                    ]
                    .map(|id| {
                        cx.debug_bounds(id)
                            .unwrap_or_else(|| panic!("missing {id}"))
                    });
                    let stable = *initial.get_or_insert([field, bar, refresh, path, sort])
                        == [field, bar, refresh, path, sort];
                    if !stable
                        || status.size.width < px(112.)
                        || status.top() < bar.top()
                        || status.bottom() > bar.bottom()
                        || status.right() > refresh.left()
                        || refresh.right() > path.left()
                        || path.right() > sort.left()
                        || sort.right() > bar.right()
                        || status.right() > path.left()
                        || bar.right() > px(width)
                        || bar.bottom() > px(HEIGHT)
                    {
                        issues.push(format!("{language:?} {width} {phase} stable={stable} status={:?} path={:?} sort={:?}",status.size.width,path.left(),sort.right()));
                    }
                }
            }
        });
    }
    assert!(issues.is_empty(), "{}", issues.join("\n"));
}

fn stage_two(view: &Entity<Search>, cx: &mut VisualTestContext) {
    query_focused(view, cx);
    key(cx, "ctrl-shift-a");
    click(cx, "local-search-stage-1");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.shelf.entries.len(), 2, "{:?}", s.error);
        for (entry, item) in s.shelf.entries.iter().zip(s.results.iter()) {
            assert_eq!(entry.path, item.full_path);
        }
    });
    click(cx, "shelf-toggle");
    center(cx, "shelf-names");
}

#[test]
fn changing_the_basket_cancels_a_held_result_action() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    let at = center(cx, "local-search-stage-1");
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    key(cx, "ctrl-shift-a");
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.shelf.entries.len(), 1);
        assert_eq!(s.shelf.entries[0].path, s.results[0].full_path);
    });
    key(cx, "down");
    key(cx, "ctrl-shift-a");
    click(cx, "shelf-toggle");
    click(cx, "shelf-remove-0");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.shelf.entries.len(), 1);
        assert_eq!(s.shelf.entries[0].path, s.results[1].full_path);
    });
    click(cx, "shelf-clear");
    assert!(cx.debug_bounds("shelf-toggle").is_none());
    query_focused(&view, cx);
}

#[test]
fn review_trial_restore_and_two_escape_layers_leave_original_files() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    stage_two(&view, cx);
    click(cx, "shelf-names");
    click(cx, "same-name-0");
    center(cx, "name-row-1-true");
    cx.simulate_input("临时.json");
    assert!(cx.debug_bounds("same-name-0").is_none());
    key(cx, "up");
    center(cx, "name-row-0-true");
    key(cx, "down");
    click(cx, "restore-name");
    center(cx, "same-name-0");
    key(cx, "escape");
    query_focused(&view, cx);
    center(cx, "shelf-names");
    key(cx, "escape");
    query_focused(&view, cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.shelf.open() && s.names.is_none() && s.reclaim_task.is_none());
        assert_eq!(s.shelf.entries.len(), 2);
        for (entry, item) in s.shelf.entries.iter().zip(s.results.iter()) {
            assert_eq!(entry.path, item.full_path);
            assert_eq!(fs::read_to_string(&item.full_path).unwrap(), JSON);
        }
    });
}

#[test]
fn pending_restore_cannot_reset_a_different_row() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    stage_two(&view, cx);
    click(cx, "shelf-names");
    cx.simulate_input("临时.json");
    key(cx, "down");
    let at = center(cx, "restore-name");
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    key(cx, "up");
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    center(cx, "name-row-0-true");
    assert!(cx.debug_bounds("same-name-0").is_none());
    click(cx, "restore-name");
    center(cx, "same-name-0");
}

#[test]
fn name_review_blocks_copy_cut_and_multiline_paste_in_the_test_clipboard() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    stage_two(&view, cx);
    click(cx, "shelf-names");
    let lines = "甲\r\n乙";
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(lines.into())));
    for keys in ["ctrl-c", "ctrl-x", "ctrl-v"] {
        key(cx, keys);
        center(cx, "same-name-0");
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some(lines)
            )
        });
    }
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("试填.json".into())));
    key(cx, "ctrl-v");
    assert!(cx.debug_bounds("same-name-0").is_none());
    key(cx, "escape");
    click(cx, "shelf-names");
    center(cx, "same-name-0");
}

#[test]
fn review_wraps_to_the_last_name_and_exposes_its_collision_target() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    let paths: Vec<_> = (0..128)
        .map(|i| format!(r"C:\合成\{i}\合同.json"))
        .collect();
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_names(&paths, w, cx)));
    cx.run_until_parked();
    key(cx, "up");
    center(cx, "name-row-127-true");
    click(cx, "same-name-127");
    center(cx, "name-row-0-true");
    key(cx, "escape");
    query_focused(&view, cx);
}

#[test]
fn tab_and_activation_keys_clear_the_query_and_return_to_the_field() {
    for activation in ["enter", "space"] {
        let files = Samples::new();
        let mut app = TestAppContext::single();
        let (view, cx) = files.panel(&mut app);
        // Keep the fixture disconnected from shell activation and Everything.
        view.update_in(cx, |s, _, cx| {
            s.active = None;
            s.results = Rc::default();
            s.total = 0;
            s.visible = 0;
            cx.notify();
        });
        cx.run_until_parked();
        key(cx, "tab");
        cx.update(|w, cx| assert!(!view.read(cx).input.focus_handle(cx).is_focused(w)));
        key(cx, "shift-tab");
        query_focused(&view, cx);
        key(cx, "tab");
        key(cx, activation);
        // GPUI activates a focusable click target on a matching release.
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(activation).unwrap(),
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            let s = view.read(cx);
            assert!(s.input.focus_handle(cx).is_focused(w), "{activation}");
            assert!(s.input.read(cx).query().is_empty(), "{activation}");
            assert!(s.preview.is_none() && s.status_task.is_none() && s.icon_tasks.is_empty());
        });
    }
}

#[test]
fn holding_space_does_not_close_the_just_opened_preview() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    key(cx, "space");
    center(cx, "preview-layout");
    held(cx, "space");
    center(cx, "preview-layout");
    key(cx, "space");
    cx.update(|_, cx| assert!(view.read(cx).preview.is_none()));
    query_focused(&view, cx);
}

#[test]
fn holding_escape_after_find_does_not_dismiss_the_preview() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    key(cx, "space");
    key(cx, "ctrl-f");
    center(cx, "preview-end-find");
    key(cx, "escape");
    held(cx, "escape");
    center(cx, "preview-layout");
    key(cx, "escape");
    held(cx, "escape");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.preview.is_none() && s.reclaim_task.is_none());
    });
    query_focused(&view, cx);
}

#[test]
fn json_find_tracks_raw_and_formatted_text_and_restores_query_focus() {
    let files = Samples::new();
    let mut app = TestAppContext::single();
    let (view, cx) = files.panel(&mut app);
    key(cx, "space");
    center(cx, "preview-layout");
    key(cx, "ctrl-f");
    cx.simulate_input(":100");
    center(cx, "find-0-of-2");
    click(cx, "preview-next");
    center(cx, "find-1-of-2");
    key(cx, "escape");
    query_focused(&view, cx);
    click(cx, "preview-layout");
    click(cx, "preview-find");
    cx.simulate_input(":100");
    center(cx, "find-0-of-0");
    key(cx, "ctrl-f");
    cx.simulate_input(": 100");
    center(cx, "find-0-of-2");
    click(cx, "preview-end-find");
    click(cx, "preview-layout");
    key(cx, "escape");
    query_focused(&view, cx);
    cx.update(|_, cx| assert!(view.read(cx).preview.is_none()));
}
