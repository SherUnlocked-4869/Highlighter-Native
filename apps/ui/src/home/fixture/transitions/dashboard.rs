use super::*;

fn dashboard(
    app: &mut TestAppContext,
) -> (
    Entity<usage::Usage>,
    gpui::ScrollHandle,
    &mut VisualTestContext,
) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    let (usage, scroll) = cx.update(|_, cx| {
        home.update(cx, |h, cx| {
            h.page = 9;
            h.tab = 0;
            let usage = h.usage.clone().unwrap();
            h.usage_scroll = usage.read(cx).scroll_handle();
            usage.update(cx, |u, _| {
                u.synthetic_dashboard(true);
                u.synthetic_scan(false, true);
            });
            cx.notify();
            (usage, h.usage_scroll.clone())
        })
    });
    cx.run_until_parked();
    (usage, scroll, cx)
}

#[test]
fn a_slow_refresh_preserves_the_previous_reading_position_without_old_results() {
    let mut app = TestAppContext::single();
    let (usage, scroll, cx) = dashboard(&mut app);
    cx.update(|_, cx| {
        usage.update(cx, |_, cx| {
            scroll.set_offset(gpui::point(px(0.), px(-1350.)));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let at = scroll.offset();
    assert!(at.y < -px(800.));
    let target = bounds(cx, "usage-pricing-toggle");
    cx.update(|_, cx| {
        usage.update(cx, |u, cx| {
            u.leave(cx);
            u.synthetic_loading();
            cx.notify();
        })
    });
    cx.run_until_parked();
    for _ in 0..3 {
        assert_eq!(scroll.offset(), at);
        assert!(cx.debug_bounds("usage-pricing-toggle").is_none());
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(160));
        cx.run_until_parked();
    }
    assert!(scroll.bounds().contains(&bounds(cx, "usage-wait").center()));
    cx.update(|_, cx| {
        usage.update(cx, |u, cx| {
            u.synthetic_dashboard(true);
            u.synthetic_scan(false, true);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(scroll.offset(), at);
    assert_eq!(bounds(cx, "usage-pricing-toggle"), target);
}

#[test]
fn starting_or_finishing_a_scan_cannot_rewrap_the_toolbar() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (usage, _, cx) = dashboard(&mut app);
            for width in [680., 799., 800., 900., 960., 1024., 1120., 1280., 1440.] {
                cx.simulate_resize(size(px(width), px(600.)));
                cx.run_until_parked();
                let anchors = ["usage-export-csv", "usage-import", "usage-refresh"];
                let original = anchors.map(|id| bounds(cx, id));
                let metrics = bounds(cx, "usage-metrics");
                for (loading, scanning, has_data) in [
                    (true, true, false),
                    (false, true, false),
                    (false, true, true),
                    (false, false, true),
                ] {
                    cx.update(|_, cx| {
                        usage.update(cx, |u, cx| {
                            if loading {
                                u.synthetic_loading();
                            } else {
                                u.synthetic_dashboard(true);
                            }
                            u.synthetic_scan(scanning, has_data);
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    assert_eq!(
                        original,
                        anchors.map(|id| bounds(cx, id)),
                        "{language:?} {width}"
                    );
                    let now = bounds(cx, "usage-metrics");
                    assert_eq!(metrics.origin, now.origin, "{language:?} {width}");
                    assert_eq!(
                        metrics.size, now.size,
                        "{language:?} {width} loading={loading}"
                    );
                }
            }
        });
    }
}
