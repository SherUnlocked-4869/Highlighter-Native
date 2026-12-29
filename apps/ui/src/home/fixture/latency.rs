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
