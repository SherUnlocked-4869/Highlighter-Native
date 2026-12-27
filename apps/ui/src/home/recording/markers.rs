//! The separate marker lane cannot grab a trim handle. Even a marker inside
//! a removed interval seeks the original paused frame, without editing clips.
use super::*;

pub(super) fn for_source(mut times: Vec<u64>, duration: u64) -> Arc<[u64]> {
    times.truncate(times.partition_point(|&t| t < duration));
    times.into()
}

fn adjacent(times: &[u64], pos: u64, next: bool) -> Option<u64> {
    let index = if next {
        times.partition_point(|&t| t <= pos)
    } else {
        times.partition_point(|&t| t < pos).checked_sub(1)?
    };
    times.get(index).copied()
}

fn nearest(times: &[u64], duration: u64, x: f32, width: f32) -> Option<u64> {
    if duration == 0 || width <= 0. || !width.is_finite() || !x.is_finite() {
        return None;
    }
    let at = (f64::from((x / width).clamp(0., 1.)) * duration as f64).round() as u64;
    let i = times.partition_point(|&t| t < at);
    [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|index| times.get(index).copied())
        .min_by_key(|&t| t.abs_diff(at))
}

fn available(p: &PlayerState) -> bool {
    !p.timeline.dragging() && p.time_fields.is_none() && p.pick_zoom.is_none() && !p.exporting
}

// A task must point to the chosen marker, never the nearest tick sampled
// while a video plays. Wait until the actual original has been opened.
fn current_marker(p: &PlayerState) -> Option<host_recording::FrameSource> {
    if !available(p)
        || p.playing
        || p.loading
        || p.steps.is_some()
        || p.audio.prompt.is_some()
        || p.pin_task.is_some()
        || p.draft.saving
        || p.draft.blocked
        || p.markers.binary_search(&p.position_ms).is_err()
    {
        return None;
    }
    p.presented.map(|point| point.source)
}

impl Page {
    pub(super) fn can_review_markers(&self, p: &PlayerState) -> bool {
        available(p)
            && !self.status.active()
            && self.rename.is_none()
            && p.steps.is_none()
            && p.audio.prompt.is_none()
            && p.pin_task.is_none()
            && !p.draft.saving
            && !p.draft.blocked
    }

    fn jump_to_marker(&mut self, owner: &Arc<[u64]>, at: u64, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if !Arc::ptr_eq(owner, &p.markers)
            || !available(p)
            || self.status.active()
            || p.markers.binary_search(&at).is_err()
        {
            return;
        }
        p.playing = false;
        self.player_seek_to(at, cx);
    }

