//! GPUI TestPlatform only. No launch(), listener, session pipe, archive,
//! user settings, OS clipboard or paste destination. All input is synthetic.
use super::*;
use gpui::{ClipboardItem, Pixels, TestAppContext, VisualTestContext};
use std::time::Duration;

thread_local! {
    static EXCLUDE_UNKNOWN: Cell<bool> = const { Cell::new(false) };
    static LAST_PRIVATE: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(super) fn policy() -> prefs::ClipboardPolicy {
    prefs::ClipboardPolicy {
        options: prefs::TEXT,
        limits: Default::default(),
        storage: Default::default(),
        excluded: if EXCLUDE_UNKNOWN.get() {
            vec!["excluded.exe".into()]
        } else {
            vec![]
        },
    }
}

// Only the native boundary changes. Mouse-down capture, release, async
// preparation, selection and policy checks still run in Panel.
pub(super) struct CopyTarget;

impl CopyTarget {
    pub(super) fn capture(w: &Window) -> Result<Self, &'static str> {
        Self.verify(w)?;
        Ok(Self)
    }

    pub(super) fn verify(&self, w: &Window) -> Result<(), &'static str> {
        w.is_window_active()
            .then_some(())
            .ok_or("inactive test window")
    }

    pub(super) fn panel_active(&self, w: &Window) -> bool {
        w.is_window_active()
    }
}

pub(super) fn prepare(content: &Content) -> Result<String, &'static str> {
    let Content::Text(text) = content else {
        panic!("unexpected nontext transfer")
    };
    Ok(text.clone())
}

pub(super) fn publish(
    text: String,
    target: &CopyTarget,
    w: &Window,
    private: bool,
    cx: &App,
) -> Result<Option<native::Published>, &'static str> {
    target.verify(w)?;
    LAST_PRIVATE.set(Some(private));
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    // TestPlatform never owns a Win32 receipt or a paste destination.
    Ok(None)
}

const SENTINEL: &str = "synthetic unrelated clipboard";
// The merge footer reuses the single-record task button's tab stop.
const COMPARE: &str = "clip-Todo";

fn panel<'a>(
    app: &'a mut TestAppContext,
    text: &[&str],
    width: f32,
    height: f32,
) -> (Entity<Panel>, &'a mut VisualTestContext) {
    EXCLUDE_UNKNOWN.set(false);
    LAST_PRIVATE.set(None);
    app.update(|cx| {
        bind_panel(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(SENTINEL.to_owned()));
    });
    let (view, cx) = app.add_window_view(|w, cx| {
        let mut panel = Panel::new(w, cx);
        let mut first = None;
        for t in text.iter().rev() {
            first = Some(panel.history.add((*t).to_owned()).unwrap());
        }
        panel.refresh(first, cx);
        panel
    });
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    cx.update(|w, cx| {
        assert!(w.is_window_active());
        assert_eq!(view.read(cx).rows.len(), text.len());
    });
    (view, cx)
}

