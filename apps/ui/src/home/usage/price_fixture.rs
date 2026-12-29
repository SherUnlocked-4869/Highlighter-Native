//! The real card, without calling show(), opening a store or scanning any logs.
use super::*;
use gpui::{TestAppContext, VisualTestContext};

struct Sample(Entity<Usage>);

impl Render for Sample {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = Usage::content_width(w) - px(6.);
        div()
            .w(width)
            .on_key_down(crate::home::tab_navigation)
            .debug_selector(|| "pane".into())
            .child(self.0.update(cx, |page, cx| page.pricing_card(w, cx)))
    }
}

fn panel(app: &mut TestAppContext) -> (Entity<Usage>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (sample, cx) = app.add_window_view(|w, cx| {
        let page = cx.new(|cx| {
            let mut page = Usage::new(w, cx);
            page.pricing_open = true;
            page.prices = (1..=2)
                .map(|n| husage::PriceVersion {
                    model: format!("synthetic-model-{}-{n}", "a".repeat(200)),
                    effective_from: "2026-01-01".into(),
                    input: 1000000.,
                    cached: 0.123456789,
                    cached_write: None,
                    output: 3.,
                })
                .collect();
            page
        });
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        Sample(page)
    });
    cx.simulate_resize(size(px(800.), px(450.)));
    cx.run_until_parked();
    (cx.update(|_, cx| sample.read(cx).0.clone()), cx)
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

#[test]
fn pricing_fits_on_both_sides_of_the_sidebar_breakpoints() {
    let mut app = TestAppContext::single();
    let (_page, cx) = panel(&mut app);
    for width in [680., 799., 800., 959., 960., 1024., 1199., 1200., 1400.] {
        cx.simulate_resize(size(px(width), px(730.)));
        cx.run_until_parked();
        let pane = bounds(cx, "pane");
        for id in [
            "price-value-0",
            "price-value-1",
            "price-value-2",
            "price-value-5",
            "usage-price-edit-0",
            "usage-price-delete-0",
            "usage-price-add-0",
        ] {
            let b = bounds(cx, id);
            assert!(
                b.left() >= pane.left() && b.right() <= pane.right() && b.size.width > px(30.),
                "{id} at {width}: {b:?} in {pane:?}"
            );
        }
        assert!(bounds(cx, "price-value-0").right() <= bounds(cx, "price-value-1").left());
        assert!(
            bounds(cx, "usage-price-delete-0").right() <= bounds(cx, "usage-price-add-0").left()
        );
    }
}

#[test]
fn version_fields_and_save_follow_the_visual_tab_order() {
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app);
    click(cx, "usage-price-edit-0");
    cx.simulate_keystrokes("shift-tab");
    let fields = cx.read(|cx| {
        let p = page.read(cx);
        [
            &p.price_model,
            &p.price_effective,
            &p.price_input,
            &p.price_cached,
            &p.price_write,
            &p.price_output,
        ]
        .map(|f| f.focus_handle(cx))
    });
    for (index, handle) in fields.iter().enumerate() {
        cx.update(|w, _| assert!(handle.is_focused(w), "field {index}"));
        cx.simulate_keystrokes("tab");
    }
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let p = page.read(cx);
        assert!(p.price_save_error.is_some() && p.store.is_none());
        assert_eq!(p.price_editing, Some(0));
    });
}

#[test]
fn new_version_reports_missing_prices_without_losing_the_form() {
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app);
    click(cx, "usage-price-add-0");
    click(cx, "usage-price-save");
    cx.update(|w, cx| {
        let page = page.read(cx);
        assert_eq!(page.price_editing, Some(usize::MAX));
        assert!(page.price_errors.input && page.price_errors.output && page.price_errors.cached);
        assert!(page.price_input.focus_handle(cx).is_focused(w));
        assert_eq!(page.price_model.read(cx).query(), page.prices[0].model);
    });
    assert!(bounds(cx, "price-error").top() >= bounds(cx, "usage-price-save").bottom());
}

