//! Keep source availability separate from saved edits and one-off consent.
use super::*;
use host_recording::{AudioRoute, EditData, ExportAudio, Project};

pub(super) fn needs_probe(project: &Project) -> bool {
    // Older recoveries could inherit the interrupted take's duration and
    // track list even when only a silent video was recovered.
    project.duration_ms == 0
        || (project.captured_tracks.is_none()
            && (project.tracks.is_empty()
                || matches!(project.status.as_str(), "recovered" | "interrupted")))
}

pub(super) fn apply_probe(project: &mut Project, streams: Vec<String>) {
    // A muxed stream only tells us whether audio is present. It cannot
    // distinguish a single source from two sources mixed into one stream.
    if streams.is_empty() || project.tracks.is_empty() {
        project.tracks = streams;
    }
}

pub(super) fn project_warning(project: &Project, card: bool) -> Option<String> {
    let mut parts = Vec::new();
    if !project.track_warning.is_empty() {
        parts.push(tr(&project.track_warning).to_owned());
    } else if card {
        let declared = u8::from(!project.system_track.is_empty())
            | (u8::from(!project.microphone_track.is_empty()) << 1);
        if project.expected_tracks() & !declared != 0 {
            parts.push(tr("分轨不全，暂时无法单独调整音轨。").to_owned());
        }
    }
    if project.pending_track_bytes > 0 {
        parts.push(platform_win::tr_format!(
            "待恢复分轨占用 {bytes}",
            "Pending tracks use {bytes}",
            "待恢復分軌佔用 {bytes}",
            bytes = size_text(project.pending_track_bytes)
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AudioAction {
    Preview,
    Audition,
    Export,
    Original,
    Unmute,
}

pub(super) struct EditorAudio {
    pub application: bool,
    pub mix: ExportAudio,
    pub warning: Option<String>,
    pub route: AudioRoute,
    pub split: bool,
    pub prompt: Option<AudioAction>,
    pub preview_original: bool,
}

impl EditorAudio {
    pub fn new(project: &Project, plan: Option<&EditData>, split: bool) -> Self {
        let volume =
            |value: Option<u32>| value.filter(|v| VOLUME_LEVELS.contains(v)).unwrap_or(100);
        let mut audio = Self {
            application: project.tracks.iter().any(|track| track == "application"),
            warning: project_warning(project, false),
            mix: ExportAudio {
                mute: plan.is_some_and(|p| p.mute),
                volume_percent: volume(plan.map(|p| p.volume_percent)),
                system_mute: plan.is_some_and(|p| p.system_mute),
                system_volume_percent: volume(plan.map(|p| p.system_volume_percent)),
                microphone_mute: plan.is_some_and(|p| p.microphone_mute),
                microphone_volume_percent: volume(plan.map(|p| p.microphone_volume_percent)),
                system_track: project.system_track.clone(),
                microphone_track: project.microphone_track.clone(),
                expected_tracks: project.expected_tracks(),
                mixed_audio: project.has_mix(),
                allow_original: false,
            },
            route: AudioRoute::Silent,
            split,
            prompt: None,
            preview_original: false,
        };
        audio.check();
        audio
    }

    pub fn reload(&mut self, project: &Project, split: bool) {
        self.application = project.tracks.iter().any(|track| track == "application");
        self.split = split;
        self.warning = project_warning(project, false);
        self.mix.expected_tracks = project.expected_tracks();
        self.mix.mixed_audio = project.has_mix();
        self.mix.system_track.clone_from(&project.system_track);
        self.mix
            .microphone_track
            .clone_from(&project.microphone_track);
        self.reset();
    }
    pub fn reset(&mut self) {
        self.prompt = None;
        self.preview_original = false;
        self.check();
    }

    fn check(&mut self) {
        self.route = self.mix.route_with_split(|| self.split);
        if self.route != AudioRoute::Confirm {
            self.preview_original = false;
        }
    }

    pub fn has_track(&self, bit: u8) -> bool {
        self.split && self.mix.expected_tracks & bit != 0
    }

    pub fn incomplete(&self) -> bool {
        self.mix.mixed_audio
            && !self.split
            && (self.mix.expected_tracks != 0 || self.route == AudioRoute::Confirm)
    }

    pub fn needs_unmute(&self) -> bool {
        self.mix.mixed_audio && !self.split && !self.mix.mute && self.route == AudioRoute::Silent
    }

    pub fn original_bypasses_edits(&self) -> bool {
        let m = &self.mix;
        m.mixed_audio
            && (m.mute
                || m.system_mute
                || m.microphone_mute
                || m.volume_percent != 100
                || m.system_volume_percent != 100
                || m.microphone_volume_percent != 100)
    }

    pub fn preview(&mut self) -> Option<ExportAudio> {
        self.prepare(AudioAction::Preview, self.preview_original)
    }

    pub fn audition(&mut self, confirmed: bool) -> Option<ExportAudio> {
        self.preview_original = false;
        self.prepare(AudioAction::Audition, confirmed)
    }

    pub fn end_audition(&mut self) {
        self.preview_original = false;
        if self.prompt == Some(AudioAction::Audition) {
            self.prompt = None;
        }
    }

    pub fn export(&mut self, gif: bool, confirmed: bool) -> Option<ExportAudio> {
        self.prompt = None;
        if gif {
            return Some(ExportAudio {
                mute: true,
                ..self.mix.clone()
            });
        }
        self.prepare(AudioAction::Export, confirmed)
    }

    fn prepare(&mut self, action: AudioAction, confirmed: bool) -> Option<ExportAudio> {
        self.check();
        if self.prompt == Some(action) {
            self.prompt = None;
        }
        let mut audio = self.mix.clone();
        if self.route == AudioRoute::Confirm {
            if !confirmed {
                self.prompt = Some(action);
                return None;
            }
            audio.allow_original = true;
        }
        Some(audio)
    }
}

impl Page {
    pub(super) fn prompt_audio(&mut self, action: AudioAction, cx: &mut Context<Self>) {
        if let Some(p) = self.player.as_mut() {
            p.cancel_audition(cx);
            p.audio.prompt = Some(action);
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }

    fn confirm_audio(
        &mut self,
        action: AudioAction,
        expected_cut: Option<pauses::Audition>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.audio.prompt != Some(action)
            || (action == AudioAction::Audition && p.audition != expected_cut)
        {
            return;
        }
        p.audio.prompt = None;
        match action {
            AudioAction::Audition => {
                if let Some(mut part) = expected_cut
                    && !self.status.active()
                    && !p.playing
                    && !p.timeline.dragging()
                    && p.position_ms == part.range.start
                {
                    part.allow_original = true;
                    p.playing = true;
                    self.player_seek_part(part.range.start, Some(part), cx);
                    self.start_player_tick(w, cx);
                } else {
                    p.cancel_audition(cx);
                }
            }
            AudioAction::Preview
                if p.audition.is_none()
                    && !self.status.active()
                    && !p.timeline.clips.is_empty() =>
            {
                p.audio.preview_original = true;
                p.playing = true;
                let position = p.position_ms;
                self.player_seek_to(position, cx);
                self.start_player_tick(w, cx);
            }
            AudioAction::Preview => (),
            AudioAction::Export => self.player_start_export(true, cx),
            AudioAction::Original => self.open_video(false, false, cx),
            AudioAction::Unmute => {
                p.audio.mix.microphone_mute = false;
                p.audio.mix.system_mute = false;
                self.apply_mix(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn audio_notice(&self, p: &PlayerState, cx: &mut Context<Self>) -> Option<Div> {
        let audio = &p.audio;
        let message = match audio.prompt {
            Some(AudioAction::Original) => "播放原片会跳过声音编辑，可能包含已静音的人声。",
            Some(AudioAction::Unmute) => "取消全部静音将恢复原片声音，可能包含已静音的人声。",
            Some(_) => "原片混音会跳过分轨音量和静音设置，可能包含已静音的人声。",
            None if !audio.mix.mixed_audio => "原片无声",
            None if audio.route == AudioRoute::Silent && audio.incomplete() => {
                "分轨不全，全部音轨已静音。"
            }
            None if audio.route == AudioRoute::Silent => "全部音轨已静音",
            None if audio.route == AudioRoute::Fallback => "分轨不全，预览和视频导出改用原片混音。",
            None if p.playing
                && (audio.preview_original || p.audition.is_some_and(|a| a.allow_original)) =>
            {
                "本次预览使用原片混音，分轨音量和静音设置暂不生效。"
            }
            None if audio.route == AudioRoute::Confirm => {
                "分轨不全，预览或导出视频前请确认是否使用原片混音。"
            }
            None => return None,
        };
        let mut notice = div().flex().flex_col().gap(px(6.)).child(
            note(message).when(audio.incomplete() || audio.prompt.is_some(), |d| {
                d.text_color(rgb(0x9c580c))
            }),
        );
        if audio.prompt.is_none() && !audio.incomplete() {
            return Some(notice);
        }
        let mut buttons = div().flex().flex_wrap().items_center().gap(px(6.));
        if audio.incomplete() && !self.status.active() && !p.exporting {
            let pending = self.pending_recovery > 0
                && self
                    .projects
                    .iter()
                    .any(|project| p.target.matches(project) && project.pending_track_bytes > 0);
            buttons = buttons.child(
                control(
                    "retry-tracks",
                    if self.recovering {
                        "正在恢复录制，请稍候"
                    } else if !pending {
                        "重新检查分轨"
                    } else if self.pending_recovery > 1 {
                        "重试全部待恢复录制"
                    } else {
                        "重试恢复分轨"
                    },
                    false,
                )
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.recovering {
                        return;
                    }
                    if let Some(p) = this.player.as_mut() {
                        p.cancel_audition(cx);
                        p.audio.reset();
                        if p.playing {
                            p.position_ms = player_position(p);
                            p.stop_preview(cx);
                            p.play_started = None;
                            p.playing = false;
                            p.loading = false;
                        }
                    }
                    if pending {
                        this.recover_recordings(cx);
                    } else {
                        // A previously saved WAV can go offline after opening.
                        // Recheck its path without recovering unrelated sessions.
                        this.refresh_projects(cx);
                        cx.notify();
                    }
                })),
            );
        }
        if let Some(action) = audio.prompt {
            let expected_cut = p.audition;
            let label = match action {
                AudioAction::Preview => "本次用原混音预览",
                AudioAction::Audition => platform_win::locale::pick(
                    "仅用原混音试听这处切口",
                    "Use original mix for this cut only",
                    "僅用原混音試聽這處切口",
                ),
                AudioAction::Export => "本次用原混音导出",
                AudioAction::Original => "仍然播放原片",
                AudioAction::Unmute => "取消全部静音",
            };
            buttons = buttons
                .child(
                    control("audio-confirm", label, false)
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.confirm_audio(action, expected_cut, w, cx)
                        })),
                )
                .child(
                    control("audio-cancel", "取消", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                if p.audio.prompt == Some(AudioAction::Audition) {
                                    p.cancel_audition(cx);
                                }
                                p.audio.prompt = None;
                            }
                            cx.notify();
                        })),
                );
        }
        notice = notice.child(buttons);
        Some(notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing_tracks() -> EditorAudio {
        EditorAudio::new(
            &Project {
                tracks: host_recording::tracks_from_mask(3),
                ..Default::default()
            },
            None,
            false,
        )
    }

    #[test]
    fn application_mixer_keeps_a_distinct_label_in_the_playback_slot() {
        let mut project = Project {
            tracks: vec!["application".into(), "microphone".into()],
            ..Default::default()
        };
        apply_probe(&mut project, vec!["audio".into()]);
        let mut audio = EditorAudio::new(&project, None, true);
        assert!(audio.application && audio.has_track(1) && audio.has_track(2));
        project.tracks = host_recording::tracks_from_mask(3);
        audio.reload(&project, true);
        assert!(!audio.application && audio.has_track(1) && audio.has_track(2));
    }

    #[test]
    fn old_duration_does_not_prove_streams_exist() {
        let mut old = Project {
            duration_ms: 3000,
            status: "saved".into(),
            ..Default::default()
        };
        assert!(needs_probe(&old));
        apply_probe(&mut old, vec!["audio".into()]);
        assert!(!needs_probe(&old));
        old.status = "recovered".into();
        old.tracks = host_recording::tracks_from_mask(3);
        assert!(needs_probe(&old));
        apply_probe(&mut old, vec![]);
        assert!(!old.has_mix());
        old.captured_tracks = Some(3);
        assert!(!needs_probe(&old));
    }

    #[test]
    fn probe_preserves_source_identity_but_respects_silent_media() {
        let mut project = Project {
            tracks: host_recording::tracks_from_mask(3),
            ..Default::default()
        };
        apply_probe(&mut project, vec!["audio".into()]);
        assert_eq!(project.expected_tracks(), 3);
        apply_probe(&mut project, vec![]);
        let mut audio = EditorAudio::new(&project, None, false);
        assert_eq!(audio.preview().unwrap().route(), AudioRoute::Silent);
        assert!(!audio.needs_unmute());
        apply_probe(&mut project, vec!["audio".into()]);
        audio.reload(&project, false);
        assert_eq!(audio.route, AudioRoute::Original);
    }
    #[test]
    fn preview_consent_never_authorizes_export_or_overwrites_mutes() {
        let mut audio = missing_tracks();
        assert_eq!(audio.route, AudioRoute::Fallback);
        audio.mix.microphone_mute = true;
        assert!(audio.preview().is_none());
        assert_eq!(audio.prompt.take(), Some(AudioAction::Preview));
        audio.preview_original = true;
        assert_eq!(audio.preview().unwrap().route(), AudioRoute::Fallback);
        assert!(audio.export(false, false).is_none());
        assert_eq!(audio.prompt.take(), Some(AudioAction::Export));
        assert_eq!(
            audio.export(false, true).unwrap().route(),
            AudioRoute::Fallback
        );
        assert!(audio.export(false, false).is_none());
        assert!(audio.mix.microphone_mute);
        assert!(!audio.mix.allow_original);
        assert_eq!(
            audio.export(true, false).unwrap().route(),
            AudioRoute::Silent
        );
        assert_eq!(audio.prompt, None);
        audio.reset();
        assert!(audio.preview().is_none());
    }

    #[test]
    fn cut_consent_stays_out_of_continuous_playback_and_export() {
        let mut audio = missing_tracks();
        audio.mix.microphone_mute = true;
        audio.preview_original = true;
        assert!(audio.audition(false).is_none());
        assert_eq!(audio.prompt, Some(AudioAction::Audition));
        assert!(!audio.preview_original);
        audio.end_audition();
        assert_eq!(audio.prompt, None);

        // Consent for the two sides comes only from the requested cut.
        for _ in 0..2 {
            let playback = audio.audition(true).unwrap();
            assert!(playback.allow_original);
            assert!(playback.microphone_mute);
            assert!(!audio.mix.allow_original && !audio.preview_original);
        }
        audio.end_audition();
        assert!(audio.preview().is_none());
        assert_eq!(audio.prompt, Some(AudioAction::Preview));
        assert!(audio.export(false, false).is_none());
        audio.end_audition();
        assert_eq!(audio.prompt, Some(AudioAction::Export));
    }

    #[test]
    fn cut_preview_respects_master_and_track_mutes() {
        let mut audio = missing_tracks();
        audio.mix.mute = true;
        assert_eq!(audio.audition(false).unwrap().route(), AudioRoute::Silent);
        audio.mix.mute = false;
        audio.mix.system_mute = true;
        audio.mix.microphone_mute = true;
        assert_eq!(audio.audition(true).unwrap().route(), AudioRoute::Silent);
        assert_eq!(audio.prompt, None);
    }

    #[test]
    fn missing_muted_tracks_stay_silent_and_can_be_unmuted() {
        let mut audio = missing_tracks();
        audio.mix.system_mute = true;
        audio.mix.microphone_mute = true;
        assert_eq!(
            audio.export(false, true).unwrap().route(),
            AudioRoute::Silent
        );
        assert!(audio.needs_unmute());
        audio.mix.system_mute = false;
        audio.mix.microphone_mute = false;
        audio.mix.system_volume_percent = 50;
        assert!(audio.export(false, false).is_none());
        audio.mix.mute = true;
        assert_eq!(audio.preview().unwrap().route(), AudioRoute::Silent);
        assert!(!audio.needs_unmute());
    }
}