#[test]
fn image_menu_first_frame_is_opaque_and_keyboard_dismissal_preserves_the_tile() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &[], 640., 450.);
    cx.update(|_, cx| {
        cx.set_reduce_motion(false);
        view.update(cx, |p, cx| {
            let bitmap = formats::Bitmap::from_session_pixels(4, 4, vec![40; 64]).unwrap();
            let id = p
                .history
                .insert(Item::new(Content::Image(bitmap)).unwrap())
                .unwrap();
            p.refresh(Some(id), cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tile = bounds(cx, "clip-image-tile");
    for cancel in ["escape", "click-outside"] {
        cx.simulate_mouse_down(tile.center(), MouseButton::Right, Default::default());
        cx.simulate_mouse_up(tile.center(), MouseButton::Right, Default::default());
        cx.run_until_parked();
        let menu = bounds(cx, "clip-image-menu");
        assert_eq!(crate::popup_fixture::fills(cx, menu), vec![1.]);
        let selected = cx.read(|cx| view.read(cx).selected);
        for (input, active) in [("up", 2), ("down", 0), ("tab", 1), ("end", 2), ("home", 0)] {
            key(cx, input);
            cx.read(|cx| {
                let p = view.read(cx);
                assert_eq!(p.menu.unwrap().active, active, "{input}");
                assert_eq!(p.selected, selected);
            });
        }
        let next = bounds(cx, "clip-image-action-1");
        cx.simulate_mouse_move(next.center(), None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).menu.unwrap().active), 1);
        assert_eq!(bounds(cx, "clip-image-menu"), menu);
        if cancel == "escape" {
            key(cx, "escape");
        } else {
            cx.simulate_click(gpui::point(px(8.), px(8.)), Default::default());
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("clip-image-menu").is_none());
        assert!(crate::popup_fixture::fills(cx, menu).is_empty());
        assert_eq!(bounds(cx, "clip-image-tile"), tile);
        assert_eq!(clipboard(cx), SENTINEL);
    }
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
}

fn key(cx: &mut VisualTestContext, keys: &'static str) {
    // The convenience helper dispatches key-down only. GPUI buttons also
    // require a matching key-up in the same focus generation.
    for key in keys.split_whitespace() {
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
        cx.run_until_parked();
    }
}

fn bounds(cx: &mut VisualTestContext, id: &'static str) -> Bounds<Pixels> {
    let rect = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    let size = cx.update(|w, _| w.viewport_size());
    assert!(
        rect.size.width > px(3.)
            && rect.size.height > px(3.)
            && rect.top() >= px(0.)
            && rect.left() >= px(0.)
            && rect.right() <= size.width + px(1.)
            && rect.bottom() <= size.height + px(1.),
        "{id} {rect:?} in {size:?}"
    );
    rect
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = bounds(cx, id).center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

fn width_of(cx: &mut VisualTestContext, label: &'static str, font_size: f32) -> Pixels {
    let text = tr(label);
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font("Segoe UI Variable Text"),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    cx.update(|w, _| {
        w.text_system()
            .shape_line(text.into(), px(font_size), &[run], None)
            .width
    })
}

#[test]
fn translated_filters_and_footer_fit_before_and_after_breakpoints() {
    let mut issues = Vec::new();
    for language in locale::Language::ALL {
        locale::with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (view, cx) = panel(&mut app, &["Synthetic item"], 380., 420.);
            for compact in [false, true] {
                cx.update(|w, cx| {
                    view.update(cx, |v, cx| {
                        if compact {
                            v.history.pin(v.selected.unwrap());
                        }
                        Palette::preview(
                            highlighter_host::settings::Appearance {
                                compact,
                                radius: 8,
                                accent: 0x155fb0,
                                theme: if compact { 2 } else { 1 },
                            },
                            w,
                        );
                        cx.notify();
                    })
                });
                for width in [
                    380., 431., 432., 471., 472., 499., 500., 519., 520., 550., 551., 552., 620.,
                    647., 648., 800.,
                ] {
                    cx.simulate_resize(size(px(width), px(420.)));
                    cx.run_until_parked();
                    let footer = bounds(cx, "clip-actions");
                    let todo = bounds(cx, "clip-Todo");
                    assert!(footer.contains(&todo.center()));
                    let mut measured = vec![("clip-Todo", todo)];
                    for (id, label, fs, border) in [
                        ("clip-Category", "全部", 12., 22.),
                        ("clip-chip-文本", "文本", 12., 22.),
                        ("clip-chip-链接", "链接", 12., 22.),
                        ("clip-chip-图片", "图片", 12., 22.),
                        ("clip-chip-文件", "文件", 12., 22.),
                        (
                            "clip-Pinned",
                            locale::pick("置顶", "Pinned", "置頂"),
                            12.,
                            34.,
                        ),
                        ("clip-Copy", "复制", 12.5, 0.),
                        ("clip-Paste", "粘贴", 12.5, 0.),
                        ("clip-Preview", "查看全文", 12.5, 0.),
                        (
                            "clip-Pin",
                            if compact { "取消置顶" } else { "置顶" },
                            12.5,
                            0.,
                        ),
                        ("clip-Remove", "删除", 12.5, 0.),
                        ("clip-Clear", "清空普通记录", 10.5, 16.),
                    ] {
                        let rect = cx
                            .debug_bounds(id)
                            .unwrap_or_else(|| panic!("missing {id}"));
                        for (other, area) in &measured {
                            let overlap = rect.intersect(area);
                            if overlap.size.width > px(1.) && overlap.size.height > px(1.) {
                                issues.push(format!("{language:?} {width} {id} overlaps {other}"));
                            }
                        }
                        measured.push((id, rect));
                        if rect.right() > px(width)
                            || rect.left() < px(0.)
                            || rect.bottom() > px(420.)
                        {
                            issues.push(format!("{language:?} {width} {id} outside {rect:?}"));
                        }
                        let insets = if border == 0. {
                            if width < 432. { 12. } else { 20. }
                        } else if fs == 12. && width < 432. {
                            border - 8.
                        } else {
                            border
                        };
                        let expected = width_of(cx, label, fs) + px(insets);
                        if rect.size.width + px(1.) < expected {
                            issues.push(format!(
                                "{language:?} {width} {id} {:?} need {expected:?}",
                                rect.size.width
                            ));
                        }
                    }
                }
            }
        });
    }
    assert!(issues.is_empty(), "{}", issues.join("\n"));
}

fn compare(view: &Entity<Panel>, cx: &mut VisualTestContext) {
    // Stop::Todo has a different action outside the merge selection screen.
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(!p.merge.as_ref().unwrap().reviewing());
    });
    click(cx, COMPARE);
}

