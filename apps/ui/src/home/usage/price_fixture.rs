//! The real card, without calling show(), opening a store or scanning any logs.
use super::*;
use gpui::{TestAppContext, VisualTestContext};

struct Sample(Entity<Usage>);

impl Render for Sample {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = Usage::content_width(w) - px(6.);
        div()
            .w(width)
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
    cx.update(|_, cx| {
        let page = page.read(cx);
        assert!(page.store.is_none() && !page.jobs.busy());
        assert_eq!(page.prices.len(), 2);
        assert_eq!(page.price_editing, Some(0));
        assert_eq!(page.price_input.read(cx).query(), "");
    });
    let cancel = bounds(cx, "usage-price-cancel");
    assert!(cancel.right() <= bounds(cx, "pane").right());
    assert!(bounds(cx, "usage-price-save").right() <= cancel.left());
}
