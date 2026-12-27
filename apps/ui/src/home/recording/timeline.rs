//! Keep edits in source time so undo and annotations never move the original.
use super::*;
use host_recording::{Clip, MAX_CLIPS, MIN_CLIP_MS, valid_clips};

#[derive(Clone, Copy)]
pub(super) enum Cut {
    Split,
    Remove,
    Reset,
    Undo,
    Redo,
    Skip(Clip),
    SkipAll,
    Range(Clip),
}

pub(super) struct Timeline {
    pub clips: Vec<Clip>,
    pub active: usize,
    duration: u64,
    undo: Vec<Vec<Clip>>,
    redo: Vec<Vec<Clip>>,
    drag: Option<Drag>,
}

struct Drag {
    edge: Option<bool>,
    origin: u64,
    before: Vec<Clip>,
    playing: bool,
}

pub(super) fn stamp(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}
fn parse_time(text: &str) -> Option<u64> {
    let mut parts = text.trim().rsplit(':');
    let seconds = parts.next()?.parse::<f64>().ok()?;
    let minutes = parts
        .next()
        .map(str::parse::<u64>)
        .transpose()
        .ok()?
        .unwrap_or(0);
    let hours = parts
        .next()
        .map(str::parse::<u64>)
        .transpose()
        .ok()?
        .unwrap_or(0);
    if parts.next().is_some() || !seconds.is_finite() || seconds < 0. {
        return None;
    }
    hours
        .checked_mul(60)?
        .checked_add(minutes)?
        .checked_mul(60000)?
        .checked_add((seconds * 1000.).round() as u64)
}

impl Timeline {
    pub fn new(duration: u64, plan: Option<&host_recording::EditData>) -> Self {
        let full = Clip {
            start: 0,
            end: duration,
        };
        let clips = plan
            .map(|p| {
                p.clips.clone().unwrap_or_else(|| {
                    vec![Clip {
                        start: p.trim_start_ms,
                        end: p.trim_end_ms.min(duration),
                    }]
                })
            })
            .filter(|v| valid_clips(v, duration))
            .unwrap_or_else(|| vec![full]);
        Self {
            clips,
            active: 0,
            duration,
            undo: vec![],
            redo: vec![],
            drag: None,
        }
    }

