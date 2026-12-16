//! Opt-in profiling only. Never poll or redraw from the normal entry point.
use super::*;
use gpui::FrameDurationSnapshot;
use std::time::Instant;
const WARM: usize = 20;
const N: usize = 120;

#[derive(Default)]
pub(super) struct Run {
    tick: usize,
    initial: Option<FrameDurationSnapshot>,
    previous: Option<Instant>,
    samples: Vec<(usize, u128)>,
}
pub(super) fn step(
    view: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    mut run: Run,
) {
    let now = Instant::now();
    if view.rows.len() != COUNT {
        println!("failed,query changed");
        cx.quit();
        return;
    }
    if run.tick == WARM {
        run.initial = Some(w.frame_duration_snapshot());
        run.previous = Some(now);
    } else if run.tick > WARM {
        let us = now
            .duration_since(run.previous.replace(now).unwrap())
            .as_micros();
        run.samples
            .push((view.list.logical_scroll_top().item_ix, us));
    }
    if run.tick == WARM + N {
        let mut end = w.frame_duration_snapshot();
        let first = run.initial.unwrap();
        for (i, (row, us)) in run.samples.iter().enumerate() {
            println!("step,{i},{row},{us}");
        }
        for (name, hist, start) in [
            (
                "draw",
                &mut end.draw_duration_histogram,
                &first.draw_duration_histogram,
            ),
            (
                "dirty_to_present",
                &mut end.dirty_to_present_histogram,
                &first.dirty_to_present_histogram,
            ),
            (
                "present_interval",
                &mut end.present_interval_histogram,
                &first.present_interval_histogram,
            ),
        ] {
            if hist.subtract(start).is_err() {
                println!("failed,histogram reset");
                cx.quit();
                return;
            }
            println!(
                "{name},{},{},{},{}",
                hist.len(),
                hist.value_at_quantile(0.50),
                hist.value_at_quantile(0.95),
                hist.max()
            );
        }
        for frames in end.by_refresh_interval {
            let delta = first
                .by_refresh_interval
                .iter()
                .find(|f| f.refresh_interval == frames.refresh_interval)
                .map_or_else(|| frames.clone(), |f| frames.since(f));
            println!(
                "refresh,{:?},{},{},{},{}",
                delta.refresh_interval,
                delta.frames_on_time,
                delta.frames_late,
                delta.frames_unmeasured,
                delta.missed_refreshes
            );
        }
        cx.quit();
        return;
    }
    view.list.scroll_by(px(72.));
    run.tick += 1;
    cx.notify();
    cx.on_next_frame(w, move |view, w, cx| step(view, w, cx, run));
}
