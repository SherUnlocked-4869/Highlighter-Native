use super::*;

#[test]
fn search_and_delay_open_in_place_and_close_without_a_translucent_frame() {
    for theme in [1, 2] {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            input::bind(cx);
            cx.set_reduce_motion(false);
        });
        let (home, cx) = app.add_window_view(sample);
        cx.simulate_resize(size(px(680.), px(450.)));
        cx.update(|w, cx| {
            w.activate_window();
            home.update(cx, |h, cx| {
                h.general.appearance.theme = theme;
                w.focus(&h.quick_focus[0], cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        for name in ["home-search-results", "capture-delay-panel"].repeat(2) {
            if name == "home-search-results" {
                cx.simulate_keystrokes("ctrl-k");
                cx.simulate_input("设置");
            } else {
                cx.update(|w, cx| home.update(cx, |h, cx| h.ask_delay(w, cx)));
            }
            cx.run_until_parked();
            let rect = bounds(cx, name);
            let alphas = |cx: &mut VisualTestContext| crate::popup_fixture::fills(cx, rect);
            let first = alphas(cx);
            cx.update(|w, cx| w.simulate_next_frame(cx));
            cx.run_until_parked();
            assert_eq!(bounds(cx, name), rect);
            let next = alphas(cx);
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds(name).is_none());
            let closed = alphas(cx);
            assert_eq!(
                (first, next, closed),
                (vec![1.], vec![1.], vec![]),
                "{name}"
            );
        }
    }
}

#[test]
fn navigation_drawer_is_opaque_without_moving_the_page_and_closes_at_the_breakpoint() {
    for palette in [None, Some(crate::tones::Tones::sample_contrast(true))] {
        crate::tones::with_sample_colors(palette, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(false);
            });
            let (home, cx) = app.add_window_view(sample);
            cx.simulate_resize(size(px(680.), px(450.)));
            cx.update(|w, cx| {
                w.activate_window();
                let focus = home.read(cx).focus.clone();
                w.focus(&focus, cx);
            });
            cx.run_until_parked();
            let page = bounds(cx, "home-page");
            let trigger = bounds(cx, "open-nav").center();
            for dismiss in ["escape", "outside", "resize"] {
                cx.simulate_click(trigger, Default::default());
                cx.run_until_parked();
                let drawer = bounds(cx, "navigation-drawer");
                assert_eq!(drawer.left(), px(0.));
                assert_eq!(drawer.size.width, px(232.));
                assert_eq!(bounds(cx, "home-page"), page);
                assert_eq!(crate::popup_fixture::fills(cx, drawer), [1.]);
                cx.update(|w, cx| w.simulate_next_frame(cx));
                cx.run_until_parked();
                assert_eq!(bounds(cx, "navigation-drawer"), drawer);
                match dismiss {
                    "escape" => cx.simulate_keystrokes("escape"),
                    "outside" => cx.simulate_click(page.center(), Default::default()),
                    _ => cx.simulate_resize(size(px(830.), px(450.))),
                }
                cx.run_until_parked();
                assert!(cx.debug_bounds("navigation-drawer").is_none(), "{dismiss}");
                if dismiss != "resize" {
                    assert_eq!(bounds(cx, "home-page"), page);
                    assert!(crate::popup_fixture::fills(cx, drawer).is_empty());
                    cx.update(|w, cx| assert!(home.read(cx).focus.is_focused(w)));
                }
            }
        });
    }
}