fn pair(view: &Entity<Panel>, cx: &mut VisualTestContext, expected: [&str; 2]) {
    cx.update(|_, cx| {
        let p = view.read(cx);
        let mode = p.merge.as_ref().unwrap();
        assert_eq!(mode.shown_pair(), Some(expected));
        assert!(p.pending_copy.is_none() && !p.publishing);
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn compare_reverses_only_the_view_and_preserves_order_on_exit() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["A B\none", "A\tB\ntwo"], 380., 420.);
    click(cx, "clip-Merge");
    key(cx, "space down space");
    compare(&view, cx);
    pair(&view, cx, ["A·B⟨LF⟩", "A⇥B⟨LF⟩"]);
    assert!(bounds(cx, "diff-left").bottom() <= bounds(cx, "diff-right").top());
    click(cx, "clip-MergeSpace");
    pair(&view, cx, ["A⇥B⟨LF⟩", "A·B⟨LF⟩"]);
    click(cx, "clip-MergeComma");
    pair(&view, cx, ["A\tB\n", "A B\n"]);
    key(cx, "right");
    pair(&view, cx, ["two", "one"]);
    key(cx, "ctrl-enter ctrl-c");
    pair(&view, cx, ["two", "one"]);
    cx.simulate_resize(size(px(720.), px(500.)));
    cx.run_until_parked();
    assert!(bounds(cx, "diff-left").right() <= bounds(cx, "diff-right").left());
    key(cx, "escape");
    cx.update(|w, cx| {
        let p = view.read(cx);
        let m = p.merge.as_ref().unwrap();
        assert!(!m.reviewing());
        assert_eq!(m.number(p.rows[0]), Some(1));
        assert_eq!(m.number(p.rows[1]), Some(2));
        assert_eq!(p.nav.focused(w), Some(Stop::History));
    });
    compare(&view, cx);
    pair(&view, cx, ["A·B⟨LF⟩", "A⇥B⟨LF⟩"]);
    click(cx, "clip-MergeBack");
    key(cx, "escape");
    cx.update(|w, cx| {
        let p = view.read(cx);
        assert!(p.merge.is_none());
        assert_eq!(p.selected, Some(p.rows[0]));
        assert_eq!(p.nav.focused(w), Some(Stop::History));
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn reverse_pick_order_keyboard_compare_and_blur_do_not_publish_text() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["alpha", "beta", "gamma"], 404., 500.);
    key(cx, "ctrl-m down space up space");
    bounds(cx, COMPARE);
    key(cx, "tab");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Todo)));
    key(cx, "enter");
    pair(&view, cx, ["beta", "alpha"]);
    key(cx, "tab space");
    pair(&view, cx, ["alpha", "beta"]);
    cx.deactivate_window();
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.merge.is_none());
        assert!(p.pending_copy.is_none() && !p.publishing);
    });
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn local_date_can_copy_only_the_conversion_or_selected_original() {
    const DATE: &str = "2026-12-31T18:30Z";
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &[DATE], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    cx.update(|_, cx| assert!(view.read(cx).sheet.converting_time()));
    key(cx, "ctrl-enter ctrl-shift-c");
    assert_eq!(clipboard(cx), SENTINEL);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30 +08:00");
    assert_eq!(LAST_PRIVATE.get(), Some(false));
    key(cx, "ctrl-c");
    assert_eq!(clipboard(cx), DATE);
    key(cx, "escape");
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.preview && !p.sheet.converting_time());
        assert_eq!(p.selected_text().as_deref(), Some(DATE));
    });
    key(cx, "escape");
    cx.update(|_, cx| assert!(!view.read(cx).preview));
}