    pub(super) fn marker_controls(&self, p: &PlayerState, pos: u64, cx: &mut Context<Self>) -> Div {
        let marks = p.markers.clone();
        let duration = p.duration_ms;
        let enabled = available(p) && !self.status.active();
        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_wrap()
            .child(note(format!("{} {}", tr("标记"), marks.len())));
        for (next, label) in [(false, "上个标记"), (true, "下个标记")] {
            let marks = marks.clone();
            let at = adjacent(&marks, pos, next);
            let button = control(("marker-nav", next as usize), label, false);
            actions = actions.child(if enabled && at.is_some() {
                button
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.player.as_ref()
                            && let Some(at) = adjacent(&marks, player_position(p), next)
                        {
                            this.jump_to_marker(&marks, at, cx);
                        }
                    }))
            } else {
                button.opacity(0.45).cursor_default()
            });
        }
        let can_review = self.can_review_markers(p);
        actions = actions.child(self.chapter_button(p, can_review, cx));
        actions = if marks.len() >= 2 {
            actions.child(self.interval_button(p, can_review, cx))
        } else {
            actions.child(note(platform_win::locale::pick(
                "至少两个标记可比较间隔",
                "Add two or more markers to compare intervals.",
                "至少兩個標記可比較間隔",
            )))
        };
        let button = action_button("marker-steps", tr("整理图文步骤").into(), false, can_review);
        let owner = marks.clone();
        actions = actions.child(if can_review {
            button.on_click(cx.listener(move |this, _, w, cx| this.open_steps(&owner, w, cx)))
        } else {
            button
        });
        let selected = current_marker(p).filter(|_| can_review);
        let button = action_button(
            "marker-todo",
            tr("转为待办").into(),
            false,
            selected.is_some(),
        );
        let owner = marks.clone();
        actions = actions.child(if let Some(source) = selected {
            button
                .tab_index(0)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.status.active() || this.rename.is_some() {
                        return;
                    }
                    let Some(player) = &mut this.player else {
                        return;
                    };
                    if !Arc::ptr_eq(&owner, &player.markers)
                        || player.position_ms != pos
                        || current_marker(player) != Some(source)
                    {
                        return;
                    }
                    if let Err(message) =
                        highlighter_host::todo::ingress::marker(&player.target.id, source, pos)
                            .and_then(|draft| crate::todo::import::present(w, draft))
                    {
                        player.error = Some(tr(message).to_owned());
                        cx.notify();
                    }
                }))
        } else {
            button
        });
        let paint = marks.clone();
        let bounds = p.bar_bounds.clone();
        let lane = div()
            .w_full()
            .h(px(16.))
            .rounded_sm()
            .bg(rgb(0xeaf0f7))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let width = bounds.size.width.as_f32();
                        if width < 5. || duration == 0 {
                            return;
                        }
                        // All ticks are painted in one canvas, with no per-marker elements.
                        for &time in paint.iter() {
                            let mut tick = bounds;
                            let x = width * time as f32 / duration as f32;
                            tick.origin.x += px((x - 2.5).clamp(0., width - 5.));
                            tick.origin.y += px(2.);
                            tick.size = gpui::size(px(5.), px(12.));
                            w.paint_quad(
                                gpui::fill(
                                    tick,
                                    rgb(if time == pos { 0xc34b19 } else { 0x175fa9 }),
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .when(enabled, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        if let Some(b) = *bounds.borrow()
                            && let Some(at) = nearest(
                                &marks,
                                duration,
                                (e.position.x - b.origin.x).as_f32(),
                                b.size.width.as_f32(),
                            )
                        {
                            this.jump_to_marker(&marks, at, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
            });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(4.))
            .child(actions)
            .child(lane)
            .when_some(p.chapters.as_ref(), |col, review| {
                col.child(self.chapter_panel(p, review, can_review, cx))
            })
            .when_some(p.intervals.as_ref(), |col, review| {
                col.child(self.interval_panel(p, review, can_review, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_uses_source_times_including_gaps_and_keeps_edits() {
        let marks = for_source(vec![0, 700, 1300, 2300, 2500, 2890], 2500);
        assert_eq!(&*marks, &[0, 700, 1300, 2300]);
        assert_eq!(adjacent(&marks, 0, false), None);
        assert_eq!(adjacent(&marks, 700, false), Some(0));
        assert_eq!(adjacent(&marks, 700, true), Some(1300));
        assert_eq!(adjacent(&marks, 2300, true), None);
        let mut timeline = Timeline::new(2500, None);
        let clips = vec![
            host_recording::Clip { start: 0, end: 500 },
            host_recording::Clip {
                start: 1500,
                end: 2500,
            },
        ];
        timeline.clips.clone_from(&clips);
        assert_eq!(timeline.locate(marks[2], false), 1300);
        assert_eq!(timeline.clips, clips);
        assert_eq!(timeline.total(), 1500);
    }

    #[test]
    fn dense_ticks_still_support_precise_step_and_bounded_mouse_seek() {
        let times = [100, 101, 102, 980];
        assert_eq!(nearest(&times, 1000, 50., 500.), Some(100));
        assert_eq!(nearest(&times, 1000, 499., 500.), Some(980));
        assert_eq!(nearest(&times, 1000, -30., 250.), Some(100));
        assert_eq!(nearest(&times, 1000, f32::NAN, 0.), None);
        assert_eq!(nearest(&[], 1000, 10., 500.), None);
        assert_eq!(adjacent(&times, 100, true), Some(101));
        assert_eq!(adjacent(&times, 102, false), Some(101));
    }
}