#[test]
fn cancel_removal_keeps_the_draft_and_prevents_switching_rows() {
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app);
    click(cx, "usage-price-delete-0");
    bounds(cx, "price-remove-confirm");
    cx.update(|_, cx| assert_eq!(page.read(cx).prices.len(), 2));
    click(cx, "price-remove-cancel");
    click(cx, "usage-price-edit-0");
    click(cx, "usage-price-edit-1");
    cx.update(|w, cx| {
        page.update(cx, |page, cx| {
            assert_eq!(page.price_editing, Some(0));
            for f in [&page.price_input, &page.price_cached, &page.price_output] {
                input::sync_text(f, "", w, cx);
            }
        })
    });
    click(cx, "usage-price-save");
    click(cx, "price-remove-cancel");
    cx.update(|w, cx| {
        let page = page.read(cx);
        assert!(page.store.is_none() && !page.jobs.busy());
        assert_eq!(page.prices.len(), 2);
        assert_eq!(page.price_editing, Some(0));
        assert_eq!(page.price_input.read(cx).query(), "");
        assert!(page.price_input.focus_handle(cx).is_focused(w));
    });
    let cancel = bounds(cx, "usage-price-cancel");
    assert!(cancel.right() <= bounds(cx, "pane").right());
    assert!(bounds(cx, "usage-price-save").right() <= cancel.left());
}

#[test]
fn double_clicking_delete_cannot_confirm_the_replacement_action() {
    use platform_win::locale::{Language, with_test_language};
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = panel(&mut app);
            for width in [680., 799., 800., 959., 960., 1024., 1199., 1200., 1400.] {
                cx.simulate_resize(size(px(width), px(730.)));
                cx.run_until_parked();
                let delete = bounds(cx, "usage-price-delete-0");
                click(cx, "usage-price-delete-0");
                let confirm = bounds(cx, "price-remove-confirm");
                let cancel = bounds(cx, "price-remove-cancel");
                assert!(
                    cancel.right() <= confirm.left()
                        && confirm.right() <= bounds(cx, "pane").right()
                );
                // Original pointer and a multi-click delivered directly to
                // the new button must both leave the pending version intact.
                for position in [delete.center(), confirm.center()] {
                    cx.simulate_event(gpui::MouseDownEvent {
                        position,
                        button: gpui::MouseButton::Left,
                        modifiers: Default::default(),
                        click_count: 2,
                        first_mouse: false,
                    });
                    cx.simulate_event(gpui::MouseUpEvent {
                        position,
                        button: gpui::MouseButton::Left,
                        modifiers: Default::default(),
                        click_count: 2,
                    });
                    cx.run_until_parked();
                    cx.read(|cx| {
                        let p = page.read(cx);
                        assert!(
                            p.price_removal.is_some() && p.price_save_error.is_none(),
                            "{language:?} {width} delete={delete:?} confirm={confirm:?}"
                        );
                    });
                }
                click(cx, "price-remove-cancel");
            }
        });
    }
}

#[test]
fn cancel_is_the_default_and_returns_keyboard_focus_to_the_requested_price() {
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app);
    click(cx, "usage-price-delete-1");
    let enter = |cx: &mut VisualTestContext, is_held| {
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            prefer_character_input: false,
            is_held,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.run_until_parked();
    };
    cx.update(|w, cx| assert!(page.read(cx).price_cancel_focus.is_focused(w)));
    enter(cx, false);
    cx.update(|w, cx| {
        let p = page.read(cx);
        assert!(p.price_removal.is_none() && p.price_save_error.is_none());
        assert_eq!(p.price_delete_return, Some(1));
        assert!(p.price_cancel_focus.is_focused(w));
    });
    enter(cx, false);
    cx.read(|cx| {
        let p = page.read(cx);
        assert_eq!(p.price_removal.as_ref(), p.prices.get(1));
    });
    cx.simulate_keystrokes("tab");
    enter(cx, true);
    cx.read(|cx| assert!(page.read(cx).price_removal.is_some()));
    cx.simulate_keystrokes("escape");
    cx.read(|cx| assert!(page.read(cx).price_removal.is_none()));
    enter(cx, false);
    cx.simulate_keystrokes("tab");
    // Only an intentional confirmation should reach the absent test store.
    enter(cx, false);
    cx.read(|cx| {
        let p = page.read(cx);
        assert!(p.store.is_none() && p.price_removal.is_none() && p.price_save_error.is_some());
        assert_eq!(p.prices.len(), 2);
    });
}