#[test]
fn double_click_unix_value_then_switch_units_without_copying_the_record() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800 extra words"], 380., 420.);
    key(cx, "ctrl-p");
    let rect = bounds(cx, "clip-detail-text");
    let at = rect.origin + gpui::point(px(12.), px(8.));
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Default::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    assert!(cx.debug_bounds("clip-Moment").is_none());
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).selected_text().as_deref(), Some("1798741800")));
    click(cx, "clip-Moment");
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
    click(cx, "clip-UnixSeconds");
    cx.update(|_, cx| {
        let scroll = view.read(cx).nav.scroll.bounds();
        assert!(scroll.size.height >= px(19.), "text viewport {scroll:?}");
    });
    click(cx, "clip-Copy");
    click(cx, "clip-Paste");
    key(cx, "ctrl-enter");
    assert_eq!(clipboard(cx), SENTINEL);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00 +08:00");
    click(cx, "clip-UnixMillis");
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "1970-01-22 周四 03:39:01.800 +08:00");
    click(cx, "clip-MomentClose");
    key(cx, "ctrl-c");
    assert_eq!(clipboard(cx), "1798741800");
}

#[test]
fn keyboard_focus_follows_moment_and_never_falls_through_to_paste() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC"], 404., 500.);
    key(cx, "ctrl-p ctrl-a tab");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Moment)));
    key(cx, "enter");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::MomentCopy)));
    key(cx, "ctrl-enter");
    assert_eq!(clipboard(cx), SENTINEL);
    key(cx, "shift-enter");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30 +08:00");
    assert_eq!(LAST_PRIVATE.get(), Some(true));
    cx.update(|_, cx| assert_eq!(view.read(cx).status, "已复制并标记跳过历史"));
    key(cx, "escape");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::Moment)));
}

#[test]
fn changed_shift_or_focus_after_mouse_down_cannot_commit_a_time_copy() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC"], 404., 500.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    let at = bounds(cx, "clip-MomentCopy").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::shift());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    key(cx, "tab");
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn new_exclusion_revokes_both_the_comparison_and_a_previously_armed_copy() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30 UTC", "second"], 404., 500.);
    key(cx, "ctrl-m space down space");
    compare(&view, cx);
    cx.update(|_, cx| assert!(view.read(cx).merge.as_ref().unwrap().reviewing()));
    EXCLUDE_UNKNOWN.set(true);
    click(cx, "clip-MergeSpace");
    cx.update(|_, cx| assert!(!view.read(cx).merge.as_ref().unwrap().reviewing()));
    assert_eq!(clipboard(cx), SENTINEL);
    EXCLUDE_UNKNOWN.set(false);
    key(cx, "escape ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    let at = bounds(cx, "clip-MomentCopy").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_some()));
    EXCLUDE_UNKNOWN.set(true);
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).pending_copy.is_none()));
    assert_eq!(clipboard(cx), SENTINEL);
}

