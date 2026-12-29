//! Isolated toolbar without a daily report. A new selection invalidates
//! loaded here. The query fixtures cover switches with live data on screen.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use platform_win::locale::{Language, with_test_language};

struct Sample(Entity<Usage>);

impl Render for Sample {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(Usage::content_width(w) - px(6.))
            .debug_selector(|| "range-pane".into())
            .on_key_down(crate::home::tab_navigation)
            .child(
                self.0
                    .update(cx, |page, cx| page.toolbar(w, cx, ViewState::Ok, false)),
            )
            .child(div().h(px(16.)).debug_selector(|| "after-toolbar".into()))
    }
}

fn editor(app: &mut TestAppContext) -> (Entity<Usage>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (sample, cx) = app.add_window_view(|w, cx| {
        let page = cx.new(|cx| {
            let mut page = Usage::new(w, cx);
            page.synthetic_dashboard(true);
            page.filter.period = Period::Last90;
            page
        });
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        Sample(page)
    });
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    let page = cx.update(|_, cx| sample.read(cx).0.clone());
    click(cx, "usage-period-5");
    (page, cx)
}

fn bounds(cx: &mut VisualTestContext, id: &'static str) -> Bounds<gpui::Pixels> {
    cx.debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let rect = bounds(cx, id);
    cx.simulate_click(rect.center(), Default::default());
    cx.run_until_parked();
}

fn fill(page: &Entity<Usage>, cx: &mut VisualTestContext, from: &str, to: &str) {
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            input::sync_text(&p.custom_from, from, w, cx);
            input::sync_text(&p.custom_to, to, w, cx);
        })
    });
    cx.run_until_parked();
}

fn enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
}

#[test]
fn bad_dates_keep_the_report_and_locate_the_problem_without_pushing_the_next_row() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = editor(&mut app);
            for width in [680., 800., 960., 1440.] {
                cx.simulate_resize(size(px(width), px(450.)));
                cx.run_until_parked();
                let pane = bounds(cx, "range-pane");
                let after = bounds(cx, "after-toolbar");
                let from = bounds(cx, "usage-from");
                let to = bounds(cx, "usage-to");
                let apply = bounds(cx, "usage-range-apply");
                let cancel = bounds(cx, "usage-range-cancel");
                assert!(from.left() >= pane.left() && from.right() <= to.left());
                assert!(to.right() <= apply.left() || to.bottom() <= apply.top());
                assert!(apply.right() <= cancel.left() && cancel.right() <= pane.right());
                for (start, end, key, first) in [
                    ("2025-02-30", "2025-04-01", RANGE_INVALID, true),
                    ("2025-03-01", "", RANGE_INVALID, false),
                    ("2025-04-01", "2025-03-01", RANGE_ORDER, true),
                    ("2025-03-01", "9999-12-31", RANGE_FUTURE, false),
                    ("2000-04-01", "2025-03-01", RANGE_SPAN, false),
                ] {
                    fill(&page, cx, start, end);
                    assert!(cx.debug_bounds("usage-range-error").is_none());
                    click(cx, "usage-range-apply");
                    cx.update(|w, cx| {
                        let p = page.read(cx);
                        assert!(p.loaded && p.custom_editing && p.store.is_none());
                        assert_eq!(p.make_spec().unwrap().period, Period::Last90);
                        assert_eq!(p.custom_from.read(cx).query(), start);
                        assert_eq!(p.custom_to.read(cx).query(), end);
                        let focus = if first { &p.custom_from } else { &p.custom_to };
                        assert_eq!(p.custom_error, Some((key, focus.entity_id())));
                        assert!(focus.focus_handle(cx).is_focused(w));
                    });
                    assert_eq!(
                        bounds(cx, "after-toolbar"),
                        after,
                        "{language:?} {width} {key}"
                    );
                    assert_eq!(bounds(cx, "usage-range-apply"), apply);
                    assert!(bounds(cx, "usage-range-error").bottom() <= after.top());
                }
                fill(&page, cx, "2025-02-01", "2025-02-03");
            }
            cx.simulate_keystrokes("escape");
            cx.update(|w, cx| {
                let p = page.read(cx);
                assert!(p.loaded && !p.custom_editing && p.custom_button.is_focused(w));
                assert_eq!(p.filter.period, Period::Last90);
            });
        });
    }
}

#[test]
fn only_a_new_valid_range_reloads_and_cancel_restores_the_last_applied_dates() {
    let mut app = TestAppContext::single();
    let (page, cx) = editor(&mut app);
    fill(&page, cx, "2025-01-04", "2025-01-08");
    cx.update(|w, cx| assert!(page.read(cx).custom_from.focus_handle(cx).is_focused(w)));
    cx.simulate_keystrokes("tab");
    cx.update(|w, cx| assert!(page.read(cx).custom_to.focus_handle(cx).is_focused(w)));
    cx.simulate_keystrokes("tab");
    enter(cx);
    cx.update(|w, cx| {
        page.update(cx, |p, cx| {
            assert!(!p.loaded && !p.custom_editing && p.custom_button.is_focused(w));
            let spec = p.make_spec().unwrap();
            assert_eq!(spec.period, Period::Custom);
            assert_eq!(spec.from.as_deref(), Some("2025-01-04"));
            assert_eq!(spec.to.as_deref(), Some("2025-01-08"));
            p.loaded = true;
            cx.notify();
        })
    });
    click(cx, "usage-range-edit");
    fill(&page, cx, "2025-01-07", "2025-01-10");
    click(cx, "usage-range-cancel");
    click(cx, "usage-range-edit");
    cx.read(|cx| {
        let p = page.read(cx);
        assert_eq!(p.custom_from.read(cx).query(), "2025-01-04");
        assert_eq!(p.custom_to.read(cx).query(), "2025-01-08");
    });
    enter(cx);
    cx.read(|cx| {
        let p = page.read(cx);
        assert!(p.loaded && !p.custom_editing);
        assert_eq!(p.filter.period, Period::Custom);
    });
}
