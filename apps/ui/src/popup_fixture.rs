//! Inspect the surface fill itself. The list entries and modal dimmer have
//! different bounds, and a bordered quad may have several edge draw calls.
use gpui::{Bounds, Pixels, VisualTestContext};

pub(crate) fn fills(cx: &mut VisualTestContext, rect: Bounds<Pixels>) -> Vec<f32> {
    cx.update(|w, _| {
        let rect = rect.scale(w.scale_factor());
        let mut drawn: Vec<_> = w
            .painted_quads()
            .into_iter()
            .filter(|q| q.bounds == rect)
            .filter_map(|q| q.background.as_solid().map(|bg| bg.a))
            .filter(|&alpha| alpha > 0.)
            .collect();
        drawn.dedup();
        drawn
    })
}

/// Compare CPU work in the synthetic window, without sleeps or a vsync clock.
/// Check actual visibility outside the timed interval so an unopened popup
/// cannot accidentally produce a fast result.
pub(crate) fn measure(
    name: &str,
    cx: &mut VisualTestContext,
    open: impl Fn(&mut VisualTestContext),
    visible: impl Fn(&mut VisualTestContext) -> bool,
) {
    use std::time::Instant;
    const WARMUP: usize = 3;
    const SAMPLES: usize = 32;
    let mut phases = ["open", "next_four", "escape", "after_escape"]
        .map(|phase| (phase, Vec::with_capacity(SAMPLES)));
    let ticks = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            cx.update(|w, cx| w.simulate_next_frame(cx));
            cx.run_until_parked();
        }
    };
    cx.update(|w, cx| assert!(w.is_window_active() && !cx.reduce_motion()));
    for round in 0..WARMUP + SAMPLES {
        let at = Instant::now();
        open(cx);
        cx.run_until_parked();
        let entry = at.elapsed();
        assert!(visible(cx), "{name} open {round}");
        let at = Instant::now();
        ticks(cx);
        let following = at.elapsed();
        assert!(visible(cx), "{name} still visible {round}");
        let at = Instant::now();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let close = at.elapsed();
        assert!(!visible(cx), "{name} escape {round}");
        let at = Instant::now();
        ticks(cx);
        let settled = at.elapsed();
        assert!(!visible(cx), "{name} closed {round}");
        if round >= WARMUP {
            for ((_, times), elapsed) in phases.iter_mut().zip([entry, following, close, settled]) {
                times.push(elapsed.as_micros());
            }
        }
    }
    println!();
    for (phase, mut times) in phases {
        times.sort_unstable();
        let p50 = times[SAMPLES / 2 - 1];
        let p95 = times[(SAMPLES * 95).div_ceil(100) - 1];
        println!("gpui_popup_us,{name},{phase},{SAMPLES},{p50},{p95}");
    }
}
