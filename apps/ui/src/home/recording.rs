//! 录屏工作台、录制历史和剪辑预览。
mod application;
mod audio;
mod chapters;
mod editor;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod intervals;
mod library;
mod markers;
mod pauses;
mod playback;
use playback::player_position;
mod preflight;
mod preview;
mod projects;
use projects::{AfterSave, Draft, ProjectJobs};
mod recovery;
mod status_sync;
mod steps;
mod timeline;
mod workbench;
mod zoom;
use super::*;
use audio::{AudioAction, EditorAudio};
use highlighter_host::{
    home::{
        RECORD_PAUSE, RECORD_RECOVER, RECORD_RECOVERY_STATUS, RECORD_REGION, RECORD_RESUME,
        RECORD_SHOW_BAR, RECORD_START,
        RECORD_START_WINDOW, RECORD_STATUS, RECORD_STOP,
    },
    recording as host_recording,
    settings::recording::{
        self as recording_settings, COUNTDOWNS, FRAME_RATES, GAIN_LEVELS, QUALITY_LEVELS,
        RecordingSettings, countdown_key, frame_rate_key, gain_key, quality_key,
    },
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use timeline::{Cut, Timeline};

// All three reviews expand in the current editor. Keep their padding and
// surface identical so switching between source and edited time is stable.
fn review_panel() -> Div {
    let t = general::colors();
    div()
        .flex()
        .flex_col()
        .gap(px(if general::compact() { 4. } else { 6. }))
        .p(px(if general::compact() { 8. } else { 10. }))
        .rounded(general::edge(8.))
        .border_1()
        .border_color(gpui::rgb(t.divider))
        .bg(gpui::rgb(t.raised))
        .text_color(gpui::rgb(t.ink))
}

const VOLUME_LEVELS: [u32; 4] = [50, 100, 150, 200];
fn volume_key(volume: u32) -> &'static str {
    match volume {
        50 => "音量 50%",
        150 => "音量 150%",
        200 => "音量 200%",
        _ => "音量 100%",
    }
}
struct AnalysisCancel(Arc<AtomicBool>);
impl AnalysisCancel {
    // Read the user's cancellation decision while the guard is still alive.
    // A late result must not consume the newer job's cancellation guard.
    fn take_cancelled(slot: &mut Option<Self>, token: &Arc<AtomicBool>) -> Option<bool> {
        let guard = slot.take_if(|guard| Arc::ptr_eq(&guard.0, token))?;
        Some(guard.0.load(Ordering::Acquire))
    }
}
impl Drop for AnalysisCancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
struct PlayerState {
    target: host_recording::ProjectTarget,
    name: String,
    duration_ms: u64,
    markers: Arc<[u64]>,
    chapters: Option<chapters::Review>,
    intervals: Option<intervals::Review>,
    steps: Option<steps::Review>,
    position_ms: u64,
    playing: bool,
    start_ms: u64,
    play_started: Option<Instant>,
    session: Option<host_recording::PlayerSession>,
    preview: preview::Preview,
    image: Option<Arc<gpui::RenderImage>>,
    presented: Option<host_recording::FramePoint>,
    loading: bool,
    error: Option<String>,
    bar_bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    timeline: Timeline,
    time_fields: Option<[Entity<input::TextInput>; 2]>,
    pick_zoom: Option<usize>,
    preview_bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    last_scrub: Option<Instant>,
    draft: Draft,
    dimensions: (u32, u32),
    audio: EditorAudio,
    annotations: Vec<host_recording::TextAnnotation>,
    annotation_input: Entity<input::TextInput>,
    idle_suggestions: Vec<host_recording::IdleSuggestion>,
    pauses: Option<pauses::Review>,
    audition: Option<pauses::Audition>,
    idle_note: Option<String>,
    idle_cancel: Option<AnalysisCancel>,
    idle_task: Option<gpui::Task<()>>,
    pin_task: Option<gpui::Task<()>>,
    options: host_recording::ExportOptions,
    output: String,
    exporting: bool,
    export_cancel: Option<Arc<AtomicBool>>,
    export_progress: Option<Arc<AtomicU32>>,
    export_note: Option<String>,
    export_task: Option<gpui::Task<()>>,
}

impl PlayerState {
    fn clear_image(&mut self, cx: &mut gpui::App) {
        self.presented = None;
        self.pin_task = None;
        if let Some(old) = self.image.take() {
            cx.drop_image(old, None);
        }
    }

    fn changed(&mut self, cx: &mut Context<Page>) {
        self.cancel_audition(cx);
        self.draft.changed();
        if let Some(review) = &mut self.chapters {
            review.recheck(&self.timeline.clips);
        }
        if self.pauses.take().is_some() {
            self.idle_note = Some(pauses::changed().into());
        }
    }
    fn plan(&self) -> host_recording::EditData {
        host_recording::EditData {
            trim_start_ms: self.timeline.clips.first().map_or(0, |c| c.start),
            trim_end_ms: self.timeline.clips.last().map_or(0, |c| c.end),
            clips: Some(self.timeline.clips.clone()),
            options: self.options.clone(),
            mute: self.audio.mix.mute,
            volume_percent: self.audio.mix.volume_percent,
            system_mute: self.audio.mix.system_mute,
            system_volume_percent: self.audio.mix.system_volume_percent,
            microphone_mute: self.audio.mix.microphone_mute,
            microphone_volume_percent: self.audio.mix.microphone_volume_percent,
            annotations: self.annotations.clone(),
        }
    }
}

