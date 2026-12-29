//! Optional, CPU-only TestPlatform sample. All controllers are in memory,
//! and no host queries, product launch or device access take place here.
use super::*;
use std::time::Instant;

const WARMUP: usize = 3;
const SAMPLES: usize = 32;
const TICKS: usize = 4;

#[derive(Default)]
struct Times {
    entry: Vec<u128>,
    following: Vec<u128>,
}

fn quantiles(mut micros: Vec<u128>) -> (u128, u128) {
    micros.sort_unstable();
    (
        micros[micros.len() / 2 - 1],
        micros[(micros.len() * 95).div_ceil(100) - 1],
    )
}

#[test]
#[ignore = "use tools/test-todo-ui.ps1 -Suite FrameTime in isolation"]
fn page_frame_times() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    cx.update(|w, cx| {
        w.activate_window();
        home.read(cx)
            .usage
            .clone()
            .unwrap()
            .update(cx, |u, _| u.synthetic_dashboard(true));
    });
    cx.run_until_parked();
    let routes: Vec<_> = navigation::pages().collect();
    assert_eq!(routes.len(), 20);
    let mut samples: Vec<_> = routes.iter().map(|_| Times::default()).collect();
    // Use the same traversal order on each run. The first measurement covers
    // switching a loaded controller, the next four only drain scheduled frames.
    // No waiting for vsync or trying to emulate a particular refresh rate.
    for round in 0..WARMUP + SAMPLES {
        for (i, &(Route(page, tab), _)) in routes.iter().enumerate() {
            let at = Instant::now();
            cx.update(|_, cx| {
                home.update(cx, |h, cx| {
                    h.page = page;
                    h.tab = tab;
                    cx.notify();
                });
            });
            cx.run_until_parked();
            let entry = at.elapsed().as_micros();
            let at = Instant::now();
            for _ in 0..TICKS {
                cx.update(|w, cx| w.simulate_next_frame(cx));
                cx.run_until_parked();
            }
            let following = at.elapsed().as_micros();
            if round >= WARMUP {
                samples[i].entry.push(entry);
                samples[i].following.push(following);
            }
        }
    }
    cx.update(|w, cx| assert!(w.is_window_active() && !cx.reduce_motion()));
    println!("\nframe_us,page,tab,entry_p50,entry_p95,next_four_p50,next_four_p95");
    for ((Route(page, tab), _), times) in routes.into_iter().zip(samples) {
        let (a, b) = quantiles(times.entry);
        let (c, d) = quantiles(times.following);
        println!("frame_us,{page},{tab},{a},{b},{c},{d}");
    }
}

#[test]
#[ignore = "use tools/test-todo-ui.ps1 -Suite PopupTime in isolation"]
fn popup_frame_times() {
    for name in ["search", "delay", "drawer"] {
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
        // Use the title bar button's center even in optimized builds, where
        // debug selectors are absent. Verify the visible state below.
        let nav = gpui::point(px(26.), px(26.));
        crate::popup_fixture::measure(
            name,
            cx,
            |cx| match name {
                "search" => {
                    cx.simulate_keystrokes("ctrl-k");
                    cx.simulate_input("设置");
                }
                "delay" => cx.update(|w, cx| home.update(cx, |h, cx| h.ask_delay(w, cx))),
                _ => cx.simulate_click(nav, Default::default()),
            },
            |cx| match name {
                "search" => cx.update(|w, cx| {
                    let search = &home.read(cx).search;
                    !search.read(cx).query().trim().is_empty()
                        && !search.read(cx).composing()
                        && search.focus_handle(cx).is_focused(w)
                }),
                "delay" => cx.update(|_, cx| home.read(cx).delay.is_some()),
                _ => cx.update(|_, cx| home.read(cx).drawer),
            },
        );
    }
}