    pub fn selected(&self) -> Option<Clip> {
        self.clips.get(self.active).copied()
    }
    // A split does not remove media. Only reopen the decoder across a gap.
    pub fn continuous_run(&self) -> Option<(usize, u64)> {
        let mut i = self.active;
        let mut end = self.selected()?.end;
        while let Some(next) = self.clips.get(i + 1).filter(|c| c.start == end) {
            i += 1;
            end = next.end;
        }
        Some((i, end))
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn total(&self) -> u64 {
        self.clips.iter().map(|c| c.duration()).sum()
    }

    pub fn locate(&mut self, pos: u64, play: bool) -> u64 {
        if let Some(i) = self.clips.iter().position(|c| c.contains(pos)) {
            self.active = i;
        } else if play && !self.clips.is_empty() {
            self.active = self.clips.iter().position(|c| c.start > pos).unwrap_or(0);
            return self.clips[self.active].start;
        }
        pos
    }

    pub fn can_split(&self, pos: u64) -> bool {
        self.clips.len() < MAX_CLIPS
            && self.selected().is_some_and(|c| {
                pos.saturating_sub(c.start) >= MIN_CLIP_MS
                    && c.end.saturating_sub(pos) >= MIN_CLIP_MS
            })
    }

    fn remember(&mut self, before: Vec<Clip>) {
        if self.undo.len() >= 64 {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }

    fn subtract(clips: &mut Vec<Clip>, skip: Clip) {
        let old = std::mem::take(clips);
        for c in old {
            if skip.end <= c.start || skip.start >= c.end {
                clips.push(c);
                continue;
            }
            if skip.start.saturating_sub(c.start) >= MIN_CLIP_MS {
                clips.push(Clip {
                    start: c.start,
                    end: skip.start,
                });
            }
            if c.end.saturating_sub(skip.end) >= MIN_CLIP_MS {
                clips.push(Clip {
                    start: skip.end,
                    end: c.end,
                });
            }
        }
    }

    /// A reviewed batch may not silently consume a short remainder or an
    /// already removed gap. Run the actual subtraction on a copy first.
    pub(super) fn checked_savings(&self, chosen: &[host_recording::IdleSuggestion]) -> Option<u64> {
        if chosen.is_empty() {
            return None;
        }
        let mut next = self.clips.clone();
        let mut expected = 0u64;
        for span in chosen {
            let clip = Clip {
                start: span.start_ms,
                end: span.end_ms,
            };
            expected = expected.checked_add(clip.duration())?;
            Self::subtract(&mut next, clip);
        }
        let left = next.iter().map(|c| c.duration()).sum::<u64>();
        let saved = self.total().checked_sub(left)?;
        (!next.is_empty() && valid_clips(&next, self.duration) && saved > 0 && saved == expected)
            .then_some(saved)
    }

    fn apply(
        &mut self,
        cut: Cut,
        pos: u64,
        suggestions: &[host_recording::IdleSuggestion],
    ) -> Result<(), &'static str> {
        let mut next = self.clips.clone();
        match cut {
            Cut::Undo => {
                next = self.undo.pop().ok_or("无法撤销")?;
                self.redo.push(self.clips.clone());
            }
            Cut::Redo => {
                next = self.redo.pop().ok_or("无法重做")?;
                self.undo.push(self.clips.clone());
            }
            Cut::Reset => {
                next = vec![Clip {
                    start: 0,
                    end: self.duration,
                }]
            }
            Cut::Remove if self.selected().is_some() => {
                next.remove(self.active);
            }
            Cut::Range(range) if self.selected().is_some() => next[self.active] = range,
            Cut::Split if self.can_split(pos) => {
                let end = next[self.active].end;
                next[self.active].end = pos;
                next.insert(self.active + 1, Clip { start: pos, end });
            }
            Cut::Skip(skip) => Self::subtract(&mut next, skip),
            Cut::SkipAll => {
                for span in suggestions {
                    Self::subtract(
                        &mut next,
                        Clip {
                            start: span.start_ms,
                            end: span.end_ms,
                        },
                    );
                }
                if next.is_empty() || next == self.clips {
                    return Err("没有可移除的停顿，时间线未更改");
                }
            }
            _ => return Err("裁剪范围无效"),
        }
        if next == self.clips {
            return Ok(());
        }
        if !valid_clips(&next, self.duration) {
            return Err("最多保留 20 段，每段至少 0.1 秒且不能重叠");
        }
        if !matches!(cut, Cut::Undo | Cut::Redo) {
            self.remember(self.clips.clone());
        }
        self.clips = next;
        self.active = self.active.min(self.clips.len().saturating_sub(1));
        if !matches!(cut, Cut::Range(_)) {
            self.locate(pos, false);
        }
        Ok(())
    }

    fn edge_to(&mut self, start: bool, time: u64) {
        let Some(drag) = &self.drag else { return };
        let i = self.active;
        let Some(c) = drag.before.get(i).copied() else {
            return;
        };
        // Preserve the initial pointer offset. Clicking a wide grip must not
        // accidentally trim several seconds on a long recording.
        let anchor = if start { c.start } else { c.end };
        let point = anchor.saturating_add(time).saturating_sub(drag.origin);
        let min = self.duration.min(MIN_CLIP_MS);
        if start {
            let prev = i.checked_sub(1).map(|n| drag.before[n]);
            let joined = prev.is_some_and(|p| p.end == c.start);
            let lower = prev.map_or(0, |p| if joined { p.start + min } else { p.end });
            let x = point.clamp(lower, c.end - min);
            self.clips[i].start = x;
            if joined {
                self.clips[i - 1].end = x;
            }
        } else {
            let next = drag.before.get(i + 1);
            let joined = next.is_some_and(|n| n.start == c.end);
            let upper = next.map_or(
                self.duration,
                |n| if joined { n.end - min } else { n.start },
            );
            let x = point.clamp(c.start + min, upper);
            self.clips[i].end = x;
            if joined {
                self.clips[i + 1].start = x;
            }
        }
    }
}

#[test]
fn reviewed_savings_match_one_undo_and_do_not_drop_subminimum_remainders() {
    let span = |start_ms, end_ms| host_recording::IdleSuggestion { start_ms, end_ms };
    let mut timeline = Timeline::new(8_000, None);
    let original = timeline.clips.clone();
    let cuts = [span(180, 2820), span(3280, 7820)];
    assert_eq!(timeline.checked_savings(&cuts), Some(7180));
    assert_eq!(timeline.clips, original);
    assert!(timeline.checked_savings(&[span(80, 3500)]).is_none());
    assert!(timeline.checked_savings(&[span(0, 8000)]).is_none());
    assert!(timeline.checked_savings(&[]).is_none());
    timeline.apply(Cut::SkipAll, 0, &cuts).unwrap();
    assert_eq!(timeline.total(), 820);
    assert_eq!(
        timeline.clips[1],
        Clip {
            start: 2820,
            end: 3280
        }
    );
    assert_eq!(timeline.undo.len(), 1);
    timeline.apply(Cut::Undo, 0, &[]).unwrap();
    assert_eq!(timeline.clips, original);
    timeline.apply(Cut::Redo, 0, &[]).unwrap();
    assert_eq!(timeline.total(), 820);
    assert!(timeline.checked_savings(&cuts).is_none());

    let full = Timeline::new(70_000, None);
    let many = (0..20)
        .map(|i| span(3000 * i + 180, 3000 * i + 2820))
        .collect::<Vec<_>>();
    assert_eq!(full.checked_savings(&many[..19]), Some(19 * 2640));
    assert!(full.checked_savings(&many).is_none());
}

impl Page {
    pub(super) fn edit_cut(&mut self, action: Cut, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.timeline.dragging() {
            return;
        }
        let pos = player_position(p);
        if let Err(error) = p.timeline.apply(action, pos, &p.idle_suggestions) {
            if matches!(action, Cut::SkipAll) {
                p.idle_note = Some(error.into());
                cx.notify();
                return;
            }
            p.error = Some(error.into());
            cx.notify();
            return;
        }
        p.idle_note = matches!(action, Cut::SkipAll).then(|| "已移除无声停顿，可撤销".into());
        p.playing = false;
        p.time_fields = None;
        p.changed(cx);
        let time = p
            .timeline
            .selected()
            .map_or(pos, |c| if c.contains(pos) { pos } else { c.start });
        self.player_seek_to(time, cx);
    }

