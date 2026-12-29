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