fn duration_ms_text(ms: u64) -> String {
    duration_text((ms / 1000).min(u64::from(u32::MAX)) as u32)
}
fn project_status_label(status: &str) -> &'static str {
    match status {
        "interrupted" => "录制中断",
        "recovered" => "已恢复",
        "legacy" => "历史录制",
        _ => "已保存",
    }
}
fn project_mode_label(mode: &str) -> &'static str {
    match mode {
        "region" => "区域录制",
        "window" => "录制窗口",
        "display" => "录制显示器",
        _ => "",
    }
}
fn project_tracks_text(tracks: &[String]) -> String {
    if tracks.is_empty() {
        return tr("无声").to_owned();
    }
    tracks
        .iter()
        .map(|track| match track.as_str() {
            "system" => tr("系统声音"),
            "application" => tr("应用声音"),
            "microphone" => tr("麦克风"),
            "audio" => tr("音频"),
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

pub(super) struct EditorChanged;
impl gpui::EventEmitter<EditorChanged> for Page {}

pub(super) struct Page {
    owner: usize,
    scroll: gpui::ScrollHandle,
    settings: RecordingSettings,
    monitors: Vec<host_recording::MonitorInfo>,
    selected: String,
    windows: Vec<host_recording::WindowInfo>,
    selected_window: isize,
    mode: String,
    microphones: Vec<host_recording::MicrophoneInfo>,
    mic_check: Option<host_recording::MicCheck>,
    mic_tick: Option<gpui::Task<()>>,
    picking_directory: bool,
    status: host_recording::Status,
    status_known: bool,
    last_output: Option<String>,
    open_after_refresh: Option<String>,
    window_task: Option<gpui::Task<()>>,
    target_wait: motion::Waiting,
    application_prompt: Option<gpui::Task<()>>,
    window_error: Option<&'static str>,
    history_all: bool,
    history_filter: &'static str,
    history_page: usize,
    history_changed: motion::Pulse,
    history_wait: motion::Waiting,
    probe_wait: motion::Waiting,
    settings_receipt: motion::Receipt,
    rename: Option<(host_recording::ProjectTarget, Entity<input::TextInput>)>,
    recovering: bool,
    pending_recovery: usize,
    published: recovery::Published,
    recovery_message: Option<String>,
    projects: Vec<host_recording::Project>,
    library: library::Library,
    project_thumbnails: HashMap<String, Option<Arc<gpui::Image>>>,
    project_thumb_tasks: HashMap<String, gpui::Task<()>>,
    project_refresh_task: Option<gpui::Task<()>>,
    jobs: ProjectJobs,
    confirm_delete: Option<(host_recording::ProjectTarget, [String; 2], bool)>,
    player: Option<PlayerState>,
    player_tick: Option<gpui::Task<()>>,
    probe_task: Option<(String, gpui::Task<()>)>,
    message: Option<String>,
    visible: bool,
    status_sync: status_sync::StatusSync,
    window: gpui::AnyWindowHandle,
    pub(super) hit: Option<search::Highlight>,
    focus: FocusHandle,
    picker: filter_popup::Picker,
}

fn idle_status() -> host_recording::Status {
    host_recording::Status {
        phase: host_recording::PHASE_IDLE,
        ..Default::default()
    }
}
fn duration_text(seconds: u32) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}
fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < units.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", units[unit])
}

impl Page {
    pub(super) fn save_receipt(&self) -> Option<&motion::Receipt> {
        (!self.status.active() && self.message.is_none() && self.player.is_none())
            .then_some(&self.settings_receipt)
    }

    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_phase(&mut self, phase: u8) {
        self.status = host_recording::Status { phase, ..idle_status() };
        self.status_known = true;
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>, owner: HWND) -> Self {
        Self::with_settings(w, cx, owner, RecordingSettings::load())
    }

    pub(super) fn with_settings(
        w: &mut Window,
        cx: &mut Context<Self>,
        owner: HWND,
        settings: RecordingSettings,
    ) -> Self {
        let selected = settings.last_display_id.clone();
        let mode = if recording_settings::MODES.contains(&settings.last_mode.as_str()) {
            settings.last_mode.clone()
        } else {
            recording_settings::DEFAULT_MODE.to_owned()
        };
        let picker = filter_popup::Picker::new(w, cx);
        Self {
            owner: owner as usize,
            scroll: gpui::ScrollHandle::new(),
            settings,
            monitors: Vec::new(),
            selected,
            windows: Vec::new(),
            selected_window: 0,
            mode,
            microphones: Vec::new(),
            mic_check: None,
            mic_tick: None,
            picking_directory: false,
            status: idle_status(),
            status_known: false,
            last_output: None,
            open_after_refresh: None,
            window_task: None,
            target_wait: Default::default(),
            application_prompt: None,
            window_error: None,
            history_all: false,
            history_filter: "",
            history_page: 0,
            history_changed: Default::default(),
            history_wait: Default::default(),
            probe_wait: Default::default(),
            settings_receipt: Default::default(),
            rename: None,
            recovering: false,
            pending_recovery: 0,
            published: Default::default(),
            recovery_message: None,
            projects: Vec::new(),
            library: Default::default(),
            project_thumbnails: HashMap::new(),
            project_thumb_tasks: HashMap::new(),
            project_refresh_task: None,
            jobs: Default::default(),
            confirm_delete: None,
            player: None,
            player_tick: None,
            probe_task: None,
            message: None,
            visible: false,
            status_sync: status_sync::StatusSync::new(w, cx),
            window: Window::window_handle(w),
            hit: None,
            focus: cx.focus_handle(),
            picker,
        }
    }

    pub(super) fn exporting(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|p| p.exporting || p.steps.as_ref().is_some_and(steps::Review::writing))
    }

    pub(super) fn editing(&self) -> bool {
        self.player.is_some()
    }

    pub(super) fn scroll_handle(&self) -> gpui::ScrollHandle {
        self.scroll.clone()
    }

    pub(super) fn handle_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.picker.is_open() {
            return false;
        }
        if event.is_held {
            return false;
        }
        if self.player.as_ref().is_some_and(|p| p.steps.is_some()) {
            return self.step_key(event, w, cx);
        }
        if let Some(handled) = self.chapter_key(event, w, cx) {
            return handled;
        }
        if let Some((_, field)) = &self.rename
            && field.read(cx).focus_handle(cx).is_focused(w)
        {
            if field.read(cx).composing() {
                return false;
            }
            match event.keystroke.key.as_str() {
                "enter" => self.save_rename(cx),
                "escape" => {
                    self.rename = None;
                    cx.notify();
                }
                _ => return false,
            }
            return true;
        }
        if self.player.is_none() {
            return false;
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers.alt || modifiers.platform {
            return false;
        }
        if let Some(fields) = self.player.as_ref().and_then(|p| p.time_fields.as_ref())
            && let Some(field) = fields
                .iter()
                .find(|f| f.read(cx).focus_handle(cx).is_focused(w))
        {
            if field.read(cx).composing() {
                return false;
            }
            match event.keystroke.key.as_str() {
                "enter" => self.time_entry(w, cx),
                "escape" => {
                    if let Some(p) = self.player.as_mut() {
                        p.time_fields = None;
                    }
                    cx.notify();
                }
                _ => return false,
            }
            return true;
        }
        if self.player.as_ref().is_some_and(|player| {
            player
                .annotation_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        }) {
            if !modifiers.control
                && event.keystroke.key == "enter"
                && !self
                    .player
                    .as_ref()
                    .is_some_and(|player| player.annotation_input.read(cx).composing())
            {
                self.player_add_annotation(w, cx);
                return true;
            }
            return false;
        }
        if self.player.as_ref().is_some_and(|p| p.pick_zoom.is_some())
            && event.keystroke.key.as_str() != "escape"
        {
            return false;
        }
        if modifiers.control {
            let cut = match event.keystroke.key.as_str() {
                "z" if !modifiers.shift => Cut::Undo,
                "y" | "z" => Cut::Redo,
                _ => return false,
            };
            self.edit_cut(cut, cx);
            return true;
        }
        match event.keystroke.key.as_str() {
            "space" => {
                self.player_toggle(w, cx);
                true
            }
            "left" => {
                self.player_step(-5000, cx);
                true
            }
            "right" => {
                self.player_step(5000, cx);
                true
            }
            "escape" => {
                if let Some(p) = self.player.as_mut()
                    && p.audio.prompt.take().is_some()
                {
                    if !p.playing {
                        p.audition = None;
                    }
                    cx.notify();
                    return true;
                }
                if self.player.as_ref().is_some_and(|p| p.pick_zoom.is_some()) {
                    self.finish_zoom_pick(None, cx);
                    return true;
                }
                self.player_close(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.visible {
            self.status_known = false;
            if !self.status.active() && !self.status_sync.command_pending() {
                self.check_recording_settings();
            }
        }
        self.visible = true;
        self.close_target_picker();
        self.status_sync.refresh_targets = true;
        self.request_status(cx);
        cx.notify();
        if self.player_tick.is_none()
            && let Some(p) = &self.player
        {
            self.player_seek_to(p.position_ms, cx);
            self.start_player_tick(w, cx);
        }
    }

    pub(super) fn open_last_take(&mut self, cx: &mut Context<Self>) {
        // The route always follows show(). Resolve the path only from the
        // fresh status snapshot, never from the previous recording.
        if self.player.is_none() && self.probe_task.is_none() {
            self.open_after_refresh = None;
            self.status_sync.open_requested = true;
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        platform_win::draft::mark(Some(self.owner as _), false, false);
        self.picker.close();
        self.history_wait = Default::default();
        self.probe_wait = Default::default();
        self.settings_receipt.clear();
        self.mic_check = None;
        self.mic_tick = None;
        self.probe_task = None;
        self.visible = false;
        self.open_after_refresh = None;
        self.status_sync.hide();
        self.window_task = None;
        self.target_wait = Default::default();
        self.application_prompt = None;
        self.hit = None;
        self.project_thumb_tasks.clear();
        self.jobs.invalidate();
        self.library.confirm = None;
        self.published = Default::default();
        self.rename = None;
        self.confirm_delete = None;
        if let Some(mut p) = self.player.take() {
            p.stop_preview(cx);
            p.clear_image(cx);
        }
        self.player_tick = None;
        cx.notify();
    }
    pub(super) fn focus_hit(
        &mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        if self.player.as_ref().is_some_and(|p| p.steps.is_some()) {
            return Some("请先完成图文步骤或返回剪辑");
        }
        let editor = matches!(
            name,
            "内置播放器"
                | "整理图文步骤"
                | "剪辑与导出"
                | "标注文字"
                | "添加标注"
                | "删除标注"
                | "分析空闲片段"
                | "系统音轨"
                | "应用音轨"
                | "麦克风音轨"
        );
        if self.player.as_ref().is_some_and(|p| p.pick_zoom.is_some()) {
            return Some("请先完成或取消放大焦点选择。");
        }
        if !editor && self.player.is_some() {
            if self.exporting() { return Some("请等待导出完成或先取消导出"); }
            self.player_close(cx);
            if self.player.is_some() { return None; }
        }
        self.hit = None;
        if name == "录屏" {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            w.refresh();
            return None;
        }
        let mut hint = None;
        let target = match name {
            _ if editor && self.player.is_none() => {
                hint = Some("请先打开一个录制项目，再使用编辑器中的功能。");
                "录制项目"
            }
            "整理图文步骤" if self.player.as_ref().is_some_and(|p| p.markers.is_empty()) => {
                hint = Some("此项目没有标记。录制时可点「标记此刻」。");
                "剪辑与导出"
            }
            "标注文字" => {
                if let Some(p) = &self.player { w.focus(&p.annotation_input.focus_handle(cx), cx); }
                name
            }
            "删除标注" if self.player.as_ref().is_some_and(|p| p.annotations.is_empty()) => {
                hint = Some("此项目还没有文字标注。");
                "标注文字"
            }
            "系统音轨" | "应用音轨" | "麦克风音轨" if self.player.as_ref().is_some_and(|p| {
                !p.audio.has_track(if name == "麦克风音轨" { 2 } else { 1 })
                    || (name == "应用音轨" && !p.audio.application)
            }) => {
                hint = Some("此项目没有所选的独立音轨。");
                "音轨"
            }
            "系统音轨" if self.player.as_ref().is_some_and(|p| p.audio.application) => "应用音轨",
            "仅录目标应用声音" => {
                let (target, message) = application::search_target(&self.mode, self.settings.audio_system);
                hint = message;
                target
            }
            "开始录制" | "停止录制" | "开始区域录制" | "实际保留音轨" => "当前状态",
            "录制保存目录" | "最近保存" => "保存位置",
            "恢复默认目录" if self.settings.save_directory.trim().is_empty() => {
                hint = Some("当前已使用默认保存目录。");
                "保存位置"
            }
            "最近录制" | "录制历史" | "播放" => "录制项目",
            "录制显示器" if self.mode != "display" => "全屏录制",
            "录制窗口" if self.mode != "window" => "窗口录制",
            "录制显示器" | "录制窗口" => "录制目标",
            "中断录制恢复" | "恢复中断录制" if self.status.active() || self.pending_recovery == 0 => {
                hint = Some("录制结束且有中断素材时才能恢复。");
                "录制项目"
            }
            "恢复中断录制" => "中断录制恢复",
            _ => name,
        };
        self.hit = Some(search::Highlight::new(target, Some(&self.scroll), cx));
        cx.notify();
        w.refresh();
        hint
    }

    fn require_idle(&mut self, cx: &mut Context<Self>) -> bool {
        if self.status_sync.command_pending() || self.application_prompt.is_some() {
            return false;
        }
        if !self.status.active() {
            return true;
        }
        self.message = Some("正在录制，请先点击停止".to_owned());
        cx.notify();
        false
    }

    fn refresh_monitors(&mut self, cx: &mut Context<Self>) {
        if !self.require_idle(cx) {
            return;
        }
        self.close_target_picker();
        self.status_sync.refresh_targets = true;
        self.request_status(cx);
        cx.notify();
    }

    fn save_settings(&mut self, next: RecordingSettings, cx: &mut Context<Self>) {
        if (next.audio_window_only != self.settings.audio_window_only
            || next.audio_system != self.settings.audio_system
            || next.audio_microphone != self.settings.audio_microphone
            || next.audio_microphone_device_id != self.settings.audio_microphone_device_id)
            && !self.require_idle(cx)
        {
            return;
        }
        match self.settings.save_changes(next) {
            Some(saved) => {
                if saved.audio_microphone_device_id != self.settings.audio_microphone_device_id
                    || saved.audio_microphone != self.settings.audio_microphone
                {
                    self.mic_check = None;
                    self.mic_tick = None;
                }
                self.settings = saved;
                self.message = None;
                self.settings_receipt.confirm("录屏设置已保存", cx);
            }
            None => {
                self.settings_receipt.clear();
                self.message = Some("无法保存录屏设置".to_owned());
            }
        }
        cx.notify();
    }

    fn select_display(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.require_idle(cx) {
            return;
        }
        let Some(monitor) = self.monitors.get(index) else {
            return;
        };
        let mut next = self.settings.clone();
        next.last_display_id = monitor.id.clone();
        if self.settings.save_changes(next).is_some() {
            self.selected = monitor.id.clone();
            self.settings.last_display_id = self.selected.clone();
            self.message = None;
        } else {
            self.message = Some("无法保存录屏设置".to_owned());
        }
        cx.notify();
    }

    fn refresh_windows(&mut self, cx: &mut Context<Self>) {
        if !self.require_idle(cx) {
            return;
        }
        if self.window_task.is_some() {
            return;
        }
        // Even a scan that finishes before the next render invalidates the
        // indices in an open menu. Keep other recording pickers untouched.
        self.close_target_picker();
        self.window_error = None;
        self.window_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async { host_recording::windows() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.window_task = None;
                let previous = this
                    .windows
                    .iter()
                    .find(|item| item.handle == this.selected_window)
                    .cloned();
                this.windows = result.unwrap_or_else(|error| {
                    this.window_error = Some(error);
                    Vec::new()
                });
                if !previous
                    .is_some_and(|old| this.windows.iter().any(|window| old.same_target(window)))
                {
                    this.selected_window = 0;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        if !self.require_idle(cx) {
            return;
        }
        let mut next = self.settings.clone();
        next.last_mode = mode.to_owned();
        match self.settings.save_changes(next) {
            Some(saved) => {
                self.settings = saved;
                self.mode = mode.to_owned();
                self.message = None;
            }
            None => self.message = Some("无法保存录屏设置".to_owned()),
        }
        if mode == "window" {
            self.refresh_windows(cx);
        } else {
            cx.notify();
        }
    }

    fn select_window(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.require_idle(cx) {
            return;
        }
        let Some(window) = self.windows.get(index) else {
            return;
        };
        self.selected_window = window.handle;
        if self.mode != "window" {
            let mut next = self.settings.clone();
            next.last_mode = "window".to_owned();
            if let Some(saved) = self.settings.save_changes(next) {
                self.settings = saved;
                self.mode = "window".to_owned();
            }
        }
        self.message = None;
        cx.notify();
    }

    fn choose_save_directory(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.picking_directory || self.recovering || self.status_sync.command_pending() {
            return;
        }
        self.picking_directory = true;
        let visit = self.status_sync.visit;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("选择录制保存目录").into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let choice = match picker.await {
                Ok(Ok(Some(paths))) => paths
                    .into_iter()
                    .next()
                    .map(|path| {
                        path.into_os_string()
                            .into_string()
                            .map_err(|_| "无法读取所选目录路径".to_owned())
                    })
                    .transpose(),
                Ok(Ok(None)) => Ok(None),
                _ => Err("无法打开目录选择窗口".to_owned()),
            };
            let _ = this.update_in(cx, |this, _, cx| {
                this.picking_directory = false;
                if !this.visible || this.status_sync.visit != visit || this.recovering {
                    cx.notify();
                    return;
                }
                match choice {
                    Ok(Some(path)) => {
                        let mut next = this.settings.clone();
                        next.save_directory = path;
                        let previous = this.settings.save_directory.clone();
                        this.save_settings(next, cx);
                        if this.settings.save_directory != previous {
                            this.refresh_outputs(cx);
                        }
                    }
                    Ok(None) => {}
                    Err(message) => this.message = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reset_save_directory(&mut self, cx: &mut Context<Self>) {
        if self.settings.save_directory.is_empty() || self.recovering || self.status_sync.command_pending() {
            return;
        }
        let mut next = self.settings.clone();
        next.save_directory.clear();
        self.save_settings(next, cx);
        if self.settings.save_directory.is_empty() {
            self.refresh_outputs(cx);
        }
    }

    fn refresh_outputs(&mut self, cx: &mut Context<Self>) {
        self.recovery_message = None;
        self.pending_recovery = 0;
        self.published = Default::default();
        self.status_sync.recovery_floor = 0;
        self.open_after_refresh = None;
        self.status_sync.open_requested = false;
        self.request_status(cx);
        self.refresh_projects(cx);
    }

    fn toggle_audio_system(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.audio_system = !self.settings.audio_system;
        self.save_settings(next, cx);
    }

    fn toggle_audio_microphone(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.audio_microphone = !self.settings.audio_microphone;
        self.save_settings(next, cx);
    }

    fn toggle_cursor_highlight(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.cursor_highlight = !self.settings.cursor_highlight;
        self.save_settings(next, cx);
    }

    fn check_recording_settings(&mut self) -> bool {
        match RecordingSettings::load_for_recording() {
            Err(reason) => self.message = Some(reason.to_owned()),
            Ok(settings) if settings == self.settings => return true,
            Ok(settings) => {
                self.selected.clone_from(&settings.last_display_id);
                self.mode.clone_from(&settings.last_mode);
                self.settings = settings;
                self.selected_window = 0;
                self.mic_check = None;
                self.mic_tick = None;
                self.status_sync.refresh_targets = true;
                self.message = Some("录制目标或声音设置已变更，请确认后重新开始录制。".to_owned());
            }
        }
        false
    }

    fn start_recording(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.application_prompt.is_some() || self.status_sync.command_pending() || !self.status_known || self.recovering {
            return;
        }
        if self.status.active() {
            self.message = Some("已有录制正在进行".to_owned());
            cx.notify();
            return;
        }
        self.mic_check = None;
        self.mic_tick = None;
        if self.player.is_some() {
            return;
        }
        self.probe_task = None;
        self.recovery_message = None;
        if !self.check_recording_settings() {
            self.request_status(cx);
            cx.notify();
            return;
        }
        let request = if self.mode == "window" {
            if self.window_task.is_some()
                || self.selected_window == 0
                || !self
                    .windows
                    .iter()
                    .any(|window| window.handle == self.selected_window && window.available())
            {
                self.selected_window = 0;
                self.message = Some("请先选择要录制的窗口".to_owned());
                cx.notify();
                return;
            }
            if self.application_audio() {
                self.confirm_application(w, cx);
                return;
            }
            self.windows.iter().find(|window| window.handle == self.selected_window)
                .and_then(|window| window.window_request(&self.settings))
        } else if self.mode == "region" {
            self.send_recording_command(RECORD_REGION, cx);
            return;
        } else {
            if !self
                .monitors
                .iter()
                .any(|monitor| monitor.id == self.selected)
            {
                self.message = Some("显示器列表暂不可用".to_owned());
                cx.notify();
                return;
            }
            let mut next = self.settings.clone();
            next.last_display_id = self.selected.clone();
            if self.settings.save_changes(next.clone()).is_none() {
                self.message = Some("无法保存录屏设置".to_owned());
                cx.notify();
                return;
            }
            self.settings = next;
            host_recording::RecordingRequest::display(&self.settings)
        };
        if let Some(request) = request {
            self.send_start_request(request, cx);
        } else {
            self.message = Some("录制目标或声音设置已变更，请确认后重新开始录制。".to_owned());
            cx.notify();
        }
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.status.phase,
            host_recording::PHASE_STARTING
                | host_recording::PHASE_RECORDING
                | host_recording::PHASE_PAUSED
        ) {
            return;
        }
        self.send_recording_command(RECORD_STOP, cx);
    }

    fn ensure_project_thumbnails(&mut self, indices: &[usize], cx: &mut Context<Self>) {
        if !self.visible || self.status.active() || self.player.is_some() {
            return;
        }
        let mut jobs: Vec<(String, String, u64)> = Vec::new();
        for project in indices.iter().filter_map(|&i| self.projects.get(i)) {
            if jobs.len() + self.project_thumb_tasks.len() >= 2 {
                break;
            }
            if project.missing || project.removed {
                continue;
            }
            let key = format!("{}:{}", project.id, project.path);
            if self.project_thumbnails.contains_key(&key)
                || self.project_thumb_tasks.contains_key(&key)
                || jobs.iter().any(|(queued, _, _)| *queued == key)
            {
                continue;
            }
            let time = (project.duration_ms / 10).min(5000);
            jobs.push((key, project.path.clone(), time));
        }
        for (key, path, time) in jobs {
            let task_key = key.clone();
            let cleanup_key = key.clone();
            let task = cx.spawn(async move |this, cx| {
                let bytes = cx
                    .background_spawn(
                        async move { host_recording::video_thumbnail(&path, time, 160) },
                    )
                    .await;
                let image = bytes
                    .ok()
                    .map(|bytes| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)));
                let _ = this.update(cx, |this, cx| {
                    this.project_thumb_tasks.remove(&cleanup_key);
                    if this.project_thumbnails.len() > 128 {
                        this.project_thumbnails.clear();
                    }
                    this.project_thumbnails.insert(task_key, image);
                    cx.notify();
                });
            });
            self.project_thumb_tasks.insert(key, task);
        }
    }

    fn player_add_annotation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let text = player.annotation_input.read(cx).query().trim().to_owned();
        if text.is_empty() {
            player.export_note = Some("请输入标注文字".to_owned());
            cx.notify();
            return;
        }
        if text.chars().count() > 200
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            player.export_note = Some("标注无效".to_owned());
            cx.notify();
            return;
        }
        if player.annotations.len() >= 20 {
            player.export_note = Some("最多添加 20 条标注".to_owned());
            cx.notify();
            return;
        }
        let duration = player.duration_ms;
        let start = player_position(player).min(duration);
        let end = start.saturating_add(3000).min(duration);
        if duration == 0 || end <= start {
            player.export_note = Some("裁剪范围无效".to_owned());
            cx.notify();
            return;
        }
        player.changed(cx);
        player.annotations.push(host_recording::TextAnnotation {
            start_ms: start,
            end_ms: end,
            text,
        });
        player.annotation_input.update(cx, |field, cx| field.replace_all("", w, cx));
        player.export_note = None;
        cx.notify();
    }

    fn player_remove_annotation(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut()
            && index < player.annotations.len()
        {
            player.annotations.remove(index);
            player.changed(cx);
        }
        cx.notify();
    }

    fn player_analyze_idle(&mut self, audio: bool, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.idle_cancel.is_some() || self.status.active() || p.exporting || p.timeline.dragging() {
            return;
        }
        if audio && !p.audio.mix.mixed_audio {
            p.idle_note = Some("原片没有可分析的音轨".into());
            cx.notify();
            return;
        }
        p.cancel_audition(cx);
        let cancel = Arc::new(AtomicBool::new(false));
        p.idle_cancel = Some(AnalysisCancel(cancel.clone()));
        p.idle_note = None;
        p.idle_suggestions.clear();
        p.pauses = None;
        let path = p.target.path.clone();
        let id = p.target.id.clone();
        let duration = p.duration_ms;
        let before = p.timeline.clips.clone();
        p.idle_task = Some(cx.spawn(async move |this, cx| {
            let stop = cancel.clone();
            let result = cx
                .background_spawn(async move {
                    host_recording::suggest_idle_segments(&path, duration, audio, &stop)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(p) = this.player.as_mut().filter(|p| p.target.id == id) else {
                    return;
                };
                let Some(cancelled) = AnalysisCancel::take_cancelled(&mut p.idle_cancel, &cancel)
                else {
                    return;
                };
                p.idle_task = None;
                if cancelled {
                    p.idle_note = Some("已取消分析".into());
                } else {
                    match result {
                        Err(err) => p.idle_note = Some(err.into()),
                        Ok(spans) if spans.is_empty() => {
                            p.idle_note = Some("未发现空闲片段".into())
                        }
                        Ok(spans) => {
                            p.idle_suggestions = spans;
                            if audio {
                                // Never apply a late result over edits made during analysis.
                                if p.timeline.dragging()
                                    || p.timeline.clips != before
                                    || p.time_fields.is_some()
                                    || p.exporting
                                {
                                    p.idle_note = Some("剪辑状态已变化，仅列出建议".into());
                                } else {
                                    this.edit_cut(Cut::SkipAll, cx);
                                }
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn player_start_export(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        if self.defer_save(AfterSave::Export(confirmed), cx) {
            return;
        }
        let Some(player) = self.player.as_mut() else {
            return;
        };
        if player.exporting {
            return;
        }
        if let Err(message) = player.options.check(player.timeline.total()) {
            player.export_note = Some(message.to_owned());
            cx.notify();
            return;
        }
        player.cancel_audition(cx);
        let Some(audio) = player.audio.export(player.options.format == "gif", confirmed) else {
            player.export_note = None;
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        player.exporting = true;
        player.export_cancel = Some(cancel.clone());
        player.export_progress = Some(progress.clone());
        let original_mix = audio.allow_original ||
            (player.options.format != "gif" && player.audio.route == host_recording::AudioRoute::Fallback);
        player.export_note = original_mix.then(|| tr("本次导出使用原片混音").to_owned());
        let path = player.target.path.clone();
        let plan = player.plan();
        let duration = player.duration_ms;
        let dimensions = player.dimensions;
        let target = player.target.clone();
        let export_id = target.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let result = host_recording::export_project(
                        &path, duration, &plan, dimensions, &audio, cancel, progress,
                    );
                    result.map(|file| {
                        let warning = host_recording::remember_export(&export_id, &file).err();
                        (file, warning)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(player) = this.player.as_mut()
                    && player.target == target && this.visible
                {
                    player.exporting = false;
                    if this.message.as_deref() == Some("请等待导出完成或先取消导出") {
                        this.message = None;
                    }
                    player.export_cancel = None;
                    player.export_progress = None;
                    player.export_note = Some(match result {
                        Ok((output, warning)) => {
                            player.output = output.to_string_lossy().into_owned();
                            if let Some(p) = this.projects.iter_mut().find(|p| target.matches(p)) {
                                p.last_export.clone_from(&player.output);
                            }
                            let note = if original_mix { "已用原片混音导出" } else { "已导出" };
                            let mut text = format!("{} · {}", tr(note), output.display());
                            if let Some(warning) = warning {
                                text.push_str(&format!(" · {}", tr(warning)));
                            }
                            text
                        }
                        Err(message) => {
                            if message == host_recording::MIX_CONFIRMATION {
                                player.audio.split = false;
                                player.audio.reset();
                                player.audio.prompt = Some(AudioAction::Export);
                                this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                            }
                            message.to_owned()
                        }
                    });
                }
                cx.notify();
            });
        });
        if let Some(player) = self.player.as_mut() {
            player.export_task = Some(task);
        }
        cx.notify();
    }
    fn player_cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_ref()
            && let Some(cancel) = player.export_cancel.as_ref()
        {
            cancel.store(true, Ordering::Release);
        }
        cx.notify();
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        if !self.status.active() {
            return;
        }
        self.send_recording_command(RECORD_SHOW_BAR, cx);
    }

    fn spot(&self, label: &str, row: Div) -> Div {
        search::mark(self.hit.as_ref(), &[label], row)
    }

    // Keep the stored number as the menu key even when the available values
    // are sparse (rates and gains) or change with the selected zoom segment.
    fn numeric_control<T>(
        &self,
        id: impl Into<gpui::SharedString>,
        label: &'static str,
        current: T,
        values: impl IntoIterator<Item = T> + Clone + 'static,
        caption: impl Fn(T) -> String,
        width: f32,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, T, &mut Context<Self>) + 'static,
    ) -> Stateful<Div>
    where
        T: Copy + PartialEq + ToString + std::str::FromStr + 'static,
    {
        let allowed = values.clone();
        self.picker.button(
            id, tr(label).to_owned(), caption(current), width, true, Some(current.to_string()),
            || values.into_iter().map(|v| (Some(v.to_string()), caption(v))).collect(),
            move |this, key, _, cx| {
                if let Some(value) = key.and_then(|s| s.parse::<T>().ok())
                    && allowed.clone().into_iter().any(|v| v == value)
                {
                    apply(this, value, cx);
                }
            },
            cx,
        )
    }

    fn recording_number(
        &self,
        id: &'static str,
        label: &'static str,
        values: &'static [u32],
        name: fn(u32) -> &'static str,
        field: fn(&mut RecordingSettings) -> &mut u32,
        current: u32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.numeric_control(
            id, label, current, values.iter().copied(), |v| tr(name(v)).to_owned(), 184., cx,
            move |this, value, cx| {
                let mut next = this.settings.clone();
                *field(&mut next) = value;
                this.save_settings(next, cx);
            },
        )
    }
}

impl Render for Page {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dirty, writing) = self.player.as_ref().map_or((false, false), |p| {
            (
                p.draft.pending() || p.steps.as_ref().is_some_and(|s| s.dirty(cx)),
                p.draft.saving
                    || p.exporting
                    || p.steps.as_ref().is_some_and(steps::Review::writing),
            )
        });
        if self.owner != 0 {
            platform_win::draft::mark(Some(self.owner as _), dirty, writing);
        }
        let editor_width = (f32::from(_w.viewport_size().width) - 32.).clamp(300., 1280.);
        if let Some(p) = &self.player
            && !self.status.active()
        {
            return div()
                .id("recording-editor")
                .track_focus(&self.focus)
                .child(self.editor_panel(p, editor_width, cx));
        }
        let stoppable = matches!(
            self.status.phase,
            host_recording::PHASE_STARTING
                | host_recording::PHASE_RECORDING
                | host_recording::PHASE_PAUSED
        );
        let (state_text, state_color) = match self.status.phase {
            _ if !self.status_known && !self.status_sync.timed_out() => (tr("正在读取…"), 0x637486),
            _ if !self.status_known => (tr("录制状态不可用"), 0x637486),
            host_recording::PHASE_STARTING => (tr("准备中"), 0xb56a00),
            host_recording::PHASE_RECORDING => (tr("录制中"), 0x2e7d51),
            host_recording::PHASE_PAUSED => (tr("已暂停"), 0xb56a00),
            host_recording::PHASE_STOPPING => (tr("正在停止"), 0xb56a00),
            host_recording::PHASE_ERROR => (tr("录制失败"), 0xb42318),
            host_recording::PHASE_SAVED => (tr("录制已保存"), 0x2e7d51),
            host_recording::PHASE_PARTIAL => (tr("录制中断，已保存部分视频"), 0xb56a00),
            phase => (tr(host_recording::result_label(phase)), 0x637486),
        };
        let latest = || self.projects.iter().find(|p| {
            self.last_output.as_deref() == Some(p.path.as_str()) && !p.session_id.is_empty()
        });
        let detail = match self.status.phase {
            _ if !self.status_known => state_text.to_owned(),
            host_recording::PHASE_STARTING if self.status.countdown_secs > 0 => {
                platform_win::tr_format!(
                    "倒计时 {n} 秒",
                    "{n}-second countdown",
                    "倒數 {n} 秒",
                    n = self.status.countdown_secs
                )
            }
            host_recording::PHASE_STARTING => tr("正在准备录制...").to_owned(),
            host_recording::PHASE_RECORDING => format!(
                "{} · {}",
                tr("录制中"),
                duration_text(self.status.elapsed_secs)
            ),
            host_recording::PHASE_PAUSED if self.status.error_code != 0 => {
                tr(host_recording::error_key(self.status.error_code)).to_owned()
            }
            host_recording::PHASE_PAUSED => format!(
                "{} · {}",
                tr("已暂停"),
                duration_text(self.status.elapsed_secs)
            ),
            host_recording::PHASE_STOPPING => tr("正在停止录制...").to_owned(),
            host_recording::PHASE_ERROR => {
                tr(host_recording::error_key(self.status.error_code)).to_owned()
            }
            host_recording::PHASE_SAVED if self.status.error_code == host_recording::ERROR_RECOVERY_MARKER
                && self.pending_recovery == 0 && latest().is_some() => {
                self.last_output.clone().unwrap_or_default()
            }
            // ERROR_INDEX also covers failure to write the most recent path.
            // Never present an older preference as the repaired recording.
            host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL
                if self.status.error_code == host_recording::ERROR_INDEX => {
                if self.pending_recovery == 0 && self.published.recovered_last.is_some()
                    && self.published.recovered_last == self.last_output && latest().is_some() {
                    state_text.to_owned()
                } else {
                    tr("录制结束时未能更新项目或最近记录，请核对录制历史和保存目录。").to_owned()
                }
            }
            _ if self.status.error_code != 0 => {
                tr(host_recording::error_key(self.status.error_code)).to_owned()
            }
            host_recording::PHASE_SAVED => self.last_output.clone().unwrap_or_default(),
            phase => tr(host_recording::result_label(phase)).to_owned(),
        };
        let audio_line = self
            .status
            .audio_known
            .then(|| tr(self.status.tracks_key()).to_owned());
        let tracks_repaired = self.status.audio_warning == host_recording::AUDIO_WARNING_TRACK_SAVE
            && latest().is_some_and(|p| p.pending_track_bytes == 0);
        let audio_warning = (self.status.audio_known && self.status.audio_warning != 0 && !tracks_repaired)
            .then(|| tr(self.status.warning_key()).to_owned());
        let target_ready = match self.mode.as_str() {
            "region" => true,
            _ if self.status_sync.refresh_targets => false,
            "window" => {
                self.window_task.is_none()
                    && self.selected_window != 0
                    && self
                        .windows
                        .iter()
                        .any(|window| window.handle == self.selected_window)
            }
            _ => self.monitors.iter().any(|m| m.id == self.selected),
        };
        let stop_label = if self.status.phase == host_recording::PHASE_STARTING {
            "取消录制"
        } else {
            "停止录制"
        };
        let start_label = match self.mode.as_str() {
            "region" => "开始区域录制",
            "window" => "开始窗口录制",
            _ => "开始全屏录制",
        };
        let action = if stoppable {
            control("record-stop", stop_label, true)
                .tab_index(0)
                .min_w(px(92.)).flex_none()
                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
        } else if self.status.phase == host_recording::PHASE_STOPPING {
            action_button("record-stopping", tr("正在停止录制...").into(), false, false)
                .min_w(px(118.)).flex_none()
        } else if !target_ready || !self.status_known || self.recovering || self.application_prompt.is_some() || self.status_sync.command_pending() {
            action_button("record-start", tr(start_label).into(), true, false)
                .min_w(px(112.)).flex_none()
        } else {
            control("record-start", start_label, true)
                .tab_index(0)
                .min_w(px(112.)).flex_none()
                .on_click(cx.listener(|this, _, w, cx| this.start_recording(w, cx)))
        };
        let pause_action = match self.status.phase {
            host_recording::PHASE_RECORDING => Some(
                control("record-pause", "暂停录制", false)
                    .tab_index(0)
                    .min_w(px(92.)).flex_none()
                    .on_click(cx.listener(|this, _, _, cx| this.send_recording_command(RECORD_PAUSE, cx))),
            ),
            host_recording::PHASE_PAUSED if self.status.error_code == 0 => Some(
                control("record-resume", "继续录制", true)
                    .tab_index(0)
                    .min_w(px(92.)).flex_none()
                    .on_click(cx.listener(|this, _, _, cx| this.send_recording_command(RECORD_RESUME, cx))),
            ),
            _ => None,
        };
        let viewport = f32::from(crate::window_frame::breakpoint_width(_w));
        let width = (viewport - navigation::sidebar_width(viewport) - 48.).clamp(300., 980.);
        let show_probe = self.probe_wait.visible(self.probe_task.is_some(), cx);
        if self.status.active() || self.message.is_some() { self.settings_receipt.clear(); }
        let header = self.spot(
            "当前状态",
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.))
                        .child(
                            page_heading(tr(if self.player.is_some() {
                                "录制剪辑"
                            } else {
                                "录屏工作台"
                            }), viewport),
                        )
                        .child(note(self.source_summary()).truncate()),
                )
                .when(
                    self.player.is_none()
                        && !self.status.active()
                        && self.settings.audio_microphone
                        && self.mic_check.is_none(),
                    |row| {
                        row.child(
                            control("record-mic-check", "检查麦克风", false)
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, _, cx| this.check_microphone(cx))),
                        )
                    },
                )
                .when(stoppable, |row| {
                    row.child(
                        control("record-show-bar", "显示控制条", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.show_bar(cx))),
                    )
                })
                .when_some(pause_action, |row, button| row.child(button))
                .when(self.player.is_none() || self.status.active(), |row| {
                    row.child(action)
                })
                .when(self.player.is_some(), |row| {
                    row.child(
                        control("record-back", "返回工作台", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.player_close(cx))),
                    )
                }),
        );
        let status_group = (self.status_sync.timed_out() || self.status.phase != host_recording::PHASE_IDLE)
            .then(|| {
                toolbar::group()
                    .gap(px(4.))
                    .border_color(rgb(state_color))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(state_color))
                            .child(state_text),
                    )
                    .when(detail != state_text, |row| row.child(note(detail)))
                    .when(self.status_sync.timed_out(), |row| {
                        row.child(control("record-retry", "重试", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.request_status(cx))))
                    })
                    .when_some(audio_line, |row, text| row.child(note(text)))
                    .when_some(audio_warning, |row, text| {
                        row.child(note(text).text_color(rgb(0xb56a00)))
                    })
                    .when_some(self.status.input_warning().filter(|_| !self.status.audio_known), |row, text| {
                        row.child(note(tr(text)).text_color(rgb(0xb56a00)))
                    })
                    .when_some(self.status.fragment_notice(), |row, text| {
                        row.child(note(tr(text)).text_color(rgb(0xb56a00)))
                    })
                    .when(self.status.partial_pending != 0 && self.pending_recovery != 0, |row| {
                        row.child(note(tr("部分音轨暂未另存，请重试中断录制恢复。")).text_color(rgb(0xb56a00)))
                    })
            });
        let storage = self.storage_card(cx);
        let microphone_id = self.settings.audio_microphone_device_id.trim();
        let microphone_missing = !self.status_sync.refresh_targets
            && !microphone_id.is_empty()
            && !self
                .microphones
                .iter()
                .any(|device| device.id == microphone_id);
        let microphone_label = if microphone_id.is_empty() {
            tr("默认输入设备").to_owned()
        } else if let Some(device) = self
            .microphones
            .iter()
            .find(|device| device.id == microphone_id)
        {
            device.name.clone()
        } else {
            self.unresolved_device("已选设备不可用").to_owned()
        };
        let mut microphone_choices: Vec<(Option<String>, String)> =
            vec![(None, tr("默认输入设备").to_owned())];
        microphone_choices.extend(
            self.microphones
                .iter()
                .map(|device| (Some(device.id.clone()), device.name.clone())),
        );
        if microphone_missing {
            microphone_choices.push((Some(microphone_id.to_owned()), microphone_label.clone()));
        }
        let field = |label: &'static str, action: Stateful<Div>| {
            self.spot(label, div())
                .flex_1()
                .min_w(px(145.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(title(label).mt(px(0.)).mb(px(0.)).text_size(px(13.)))
                .child(action.w_full())
        };
        let frame_rate_control = self.recording_number(
            "record-frame-rate", "帧率", &FRAME_RATES, frame_rate_key,
            |s| &mut s.frame_rate, self.settings.frame_rate, cx,
        );
        let quality_control = self.picker.button(
            "record-quality",
            tr("画质").to_owned(),
            tr(quality_key(&self.settings.quality)).to_owned(),
            184.,
            true,
            Some(self.settings.quality.clone()),
            || {
                QUALITY_LEVELS
                    .iter()
                    .map(|quality| {
                        (Some((*quality).to_owned()), tr(quality_key(quality)).to_owned())
                    })
                    .collect()
            },
            |this, key, _w, cx| {
                let Some(quality) = key.filter(|quality| QUALITY_LEVELS.contains(&quality.as_str()))
                else {
                    return;
                };
                let mut next = this.settings.clone();
                next.quality = quality;
                this.save_settings(next, cx);
            },
            cx,
        ).debug_selector(|| "record-quality".into());
        let countdown_control = self.recording_number(
            "record-countdown", "倒计时", &COUNTDOWNS, countdown_key,
            |s| &mut s.countdown, self.settings.countdown, cx,
        );
        let params_group = self
            .spot("录制参数", toolbar::group().pt(px(14.)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(field("帧率", frame_rate_control))
                    .child(field("画质", quality_control))
                    .child(field("倒计时", countdown_control)),
            )
            .child(
                self.spot("鼠标高亮", toolbar::entry(true))
                    .child(general::label(
                        "鼠标高亮",
                        "录制时在鼠标指针周围绘制高亮光圈；仅影响下一次录制",
                    ))
                    .child(
                        switch(
                            "record-cursor-highlight",
                            "鼠标高亮",
                            self.settings.cursor_highlight,
                        )
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_cursor_highlight(cx))),
                    ),
            );
        let application = self.application_audio();
        let playback = if self.mode == "window" { "播放声音" } else { "系统声音" };
        let gain = if application { "应用音量" } else { "系统音量" };
        let audio_group = self.spot("声音", toolbar::group())
            .child(
                self.spot("系统声音", toolbar::entry(false))
                    .child(icon("\u{e8d6}"))
                    .child(general::label(playback, if application {
                        "仅录目标应用的播放声音，不采集默认播放设备的混音。"
                    } else {
                        "通过 WASAPI 回环录制默认播放设备；可单独使用或与麦克风混合，失败时保留可用音轨"
                    }))
                    .child(
                        switch("record-system-audio", playback, self.settings.audio_system)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_system(cx))),
                    ),
            )
            .when(self.mode == "window" && self.settings.audio_system, |group| {
                group.child(self.application_option(cx))
            })
            .child(
                self.spot("系统音量", toolbar::entry(false))
                    .child(icon("\u{e8d6}"))
                    .child(general::label(gain, if application { "应用声音增益，100% 为原始音量" } else { "系统声音增益；100% 为原始音量" }))
                    .child(self.recording_number(
                        "record-system-gain", gain, &GAIN_LEVELS, gain_key,
                        |s| &mut s.audio_system_gain, self.settings.audio_system_gain, cx,
                    )),
            )
            .child(
                self.spot("麦克风", toolbar::entry(false))
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风", "默认关闭。仅在开始录制或点击「检查麦克风」时采集声音。"))
                    .child(
                        switch("record-microphone", "麦克风", self.settings.audio_microphone)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_microphone(cx))),
                    ),
            )
            .child(
                self.spot("麦克风设备", toolbar::entry(false))
                    .child(icon("\u{e720}"))
                    .child(general::label(
                        "麦克风设备",
                        if microphone_missing {
                            "已选设备不可用；请重新选择麦克风设备，录制时若设备仍不可用将保留其余音轨"
                        } else {
                            "选择开始录制时采集的输入设备；默认使用系统默认输入设备"
                        },
                    ))
                    .child(self.picker.button(
                        "record-mic-device",
                        tr("麦克风设备").to_owned(),
                        microphone_label,
                        184.,
                        !self.status_sync.refresh_targets,
                        (!microphone_id.is_empty()).then(|| microphone_id.to_owned()),
                        move || microphone_choices,
                        |this, key, _w, cx| {
                            if !this.require_idle(cx) {
                                return;
                            }
                            let mut next = this.settings.clone();
                            next.audio_microphone_device_id = key.unwrap_or_default();
                            this.save_settings(next, cx);
                        },
                        cx,
                    ).debug_selector(|| "record-mic-device".into())),
            )
            .child(
                self.spot("麦克风音量", toolbar::entry(true))
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风音量", "麦克风增益；100% 为原始音量"))
                    .child(self.recording_number(
                        "record-mic-gain", "麦克风音量", &GAIN_LEVELS, gain_key,
                        |s| &mut s.audio_microphone_gain, self.settings.audio_microphone_gain, cx,
                    )),
            );

        let recovery_section = self.recovery_section(cx);
        let player_section = self
            .player
            .as_ref()
            .map(|p| self.editor_panel(p, editor_width, cx));
        let page = div()
            .id("recording-workbench")
            .flex()
            .flex_col()
            .gap(px(10.))
            .track_focus(&self.focus)
            .when(self.player.is_none() || self.status.active(), |page| {
                page.child(header)
            })
            .when(show_probe, |page| {
                page.child(note("正在读取录制信息…"))
            })
            .when(self.player.is_none() || self.status.active() || self.status.capture_failed != 0, |page| {
                page.when_some(status_group, |page, section| page.child(section))
            })
            .when_some(self.message.clone(), |page, message| {
                page.child(note(platform_win::locale::tr_error(&message)).text_color(rgb(0xb42318)))
            })
            .when_some(self.recovery_notice(), |page, notice| page.child(notice));
        if let Some(player) = player_section {
            return page.child(player);
        }
        page.when(
            !self.status.active() && self.settings.audio_system,
            |page| {
                page.child(note(if application {
                    "应用声音包括所选进程及子进程的播放声音。不可用时不会改录系统声音。"
                } else if self.mode == "window" {
                    "系统声音还会录入其他应用的声音。"
                } else {
                    "系统声音录制 Windows 混音，可能包含选区外的声音。"
                }))
            },
        )
        .when_some(self.sound_check_panel(cx), |page, panel| page.child(panel))
        .child(toolbar::heading("录制模式"))
        .child(self.mode_cards(width, cx))
        .child(toolbar::heading("录制目标"))
        .child(self.target_cards(width, cx))
        .child(toolbar::heading("声音"))
        .child(audio_group)
        .child(toolbar::heading("录制参数"))
        .child(params_group)
        .child(toolbar::heading("保存位置"))
        .child(storage)
        .when_some(recovery_section, |page, section| page.child(section))
        .child(toolbar::heading("录制历史"))
        .child(self.history_cards(width, cx))
    }
}