fn check_source_line(view: &Entity<Panel>, cx: &mut VisualTestContext) {
    bounds(cx, "clip-MomentCopy");
    let line = bounds(cx, "clip-detail-text");
    let (scroll, list) = cx.update(|_, cx| {
        let p = view.read(cx);
        (p.nav.scroll.bounds(), p.list.viewport_bounds())
    });
    let viewport = scroll.intersect(&list);
    assert!(
        line.top() >= viewport.top() && line.bottom() <= viewport.bottom() + px(1.),
        "line {line:?} viewport {scroll:?} list {list:?}"
    );
}

#[test]
fn a_millisecond_conversion_keeps_the_first_line_visible_at_minimum_size() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800123", "other row"], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    click(cx, "clip-UnixMillis");
    check_source_line(&view, cx);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00.123 +08:00");
    key(cx, "down");
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert_eq!(p.selected, Some(p.rows[1]));
        assert!(!p.preview && !p.sheet.converting_time());
    });
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
}

#[test]
fn tab_follows_the_status_actions_in_both_directions_with_and_without_an_arrival() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["first", "second"], 380., 420.);
    key(cx, "down");
    for arrival in [false, true] {
        let mut order = vec![Stop::Close];
        if arrival {
            cx.update(|_, cx| view.update(cx, |p, cx| {
                let id = p.history.add("arrival".to_owned()).unwrap();
                p.rebuild(Change::Background(id), cx);
            }));
            cx.run_until_parked();
            order.push(Stop::Recent);
        }
        order.extend([Stop::Merge, Stop::Refresh, Stop::Search, Stop::Category, Stop::Pinned, Stop::History]);
        cx.update(|w, cx| {
            let close = view.read(cx).nav.handle(Stop::Close).clone();
            w.focus(&close, cx);
        });
        cx.run_until_parked();
        for stop in order.iter().skip(1) {
            key(cx, "tab");
            cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(*stop)));
        }
        for stop in order.iter().rev().skip(1) {
            key(cx, "shift-tab");
            cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(*stop)));
        }
        assert_eq!(clipboard(cx), SENTINEL);
    }
}

#[test]
fn archive_startup_never_shows_an_empty_result_or_toggles_unknown_recording() {
    for language in locale::Language::ALL {
        locale::with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (view, cx) = panel(&mut app, &[], 380., 420.);
            let controls = |cx: &mut VisualTestContext| {
                [
                    "panel-title",
                    "panel-badge",
                    "clip-Close",
                    "clip-Category",
                    "clip-actions",
                ]
                .map(|id| bounds(cx, id))
            };
            let initial = controls(cx);
            let hint = "clip-archive-loading";
            cx.update(|_, cx| {
                view.update(cx, |p, cx| {
                    p.opening_archive = Some(Default::default());
                    p.toggle_media(cx);
                    assert!(!p.media && p.options == prefs::TEXT);
                    cx.notify();
                })
            });
            cx.run_until_parked();
            for elapsed in [149, 2] {
                cx.executor().advance_clock(Duration::from_millis(elapsed));
                cx.run_until_parked();
                assert_eq!(cx.debug_bounds(hint).is_some(), elapsed == 2);
                assert!(cx.debug_bounds("clip-empty").is_none());
                assert!(cx.debug_bounds("clip-Listen").is_none());
                assert_eq!(controls(cx), initial);
            }
            cx.update(|_, cx| {
                view.update(cx, |p, cx| {
                    p.opening_archive = None;
                    let id = p.history.add("synthetic result".into()).unwrap();
                    p.refresh(Some(id), cx);
                })
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds(hint).is_none());
            assert!(cx.debug_bounds("clip-Listen").is_some());
            assert_eq!(controls(cx), initial);
            cx.update(|w, cx| {
                assert!(view.read(cx).search.focus_handle(cx).is_focused(w));
                assert_eq!(view.read(cx).rows.len(), 1);
            });
            assert_eq!(clipboard(cx), SENTINEL);
        });
    }
}