    pub(super) fn time_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let Some(clip) = p.timeline.selected() else {
            return;
        };
        if let Some([a, b]) = &p.time_fields {
            let times = parse_time(a.read(cx).query()).zip(parse_time(b.read(cx).query()));
            if let Some((start, end)) = times {
                self.edit_cut(Cut::Range(Clip { start, end }), cx);
            } else {
                p.error = Some("请输入分:秒.毫秒或秒数".into());
                cx.notify();
            }
            return;
        }
        p.cancel_audition(cx);
        if p.playing {
            p.position_ms = player_position(p);
            p.play_started = None;
            p.playing = false;
            p.stop_preview(cx);
            p.loading = false;
        }
        let fields = [("开始时间", clip.start), ("结束时间", clip.end)].map(|(label, t)| {
            let f = input::field(cx, w, label, label, 0, stamp(t));
            f.update(cx, |field, _| field.compact = true);
            f
        });
        fields[0].update(cx, |field, cx| field.focus_and_select_all(w, cx));
        p.time_fields = Some(fields);
        cx.notify();
    }

    fn scrub(&mut self, x: f32, down: bool, up: bool, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let Some(bounds) = *p.bar_bounds.borrow() else {
            return;
        };
        let width = bounds.size.width.as_f32();
        if width <= 0. || p.duration_ms == 0 {
            return;
        }
        let local = x - bounds.origin.x.as_f32();
        let time = (f64::from((local / width).clamp(0., 1.)) * p.duration_ms as f64).round() as u64;
        let timeline = &mut p.timeline;
        if down {
            let edge = timeline.selected().and_then(|clip| {
                let dist = |t: u64| (local - width * t as f32 / p.duration_ms as f32).abs();
                let (a, b) = (dist(clip.start), dist(clip.end));
                (a.min(b) <= 8.).then_some(a <= b)
            });
            timeline.drag = Some(Drag {
                edge,
                origin: time,
                before: timeline.clips.clone(),
                // A drag must not resume an audition as continuous playback.
                playing: p.playing && p.audition.is_none(),
            });
            p.playing = false;
            p.time_fields = None;
            p.last_scrub = None;
        }
        let Some(drag) = timeline.drag.as_ref() else {
            return;
        };
        let edge = drag.edge;
        let mut target = time;
        if let Some(start) = edge {
            timeline.edge_to(start, time);
            if let Some(c) = timeline.selected() {
                target = if start {
                    c.start
                } else {
                    c.end.saturating_sub(1)
                };
            }
        }
        if up && let Some(drag) = timeline.drag.take() {
            p.playing = drag.playing && edge.is_none();
            if drag.before != timeline.clips {
                timeline.remember(drag.before);
                p.changed(cx);
            }
        }
        if !up
            && !down
            && p.last_scrub
                .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            cx.notify();
            return;
        }
        if !down && !p.playing && p.position_ms == target && p.error.is_none() {
            cx.notify();
            return;
        }
        p.last_scrub = Some(Instant::now());
        self.player_seek_to(target, cx);
    }

    pub(super) fn timeline_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let tl = &p.timeline;
        let pos = player_position(p);
        let fraction =
            |t: u64| gpui::relative((t as f32 / p.duration_ms.max(1) as f32).clamp(0., 1.));
        let bounds = p.bar_bounds.clone();
        let mut bar = div()
            .relative()
            .w_full()
            .h(px(32.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.scrub(e.position.x.as_f32(), true, false, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.dragging() {
                    this.scrub(e.position.x.as_f32(), false, false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                    this.scrub(e.position.x.as_f32(), false, true, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                    this.scrub(e.position.x.as_f32(), false, true, cx)
                }),
            )
            .child(
                gpui::canvas(
                    move |b, _, _| *bounds.borrow_mut() = Some(b),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(9.))
                    .h(px(14.))
                    .w_full()
                    .rounded_md()
                    .bg(rgb(0xdce4ed)),
            );
        for (i, clip) in tl.clips.iter().enumerate() {
            bar = bar.child(
                div()
                    .absolute()
                    .left(fraction(clip.start))
                    .top(px(9.))
                    .h(px(14.))
                    .w(fraction(clip.duration()))
                    .border_1()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(if i == tl.active { 0x4286cf } else { 0x93bbe3 })),
            );
        }
        if let Some(c) = tl.selected() {
            for t in [c.start, c.end] {
                bar = bar.child(
                    div()
                        .absolute()
                        .left(fraction(t))
                        .ml(px(-6.))
                        .top(px(3.))
                        .w(px(12.))
                        .h(px(26.))
                        .rounded_sm()
                        .bg(rgb(0x175fa9))
                        .child(
                            div()
                                .ml(px(5.))
                                .mt(px(7.))
                                .h(px(12.))
                                .w(px(2.))
                                .bg(rgb(0xffffff)),
                        ),
                );
            }
        }
        bar = bar.child(
            div()
                .absolute()
                .left(fraction(pos))
                .top_0()
                .w(px(2.))
                .h_full()
                .bg(rgb(0xe56a32)),
        );
        let row = || div().flex().items_center().flex_wrap().gap(px(6.));
        let mut times = row();
        if let Some(fields) = &p.time_fields {
            for f in fields {
                times = times.child(
                    div()
                        .w(px(116.))
                        .border_1()
                        .border_color(rgb(0xacc8e4))
                        .rounded(general::edge(6.))
                        .overflow_hidden()
                        .child(f.clone()),
                );
            }
            times = times
                .child(
                    control("time-apply", "应用", true)
                        .on_click(cx.listener(|this, _, w, cx| this.time_entry(w, cx))),
                )
                .child(control("time-cancel", "取消", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(p) = this.player.as_mut() {
                            p.time_fields = None;
                        }
                        cx.notify();
                    },
                )));
        } else if let Some(c) = tl.selected() {
            for (index, (label, dest)) in [
                ("上一段", tl.active.checked_sub(1)),
                ("下一段", Some(tl.active + 1)),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(clip) = dest.and_then(|i| tl.clips.get(i)).copied() {
                    times = times.child(
                        control(("jump-clip", index), label, false)
                            .tab_index(0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.player_seek_to(clip.start, cx)
                            })),
                    );
                }
            }
            times = times
                .child(note(format!(
                    "{} / {}   {} – {}",
                    tl.active + 1,
                    tl.clips.len(),
                    stamp(c.start),
                    stamp(c.end)
                )))
                .child(
                    control("time-set", "精确时间", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, w, cx| this.time_entry(w, cx))),
                )
                .child(
                    control("play-kept", "播放保留内容", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, w, cx| this.player_preview_trim(w, cx))),
                );
        } else {
            times = times.child(note("请先恢复至少一个片段"));
        }
        let mut tools = row();
        for (index, (label, cut, enabled)) in [
            ("在播放头拆分", Cut::Split, tl.can_split(pos)),
            ("删除当前段", Cut::Remove, tl.selected().is_some()),
            ("撤销", Cut::Undo, !tl.undo.is_empty()),
            ("重做", Cut::Redo, !tl.redo.is_empty()),
            ("恢复整段", Cut::Reset, true),
        ]
        .into_iter()
        .enumerate()
        {
            let item = control(("cut", index), label, false);
            tools = tools.child(if enabled {
                item.tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| this.edit_cut(cut, cx)))
            } else {
                item.opacity(0.45).cursor_default()
            });
        }
        toolbar::group()
            .px(px(15.))
            .py(px(10.))
            .gap(px(6.))
            .child(
                row()
                    .child(note(format!("{} / {}", stamp(pos), stamp(p.duration_ms))))
                    .child(
                        note(format!(
                            "{} {}  ·  {} {}",
                            tr("保留"),
                            stamp(tl.total()),
                            tr("原片"),
                            stamp(p.duration_ms)
                        ))
                        .text_color(field_focus_color()),
                    ),
            )
            .when(!p.markers.is_empty(), |column| {
                column.child(self.spot("整理图文步骤", self.marker_controls(p, pos, cx)))
            })
            .child(bar)
            .child(times)
            .child(tools)
    }
}
