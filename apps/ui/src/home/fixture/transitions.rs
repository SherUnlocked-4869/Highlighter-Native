//! Frame boundaries matter here. Do not advance TestPlatform's frame clock
//! between the action and the first assertion.
use super::*;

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