#[test]
fn archive_failure_and_disconnection_cancel_the_wait_and_keep_a_way_out() {
    for disconnected in [false, true] {
        let mut app = TestAppContext::single();
        let (view, cx) = panel(&mut app, &[], 380., 420.);
        cx.update(|_, cx| {
            view.update(cx, |p, cx| {
                p.opening_archive = Some(Default::default());
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |p, cx| {
                if disconnected {
                    p.inbox_disconnected(cx);
                } else {
                    p.attach_archive(Err(std::io::Error::other("synthetic read failure")), cx);
                }
                assert!(p.opening_archive.is_none());
            })
        });
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert!(cx.debug_bounds("clip-archive-loading").is_none());
        assert_eq!(
            cx.debug_bounds("clip-archive-error").is_some(),
            !disconnected
        );
        assert_eq!(cx.debug_bounds("clip-empty").is_some(), disconnected);
        assert_eq!(cx.debug_bounds("clip-Repair").is_some(), !disconnected);
        bounds(cx, "clip-Close");
        assert_eq!(clipboard(cx), SENTINEL);
    }
}

#[test]
fn replacing_a_quick_filter_cancels_its_hint_but_progress_counts_are_immediate() {
    use std::sync::atomic::AtomicBool;
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["local sample"], 380., 420.);
    let next = Arc::new(AtomicBool::new(false));
    for stop in [Arc::new(AtomicBool::new(false)), next.clone()] {
        cx.update(|_, cx| {
            view.update(cx, |p, cx| {
                p.wait_for_search();
                p.selected = None;
                p.scan = search::Scan::synthetic_pending(stop);
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        assert!(cx.debug_bounds("clip-search-progress").is_none());
        assert!(cx.debug_bounds("clip-empty").is_none());
    }
    cx.update(|_, cx| view.update(cx, |p, cx| p.search_progress(&next, 20, 1000, cx)));
    cx.run_until_parked();
    bounds(cx, "clip-search-progress");
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            p.scan = search::Scan::default();
            p.refresh(None, cx);
        })
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(cx.debug_bounds("clip-search-progress").is_none());
    assert_eq!(cx.read(|cx| view.read(cx).rows.len()), 1);
    assert_eq!(clipboard(cx), SENTINEL);
}

#[test]
fn slow_search_reports_work_without_moving_controls_or_replaying_stale_progress() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for language in locale::Language::ALL {
        locale::with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (view, cx) = panel(&mut app, &["fresh synthetic row"], 380., 420.);
            let footer = bounds(cx, "clip-actions");
            let first = Arc::new(AtomicBool::new(false));
            let next = Arc::new(AtomicBool::new(false));
            cx.update(|_, cx| {
                view.update(cx, |p, cx| {
                    p.wait_for_search();
                    p.selected = None;
                    p.scan = search::Scan::synthetic_pending(first.clone());
                    cx.notify();
                })
            });
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(149));
            cx.run_until_parked();
            assert!(cx.debug_bounds("clip-search-progress").is_none());
            assert!(cx.debug_bounds("clip-empty").is_none());
            cx.executor().advance_clock(Duration::from_millis(2));
            cx.run_until_parked();
            let waiting = bounds(cx, "clip-search-progress");
            cx.update(|_, cx| {
                view.update(cx, |p, cx| {
                    p.search_progress(&first, 4896, 5000, cx);
                    assert!(p.scan.waiting_label().contains("4896/5000"));
                })
            });
            cx.run_until_parked();
            let working = bounds(cx, "clip-search-progress");
            assert_eq!(waiting.center().y, working.center().y);
            assert_eq!(bounds(cx, "clip-actions"), footer);
            cx.update(|w, cx| {
                view.update(cx, |p, cx| {
                    p.scan = search::Scan::synthetic_pending(next.clone());
                    assert!(first.load(Ordering::Acquire));
                    p.search_progress(&first, 4999, 5000, cx);
                    assert!(!p.scan.waiting_label().contains("5000"));
                    input::sync_text(&p.search, "fresh", w, cx);
                })
            });
            cx.run_until_parked();
            cx.update(|_, cx| {
                view.update(cx, |p, cx| {
                    assert!(next.load(Ordering::Acquire));
                    p.search_progress(&next, 200, 230, cx);
                    assert!(!p.scan.busy() && !p.scan.waiting_label().contains("230"));
                    assert_eq!(p.rows.len(), 1);
                })
            });
            assert!(cx.debug_bounds("clip-search-progress").is_none());
            assert_eq!(clipboard(cx), SENTINEL);
        });
    }
}

