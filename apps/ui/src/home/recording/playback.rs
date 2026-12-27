//! Workbench playback control. Preview owns the decoder queue and cancellation,
//! and project jobs own draft persistence. Keep one tick task for this page.
use super::*;

pub(super) fn player_position(player: &PlayerState) -> u64 {
    if player.playing
        && let Some(started) = player.play_started
    {
        let current = player
            .start_ms
            .saturating_add(started.elapsed().as_millis() as u64);
        if player.duration_ms > 0 {
            current.min(player.duration_ms)
        } else {
            current
        }
    } else {
        player.position_ms
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PlaybackStep {
    Continue,
    Seek(u64),
    Finish { last: usize, end: u64 },
}

// A split alone keeps the current decoder. Only a removed interval
// requires seeking to the start of the next continuous run.
fn playback_step(timeline: &Timeline, position: u64, ended: bool) -> Option<PlaybackStep> {
    let (last, end) = timeline.continuous_run()?;
    Some(if !ended && position < end {
        PlaybackStep::Continue
    } else if let Some(next) = timeline.clips.get(last + 1) {
        PlaybackStep::Seek(next.start)
    } else {
        PlaybackStep::Finish { last, end }
    })
}

impl Page {
    pub(super) fn probing(&self, id: &str) -> bool {
        self.probe_task
            .as_ref()
            .is_some_and(|(active, _)| active == id)
    }

    pub(super) fn player_open(
        &mut self,
        index: usize,
        play: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status_sync.open_requested = false;
        self.open_after_refresh = None;
        if !self.visible
            || self.player.is_some()
            || self.probe_task.is_some()
            || self.library.running
        {
            return;
        }
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if self.jobs.busy(&project.id) {
            return;
        }
        if project.missing || project.removed {
            self.message = Some("录制文件已缺失".to_owned());
            cx.notify();
            return;
        }
        self.mic_check = None;
        self.mic_tick = None;
        if !self.recovering {
            self.recovery_message = None;
        }
        self.message = None;
        self.confirm_delete = None;
        self.library.confirm = None;
        let target = project.target();
        let lookup = target.clone();
        let id = target.id.clone();
        self.jobs.notes.remove(&target.id);
        let task = cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut probe = host_recording::load_project_for_edit(&lookup)?;
                    if audio::needs_probe(&probe) {
                        let (duration, tracks) = host_recording::media_info(&probe.path)?;
                        probe.duration_ms = duration;
                        audio::apply_probe(&mut probe, tracks);
                    }
                    let split = probe.split_available();
                    Ok::<_, &'static str>((probe, split))
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.probe_task = None;
                cx.notify();
                if !this.visible
                    || this.player.is_some()
                    || this.status.active()
                    || this.jobs.busy(&target.id)
                {
                    return;
                }
                let Some(item) = this.projects.iter_mut().find(|p| target.matches(p)) else {
                    this.message = Some("项目已变更，请重新打开后编辑".into());
                    return;
                };
                match result {
                    Ok((probe, split)) => {
                        if !projects::can_open(item, &probe) {
                            this.message = Some("项目已变更，请重新打开后编辑".into());
                            this.refresh_projects(cx);
                            return;
                        }
                        item.duration_ms = probe.duration_ms;
                        item.tracks.clone_from(&probe.tracks);
                        this.load_project(probe, split, play, w, cx);
                    }
                    Err(message) => {
                        this.jobs.notes.insert(target.id, tr(message).to_owned());
                    }
                }
            });
        });
        self.probe_task = Some((id, task));
        cx.notify();
    }

    pub(super) fn load_project(
        &mut self,
        project: host_recording::Project,
        split: bool,
        play: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duration_ms = project.duration_ms;
        let plan = host_recording::latest_edit_plan(&project);
        let timeline = Timeline::new(duration_ms, plan.as_ref());
        let trim_start_ms = timeline.selected().map_or(0, |c| c.start);
        let options = plan
            .as_ref()
            .map(|p| p.options.clone())
            .filter(|o| o.valid() && o.zooms.iter().all(|z| z.end <= duration_ms))
            .unwrap_or_default();
        let audio = EditorAudio::new(&project, plan.as_ref(), split);
        let annotations = plan
            .as_ref()
            .map(|plan| plan.annotations.clone())
            .unwrap_or_default();
        let annotation_input = input::field(
            cx,
            w,
            "标注文字",
            "输入文字标注（最多 200 个字符）",
            0,
            String::new(),
        );
        annotation_input.update(cx, |field, _| field.compact = true);
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.rename = None;
        self.player = Some(PlayerState {
            target: project.target(),
            draft: Draft::new(&project),
            name: project.name,
            markers: markers::for_source(project.markers_ms, duration_ms),
            chapters: None,
            intervals: None,
            steps: None,
            duration_ms,
            position_ms: 0,
            playing: play && !self.status.active() && !timeline.clips.is_empty(),
            start_ms: 0,
            play_started: None,
            session: None,
            preview: Default::default(),
            image: None,
            presented: None,
            loading: true,
            error: None,
            bar_bounds: Rc::new(RefCell::new(None)),
            timeline,
            time_fields: None,
            pick_zoom: None,
            preview_bounds: Rc::new(RefCell::new(None)),
            last_scrub: None,
            dimensions: (project.width, project.height),
            audio,
            annotations,
            annotation_input,
            idle_suggestions: Vec::new(),
            pauses: None,
            audition: None,
            idle_note: None,
            idle_cancel: None,
            idle_task: None,
            pin_task: None,
            options,
            output: project.last_export,
            exporting: false,
            export_cancel: None,
            export_progress: None,
            export_note: None,
            export_task: None,
        });
        w.focus(&self.focus, cx);
        cx.emit(EditorChanged);
        self.player_seek_to(trim_start_ms, cx);
        self.start_player_tick(w, cx);
        cx.notify();
    }

    pub(super) fn start_player_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.player_tick.is_some() {
            return;
        }
        let task = cx.spawn_in(w, async move |this, cx| {
            let mut delay = 50;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let alive = this.update_in(cx, |this, w, cx| {
                    if this
                        .player
                        .as_ref()
                        .filter(|p| !p.timeline.dragging())
                        .filter(|p| p.draft.error.is_none())
                        .and_then(|p| p.draft.dirty)
                        .is_some_and(|time| time.elapsed() >= Duration::from_millis(850))
                    {
                        this.player_save_edit(cx);
                    }
                    let Some(player) = this.player.as_mut() else {
                        return false;
                    };
                    delay = if player.session.is_some() { 50 } else { 180 };
                    if player.steps.as_ref().is_some_and(steps::Review::writing) {
                        cx.notify();
                    }
                    if player.session.is_none() && !player.exporting {
                        return true;
                    }
                    let mut ended = false;
                    if let Some(session) = player.session.as_ref() {
                        if session.audio_failed() {
                            player.error = Some("音频输出不可用，继续静音预览".into());
                        }
                        // Read completion first so the final frame can't arrive
                        // between an empty poll and deciding to end the session.
                        let finished = session.finished();
                        if let Some(frame) = session.take_latest()
                            && let Some(pixels) =
                                image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
                        {
                            let next =
                                Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]));
                            player.presented = Some(frame.point);
                            if let Some(old) = player.image.replace(next) {
                                cx.drop_image(old, Some(w));
                            }
                            player.loading = false;
                            if player.playing {
                                player.play_started.get_or_insert_with(Instant::now);
                            } else {
                                ended = true;
                            }
                        } else if finished {
                            if player.loading {
                                player.clear_image(cx);
                                player.loading = false;
                                player.error = Some("无法读取预览画面，请尝试播放原片".to_owned());
                                player.playing = false;
                            }
                            ended = true;
                        }
                    }
                    if player.playing {
                        let pos = player_position(player);
                        if let Some(part) = player.audition {
                            if ended || pos >= part.range.end {
                                if let Some(next) = part.after() {
                                    this.player_seek_part(next.range.start, Some(next), cx);
                                    return true;
                                }
                                player.position_ms = part.range.end;
                                player.playing = false;
                                player.play_started = None;
                                player.stop_preview(cx);
                            } else {
                                player.position_ms = pos;
                            }
                            cx.notify();
                            return true;
                        }
                        match playback_step(&player.timeline, pos, ended) {
                            Some(PlaybackStep::Seek(next)) => {
                                this.player_seek_to(next, cx);
                                return true;
                            }
                            Some(PlaybackStep::Finish { last, end }) => {
                                player.timeline.active = last;
                                player.position_ms = end;
                                player.playing = false;
                                player.play_started = None;
                                ended = true;
                            }
                            Some(PlaybackStep::Continue) => {
                                player.timeline.locate(pos, false);
                                player.position_ms = pos;
                            }
                            None => {}
                        }
                    }
                    if ended {
                        player.stop_preview(cx);
                    }
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        });
        self.player_tick = Some(task);
    }

    pub(super) fn player_preview_trim(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let Some(first) = player.timeline.clips.first().copied() else {
            return;
        };
        if self.status.active() {
            return;
        }
        player.cancel_audition(cx);
        player.audio.preview_original = false;
        player.playing = true;
        self.player_seek_to(first.start, cx);
        self.start_player_tick(w, cx);
    }

    pub(super) fn apply_mix(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.player.as_mut() {
            p.audio.reset();
            p.changed(cx);
        }
        if let Some(player) = self.player.as_ref()
            && player.playing
        {
            self.player_seek_to(player_position(player), cx);
        }
        cx.notify();
    }

    pub(super) fn player_toggle_mute(&mut self, track: usize, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            let mix = &mut player.audio.mix;
            let mute = match track {
                1 => &mut mix.system_mute,
                2 => &mut mix.microphone_mute,
                _ => &mut mix.mute,
            };
            *mute = !*mute;
        }
        self.apply_mix(cx);
    }

    pub(super) fn player_toggle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else {
            return;
        };
        if player.playing {
            let position = player_position(player);
            let pending = player.loading;
            if let Some(player) = self.player.as_mut() {
                player.position_ms = position;
                player.playing = false;
                player.play_started = None;
                player.stop_preview(cx);
                player.loading = false;
            }
            if pending {
                self.player_seek_to(position, cx);
            }
            cx.notify();
            return;
        }
        if self.status.active() || player.timeline.clips.is_empty() {
            return;
        }
        let position = player.position_ms;
        if let Some(player) = self.player.as_mut() {
            player.cancel_audition(cx);
            player.audio.preview_original = false;
            player.playing = true;
        }
        self.player_seek_to(position, cx);
        self.start_player_tick(w, cx);
    }

    pub(super) fn player_step(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else {
            return;
        };
        let current = player_position(player) as i64;
        let duration = player.duration_ms as i64;
        let target = (current + delta_ms).clamp(0, duration.max(0)) as u64;
        self.player_seek_to(target, cx);
    }
}

#[cfg(test)]
#[test]
fn playback_step_preserves_contiguous_clips_skips_gaps_and_finishes_at_trim() {
    use PlaybackStep::*;
    use host_recording::Clip;
    let mut timeline = Timeline::new(9_000, None);
    timeline.clips = vec![
        Clip {
            start: 0,
            end: 1_000,
        },
        Clip {
            start: 1_000,
            end: 3_000,
        },
        Clip {
            start: 5_000,
            end: 7_000,
        },
    ];
    assert_eq!(playback_step(&timeline, 1_000, false), Some(Continue));
    assert_eq!(playback_step(&timeline, 3_000, false), Some(Seek(5_000)));
    assert_eq!(playback_step(&timeline, 2_999, true), Some(Seek(5_000)));
    timeline.active = 2;
    let finish = Some(Finish {
        last: 2,
        end: 7_000,
    });
    assert_eq!(playback_step(&timeline, 7_100, false), finish);
    assert_eq!(playback_step(&timeline, 6_980, true), finish);
    timeline.clips.clear();
    assert_eq!(playback_step(&timeline, 0, true), None);
}