#[test]
fn recent_button_and_keyboard_reconcile_the_same_item_without_resizing_or_copying() {
    for language in locale::Language::ALL {
        locale::with_test_language(language, || {
            for keyboard in [false, true] {
                let mut app = TestAppContext::single();
                let (view, cx) = panel(&mut app, &["first", "second"], 380., 420.);
                key(cx, "down");
                let before = cx.read(|cx| view.read(cx).list.viewport_bounds());
                let refresh = bounds(cx, "clip-Refresh");
                let id = cx.update(|_, cx| {
                    view.update(cx, |p, cx| {
                        let id = p.history.add("arrival".to_owned()).unwrap();
                        p.rebuild(Change::Background(id), cx);
                        id
                    })
                });
                cx.run_until_parked();
                assert_eq!(before, cx.read(|cx| view.read(cx).list.viewport_bounds()));
                assert_eq!(refresh, bounds(cx, "clip-Refresh"));
                let recent = bounds(cx, "clip-Recent");
                let status = bounds(cx, "clipboard-status");
                assert!(recent.left() >= status.right() && recent.right() <= refresh.left());
                if keyboard {
                    key(cx, "ctrl-j");
                } else {
                    click(cx, "clip-Recent");
                }
                cx.update(|w, cx| {
                    let p = view.read(cx);
                    assert_eq!(p.recent, None);
                    assert_eq!(p.selected, Some(id));
                    assert_eq!(p.nav.focused(w), Some(Stop::History));
                });
                assert_eq!(clipboard(cx), SENTINEL);
            }
        });
    }
}

#[test]
fn unrelated_arrival_disarms_the_press_but_preserves_the_selected_value() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["1798741800123"], 380., 420.);
    key(cx, "ctrl-p ctrl-a");
    click(cx, "clip-Moment");
    click(cx, "clip-UnixMillis");
    let at = bounds(cx, "clip-MomentCopy").center();
    let before = cx.read(|cx| view.read(cx).list.viewport_bounds());
    let refresh = bounds(cx, "clip-Refresh");
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            assert!(p.pending_copy.is_some());
            let other = p.history.add("unrelated".to_owned()).unwrap();
            p.rebuild(Change::Background(other), cx);
        });
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = view.read(cx);
        assert!(p.pending_copy.is_none() && p.recent.is_some());
        assert_eq!(p.selected_text().as_deref(), Some("1798741800123"));
    });
    assert_eq!(clipboard(cx), SENTINEL);
    bounds(cx, "clip-Recent");
    assert_eq!(bounds(cx, "clip-Refresh"), refresh);
    assert_eq!(cx.read(|cx| view.read(cx).list.viewport_bounds()), before);
    check_source_line(&view, cx);
    click(cx, "clip-MomentCopy");
    assert_eq!(clipboard(cx), "2027-01-01 周五 02:30:00.123 +08:00");
}

#[test]
fn missing_offset_offers_no_result_and_reselecting_restores_focus() {
    let mut app = TestAppContext::single();
    let (view, cx) = panel(&mut app, &["2026-12-31 18:30"], 380., 420.);
    key(cx, "ctrl-p ctrl-a tab enter");
    cx.update(|w, cx| assert_eq!(view.read(cx).nav.focused(w), Some(Stop::MomentClose)));
    assert!(cx.debug_bounds("clip-MomentCopy").is_none());
    key(cx, "ctrl-enter ctrl-shift-c");
    assert_eq!(clipboard(cx), SENTINEL);
    key(cx, "ctrl-a");
    cx.update(|w, cx| {
        let p = view.read(cx);
        assert!(!p.sheet.converting_time() && p.preview);
        assert!(
            matches!(p.nav.focused(w), Some(Stop::Moment | Stop::History)),
            "{:?}",
            p.nav.focused(w)
        );
    });
    assert_eq!(clipboard(cx), SENTINEL);
}
