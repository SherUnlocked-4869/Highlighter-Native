//! 录屏工作台、录制历史和剪辑预览。
mod editor;
mod preflight;
mod timeline;
mod workbench;
mod zoom;
use super::*;
use highlighter_host::{
    home::RECORD_TOGGLE_PAUSE,
    home::{
        RECORD_RECOVER, RECORD_RECOVERY_STATUS, RECORD_REGION, RECORD_SHOW_BAR, RECORD_START,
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
impl Drop for AnalysisCancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
struct PlayerState {
    project_id: String,
    name: String,
    path: String,
    duration_ms: u64,
    position_ms: u64,
    playing: bool,
    start_ms: u64,
    play_started: Option<Instant>,
    session: Option<host_recording::PlayerSession>,
    image: Option<Arc<gpui::RenderImage>>,
    loading: bool,
    error: Option<String>,
    bar_bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    timeline: Timeline,
    time_fields: Option<[Entity<input::TextInput>; 2]>,
    pick_zoom: Option<usize>,
    preview_bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    last_scrub: Option<Instant>,
    baseline: Option<String>,
    draft: bool,
    dirty: Option<Instant>,
    save_error: Option<&'static str>,
    dimensions: (u32, u32),
    has_audio: bool,
    mute: bool,
    volume: u32,
    system_track: String,
    microphone_track: String,
    system_mute: bool,
    system_volume: u32,
    microphone_mute: bool,
    microphone_volume: u32,
    annotations: Vec<host_recording::TextAnnotation>,
    annotation_input: Entity<input::TextInput>,
    idle_suggestions: Vec<host_recording::IdleSuggestion>,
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
        if let Some(old) = self.image.take() {
            cx.drop_image(old, None);
        }
    }

    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
        self.save_error = None;
    }
    fn plan(&self) -> host_recording::EditData {
        host_recording::EditData {
            trim_start_ms: self.timeline.clips.first().map_or(0, |c| c.start),
            trim_end_ms: self.timeline.clips.last().map_or(0, |c| c.end),
            clips: Some(self.timeline.clips.clone()),
            options: self.options.clone(),
            mute: self.mute,
            volume_percent: self.volume,
            system_mute: self.system_mute,
            system_volume_percent: self.system_volume,
            microphone_mute: self.microphone_mute,
            microphone_volume_percent: self.microphone_volume,
            annotations: self.annotations.clone(),
        }
    }
    fn audio(&self) -> host_recording::ExportAudio {
        host_recording::ExportAudio {
            mute: self.mute || !self.has_audio,
            volume_percent: self.volume,
            system_mute: self.system_mute,
            system_volume_percent: self.system_volume,
            microphone_mute: self.microphone_mute,
            microphone_volume_percent: self.microphone_volume,
            system_track: self.system_track.clone(),
            microphone_track: self.microphone_track.clone(),
        }
    }
}

fn player_position(player: &PlayerState) -> u64 {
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
    window_error: Option<&'static str>,
    history_all: bool,
    history_filter: &'static str,
    history_page: usize,
    history_changed: motion::Pulse,
    history_wait: motion::Waiting,
    probe_wait: motion::Waiting,
    settings_receipt: motion::Receipt,
    rename: Option<(String, Entity<input::TextInput>)>,
    recovering: bool,
    pending_recovery: usize,
    recovery_message: Option<String>,
    projects: Vec<host_recording::Project>,
    project_thumbnails: HashMap<String, Option<Arc<gpui::Image>>>,
    project_thumb_tasks: HashMap<String, gpui::Task<()>>,
    project_refresh_task: Option<gpui::Task<()>>,
    confirm_delete: Option<String>,
    player: Option<PlayerState>,
    player_tick: Option<gpui::Task<()>>,
    probe_task: Option<gpui::Task<()>>,
    message: Option<String>,
    visible: bool,
    poll_task: Option<gpui::Task<()>>,
    hit: Option<search::Highlight>,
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
    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>, owner: HWND) -> Self {
        let settings = RecordingSettings::load();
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
            last_output: recording_settings::last_output(),
            open_after_refresh: None,
            window_task: None,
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
            recovery_message: None,
            projects: Vec::new(),
            project_thumbnails: HashMap::new(),
            project_thumb_tasks: HashMap::new(),
            project_refresh_task: None,
            confirm_delete: None,
            player: None,
            player_tick: None,
            probe_task: None,
            message: None,
            visible: false,
            poll_task: None,
            hit: None,
            focus: cx.focus_handle(),
            picker,
        }
    }

    pub(super) fn exporting(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.exporting)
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
        if event.is_held {
            return false;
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
        self.visible = true;
        self.refresh_status(cx);
        cx.notify();
        if !self.recovering {
            self.recovering = Home::request_from(self.owner as HWND, RECORD_RECOVERY_STATUS)
                == host_recording::RECOVERY_BUSY;
        }
        if !self.status.active() {
            self.refresh_monitors(cx);
            self.microphones = host_recording::microphones();
            if self.mode == "window" {
                self.refresh_windows(cx);
            }
            self.pending_recovery = host_recording::recovery_pending(&self.settings);
            self.refresh_projects(cx);
        }
        if self.player_tick.is_none()
            && let Some(p) = &self.player
        {
            self.player_seek_to(p.position_ms, cx);
            self.start_player_tick(w, cx);
        }
        self.start_poll(w, cx);
    }

    pub(super) fn open_last_take(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.status.phase,
            host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL
        ) && self.status.error_code != host_recording::ERROR_INDEX
        {
            self.last_output = recording_settings::last_output();
            // A global shortcut can start a new take while a different project
            // is being edited. Never replace unsaved edits or cancel its export.
            if self.player.is_none() {
                self.open_after_refresh = self.last_output.clone();
            }
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.picker.close();
        self.history_wait = Default::default();
        self.probe_wait = Default::default();
        self.settings_receipt.clear();
        self.mic_check = None;
        self.mic_tick = None;
        self.probe_task = None;
        self.player_save_edit(cx);
        self.visible = false;
        self.open_after_refresh = None;
        self.poll_task = None;
        self.hit = None;
        self.cancel_player_export();
        if let Some(p) = self.player.as_mut() {
            p.clear_image(cx);
        }
        if let Some(p) = self.player.as_mut()
            && p.save_error.is_some()
        {
            p.position_ms = player_position(p);
            p.playing = false;
            p.play_started = None;
            p.session = None;
            p.loading = false;
            p.export_task = None;
            p.export_cancel = None;
            p.export_progress = None;
            p.exporting = false;
            p.pin_task = None;
            p.idle_task = None;
            p.idle_cancel = None;
        } else {
            self.player = None;
        }
        self.player_tick = None;
        cx.notify();
    }

    fn cancel_player_export(&mut self) {
        if let Some(cancel) = self
            .player
            .as_ref()
            .and_then(|player| player.export_cancel.as_ref())
        {
            cancel.store(true, Ordering::Release);
        }
    }

    fn start_poll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.poll_task.is_some() {
            return;
        }
        let task = cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let alive = this.update_in(cx, |this, w, cx| {
                    if !this.visible {
                        return;
                    }
                    if this.recovering {
                        let answer = Home::request_from(this.owner as HWND, RECORD_RECOVERY_STATUS);
                        if answer != 0 && answer != host_recording::RECOVERY_BUSY {
                            this.recovery_finished(answer, cx);
                        }
                    }
                    let was_active = this.status.active();
                    this.refresh_status(cx);
                    if was_active && !this.status.active() && this.status_known {
                        if this.monitors.is_empty() {
                            this.refresh_monitors(cx);
                            this.microphones = host_recording::microphones();
                            if this.mode == "window" {
                                this.refresh_windows(cx);
                            }
                        }
                        this.pending_recovery = host_recording::recovery_pending(&this.settings);
                        this.refresh_projects(cx);
                    }
                    if let Some(path) = &this.open_after_refresh
                        && let Some(i) = this.projects.iter().position(|p| p.path == *path)
                    {
                        this.open_after_refresh = None;
                        this.player_open(i, false, w, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.poll_task = Some(task);
    }

    pub(super) fn focus_hit(
        &mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let editor = matches!(name, "内置播放器" | "剪辑与导出" | "标注文字" | "添加标注" |
            "删除标注" | "分析空闲片段" | "系统音轨" | "麦克风音轨");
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
            "标注文字" => {
                if let Some(p) = &self.player { w.focus(&p.annotation_input.focus_handle(cx), cx); }
                name
            }
            "删除标注" if self.player.as_ref().is_some_and(|p| p.annotations.is_empty()) => {
                hint = Some("此项目还没有文字标注。");
                "标注文字"
            }
            "系统音轨" | "麦克风音轨" if self.player.as_ref().is_some_and(|p| {
                !p.has_audio || if name == "系统音轨" { p.system_track.is_empty() } else { p.microphone_track.is_empty() }
            }) => {
                hint = Some("此项目没有所选的独立音轨。");
                "音轨"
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

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let packed = if self.owner == 0 {
            0
        } else {
            Home::request_from(self.owner as HWND, RECORD_STATUS)
        };
        if packed == 0 {
            if self.status_known {
                self.status_known = false;
                cx.notify();
            }
            return;
        }
        let next = host_recording::unpack(packed);
        if self.status_known && next == self.status {
            return;
        }
        self.status = next;
        self.status_known = true;
        if self.status.active() {
            self.mic_check = None;
            self.mic_tick = None;
            self.open_after_refresh = None;
            self.probe_task = None;
            if let Some(p) = self.player.as_mut() {
                p.idle_cancel = None;
                p.idle_task = None;
            }
            if let Some(player) = self.player.as_mut()
                && player.playing
            {
                player.position_ms = player_position(player);
                player.playing = false;
                player.play_started = None;
                player.session = None;
                player.loading = false;
            }
        }
        if matches!(
            self.status.phase,
            host_recording::PHASE_IDLE
                | host_recording::PHASE_SAVED
                | host_recording::PHASE_PARTIAL
        ) {
            if let Some(output) = recording_settings::last_output() {
                self.last_output = Some(output);
            }
        }
        cx.notify();
    }

    fn refresh_monitors(&mut self, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
            return;
        }
        self.monitors = host_recording::monitors();
        if self.selected.is_empty()
            && let [first] = self.monitors.as_slice()
        {
            self.selected = first.id.clone();
        }
        cx.notify();
    }

    fn save_settings(&mut self, next: RecordingSettings, cx: &mut Context<Self>) {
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
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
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
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
            return;
        }
        if self.window_task.is_some() {
            return;
        }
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
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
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
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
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
        if self.picking_directory {
            return;
        }
        self.picking_directory = true;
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
        if self.settings.save_directory.is_empty() {
            return;
        }
        let mut next = self.settings.clone();
        next.save_directory.clear();
        self.save_settings(next, cx);
        self.refresh_outputs(cx);
    }

    fn refresh_outputs(&mut self, cx: &mut Context<Self>) {
        self.pending_recovery = host_recording::recovery_pending(&self.settings);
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

    fn start_recording(&mut self, cx: &mut Context<Self>) {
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
        let region = self.mode == "region";
        let command = if self.mode == "window" {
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
            RECORD_START_WINDOW | ((self.selected_window as usize) << 8)
        } else if region {
            RECORD_REGION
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
            RECORD_START
        };
        let answer = Home::request_from(self.owner as HWND, command);
        if answer == 0 {
            self.refresh_status(cx);
            self.message = Some(if self.status.active() {
                "已有录制正在进行".to_owned()
            } else if self.status.phase == host_recording::PHASE_ERROR
                && self.status.error_code != 0
            {
                host_recording::error_key(self.status.error_code).to_owned()
            } else if region {
                "无法开始区域录制".to_owned()
            } else {
                "录制状态不可用".to_owned()
            });
        } else if region {
            self.message = None;
        } else {
            self.message = None;
            self.status = host_recording::Status {
                phase: host_recording::PHASE_STARTING,
                ..Default::default()
            };
            self.status_known = true;
        }
        cx.notify();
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
        let answer = Home::request_from(self.owner as HWND, RECORD_STOP);
        if answer == 0 {
            self.message = Some("录制状态不可用".to_owned());
        } else {
            self.status.phase = host_recording::PHASE_STOPPING;
            self.message = None;
        }
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.status.phase,
            host_recording::PHASE_RECORDING | host_recording::PHASE_PAUSED
        ) {
            return;
        }
        let answer = Home::request_from(self.owner as HWND, RECORD_TOGGLE_PAUSE);
        if answer == 0 {
            self.message = Some("录制状态不可用".to_owned());
        } else {
            self.status = host_recording::unpack(answer);
            self.status_known = true;
            self.message = None;
        }
        cx.notify();
    }

    fn recover_recordings(&mut self, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
            return;
        }
        if self.recovering {
            return;
        }
        if Home::request_from(self.owner as HWND, RECORD_RECOVER) != 0 {
            self.recovering = true;
            self.recovery_message = Some(tr("正在恢复录制，请稍候").to_owned());
            self.message = None;
            cx.notify();
        } else {
            self.recovery_finished(0, cx);
        }
    }

    fn recovery_finished(&mut self, answer: usize, cx: &mut Context<Self>) {
        self.recovering = false;
        if answer & 0xff != host_recording::RECOVERY_DONE {
            self.recovery_message = None;
            self.message = Some("无法恢复中断录制（请确认未在录制且已安装 FFmpeg）".to_owned());
        } else {
            let recovered = (answer >> 8) & 0xff;
            let failed = (answer >> 16) & 0xff;
            self.message = None;
            self.recovery_message = Some(if recovered == 0 && failed == 0 {
                "没有待恢复的中断录制".to_owned()
            } else if failed == 0 {
                platform_win::tr_format!(
                    "已恢复 {n} 个中断录制",
                    "Recovered {n} interrupted recording(s)",
                    "已恢復 {n} 個中斷錄製",
                    n = recovered
                )
            } else if recovered == 0 {
                platform_win::tr_format!(
                    "{n} 个中断录制未能恢复，素材已保留",
                    "{n} interrupted recording(s) could not be recovered; material was kept",
                    "{n} 個中斷錄製無法恢復，素材已保留",
                    n = failed
                )
            } else {
                let base = platform_win::tr_format!(
                    "已恢复 {n} 个中断录制",
                    "Recovered {n} interrupted recording(s)",
                    "已恢復 {n} 個中斷錄製",
                    n = recovered
                );
                let rest = platform_win::tr_format!(
                    "{n} 个仍待恢复",
                    "{n} still pending",
                    "{n} 個仍待恢復",
                    n = failed
                );
                format!("{base} · {rest}")
            });
            self.pending_recovery = host_recording::recovery_pending(&self.settings);
            self.refresh_projects(cx);
        }
        cx.notify();
    }

    fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let task = cx.spawn(async move |this, cx| {
            let projects = cx
                .background_spawn(async move { host_recording::list_projects(&settings) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.project_refresh_task = None;
                match projects {
                    Ok(mut items) => {
                        if let Some(p) = &this.player
                            && let Some(fresh) =
                                items.iter_mut().find(|item| item.id == p.project_id)
                            && let Some(old) =
                                this.projects.iter().find(|item| item.id == p.project_id)
                            && old.modified_at > fresh.modified_at
                        {
                            fresh.edits.clone_from(&old.edits);
                            fresh.modified_at = old.modified_at;
                        }
                        this.projects = items;
                    }
                    Err(message) => {
                        this.open_after_refresh = None;
                        this.message = Some(message.to_owned());
                    }
                }
                cx.notify();
            });
        });
        self.project_refresh_task = Some(task);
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

    fn player_seek_to(&mut self, position_ms: u64, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let position = player
            .timeline
            .locate(position_ms.min(player.duration_ms), player.playing);
        player.session = None;
        player.position_ms = position;
        player.start_ms = position;
        player.play_started = None;
        // Keep this project's last complete frame until the new decoder
        // publishes one. A seek or a clip boundary can take several ticks.
        player.loading = true;
        player.error = None;
        let path = player.path.clone();
        let seek = if player.playing {
            position
        } else {
            position.min(player.duration_ms.saturating_sub(80))
        };
        let audio = player.audio();
        let end = player
            .timeline
            .continuous_run()
            .map_or(player.duration_ms, |(_, end)| end);
        match host_recording::start_player(
            &path,
            seek,
            12,
            960,
            player.playing,
            end,
            Some(&audio),
            host_recording::PreviewEffects {
                canvas: if player.pick_zoom.is_some() {
                    Default::default()
                } else {
                    player.options.canvas
                },
                zooms: if player.pick_zoom.is_some() {
                    &[]
                } else {
                    &player.options.zooms
                },
                clips: &player.timeline.clips,
                dimensions: player.dimensions,
            },
        ) {
            Ok(session) => player.session = Some(session),
            Err(message) => {
                player.clear_image(cx);
                player.loading = false;
                player.playing = false;
                player.error = Some(message.to_owned());
            }
        }
        cx.notify();
    }

    fn player_open(&mut self, index: usize, play: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.open_after_refresh = None;
        if self.player.is_some() {
            return;
        }
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        if project.missing || project.removed {
            self.message = Some("录制文件已缺失".to_owned());
            cx.notify();
            return;
        }
        self.mic_check = None;
        self.mic_tick = None;
        self.cancel_player_export();
        self.player = None;
        self.player_tick = None;
        self.message = None;
        self.confirm_delete = None;
        self.probe_task = None;
        if project.duration_ms != 0 {
            self.load_project(project, play, w, cx);
            return;
        }
        self.probe_task = Some(cx.spawn_in(w, async move |this, cx| {
            let path = project.path.clone();
            let result = cx
                .background_spawn(async move { host_recording::media_info(&path) })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.probe_task = None;
                let Some(item) = this.projects.iter_mut().find(|p| {
                    p.id == project.id && p.path == project.path && !p.removed && !p.missing
                }) else {
                    return;
                };
                match result {
                    Ok((duration, tracks)) => {
                        item.duration_ms = duration;
                        item.tracks = tracks;
                        let item = item.clone();
                        this.load_project(item, play, w, cx);
                    }
                    Err(message) => this.message = Some(message.into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_project(
        &mut self,
        project: host_recording::Project,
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
        let mute = project.system_track.is_empty()
            && project.microphone_track.is_empty()
            && plan.as_ref().is_some_and(|plan| plan.mute);
        let volume = plan
            .as_ref()
            .map(|plan| plan.volume_percent)
            .filter(|volume| VOLUME_LEVELS.contains(volume))
            .unwrap_or(100);
        let system_mute = plan.as_ref().is_some_and(|plan| plan.system_mute);
        let system_volume = plan
            .as_ref()
            .map(|plan| plan.system_volume_percent)
            .filter(|volume| VOLUME_LEVELS.contains(volume))
            .unwrap_or(100);
        let microphone_mute = plan.as_ref().is_some_and(|plan| plan.microphone_mute);
        let microphone_volume = plan
            .as_ref()
            .map(|plan| plan.microphone_volume_percent)
            .filter(|volume| VOLUME_LEVELS.contains(volume))
            .unwrap_or(100);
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
            project_id: project.id,
            name: project.name,
            path: project.path,
            duration_ms,
            position_ms: 0,
            playing: play && !self.status.active() && !timeline.clips.is_empty(),
            start_ms: 0,
            play_started: None,
            session: None,
            image: None,
            loading: true,
            error: None,
            bar_bounds: Rc::new(RefCell::new(None)),
            timeline,
            time_fields: None,
            pick_zoom: None,
            preview_bounds: Rc::new(RefCell::new(None)),
            last_scrub: None,
            baseline: project
                .edits
                .iter()
                .rev()
                .find(|e| e.kind == "trim-audio")
                .map(|e| e.id.clone()),
            draft: false,
            dirty: None,
            save_error: None,
            dimensions: (project.width, project.height),
            has_audio: !project.tracks.is_empty()
                || !project.system_track.is_empty()
                || !project.microphone_track.is_empty(),
            mute,
            volume,
            system_track: project.system_track.clone(),
            microphone_track: project.microphone_track.clone(),
            system_mute,
            system_volume,
            microphone_mute,
            microphone_volume,
            annotations,
            annotation_input,
            idle_suggestions: Vec::new(),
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

    fn start_player_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
                        .and_then(|p| p.dirty)
                        .is_some_and(|time| time.elapsed() >= Duration::from_millis(850))
                    {
                        this.player_save_edit(cx);
                    }
                    let Some(player) = this.player.as_mut() else {
                        return false;
                    };
                    delay = if player.session.is_some() { 50 } else { 180 };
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
                            && let Some(pixels) = image::RgbaImage::from_raw(
                                frame.width, frame.height, frame.bgra,
                            )
                        {
                            let next = Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]));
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
                    if player.playing
                        && let Some((last, end)) = player.timeline.continuous_run()
                    {
                        let pos = player_position(player);
                        if ended || pos >= end {
                            if let Some(next) = player.timeline.clips.get(last + 1).copied() {
                                this.player_seek_to(next.start, cx);
                                return true;
                            }
                            player.timeline.active = last;
                            player.position_ms = end;
                            player.playing = false;
                            player.play_started = None;
                            ended = true;
                        } else {
                            player.timeline.locate(pos, false);
                            player.position_ms = pos;
                        }
                    }
                    if ended {
                        player.session = None;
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

    fn player_preview_trim(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let Some(first) = player.timeline.clips.first().copied() else {
            return;
        };
        if self.status.active() {
            return;
        }
        player.playing = true;
        self.player_seek_to(first.start, cx);
        self.start_player_tick(w, cx);
    }

    fn apply_mix(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.player.as_mut() {
            p.changed();
        }
        if let Some(player) = self.player.as_ref()
            && player.playing
        {
            self.player_seek_to(player_position(player), cx);
        }
        cx.notify();
    }

    fn player_toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.mute = !player.mute;
        }
        self.apply_mix(cx);
    }

    fn player_toggle_system_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.system_mute = !player.system_mute;
        }
        self.apply_mix(cx);
    }

    fn player_toggle_microphone_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.microphone_mute = !player.microphone_mute;
        }
        self.apply_mix(cx);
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
        player.changed();
        player.annotations.push(host_recording::TextAnnotation {
            start_ms: start,
            end_ms: end,
            text,
        });
        let len = player
            .annotation_input
            .read(cx)
            .query()
            .encode_utf16()
            .count();
        player.annotation_input.update(cx, |field, cx| {
            field.replace_text_in_range(Some(0..len), "", w, cx);
        });
        player.export_note = None;
        cx.notify();
    }

    fn player_remove_annotation(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut()
            && index < player.annotations.len()
        {
            player.annotations.remove(index);
            player.changed();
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
        if audio && !p.has_audio {
            p.idle_note = Some("原片没有可分析的音轨".into());
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        p.idle_cancel = Some(AnalysisCancel(cancel.clone()));
        p.idle_note = None;
        p.idle_suggestions.clear();
        let path = p.path.clone();
        let id = p.project_id.clone();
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
                let Some(p) = this.player.as_mut().filter(|p| p.project_id == id) else {
                    return;
                };
                if !p
                    .idle_cancel
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(&c.0, &cancel))
                {
                    return;
                }
                let cancelled = cancel.load(Ordering::Acquire);
                p.idle_cancel = None;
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

    fn player_save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.dirty.take().is_none() {
            return;
        }
        match host_recording::save_project_edit_plan(
            &p.project_id,
            p.duration_ms,
            &p.plan(),
            p.baseline.as_deref(),
            p.draft,
        ) {
            Ok(edit) => {
                p.baseline = Some(edit.id.clone());
                p.save_error = None;
                if let Some(project) = self
                    .projects
                    .iter_mut()
                    .find(|project| project.id == p.project_id)
                {
                    if p.draft && project.edits.last().is_some_and(|e| e.kind == "trim-audio") {
                        project.edits.pop();
                    }
                    project.modified_at = edit.created_at;
                    project.edits.push(edit);
                }
                p.draft = true;
            }
            Err(message) => p.save_error = Some(message),
        }
        cx.notify();
    }

    fn player_start_export(&mut self, cx: &mut Context<Self>) {
        self.player_save_edit(cx);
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
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        player.exporting = true;
        player.export_cancel = Some(cancel.clone());
        player.export_progress = Some(progress.clone());
        player.export_note = None;
        let path = player.path.clone();
        let plan = player.plan();
        let duration = player.duration_ms;
        let dimensions = player.dimensions;
        let audio = player.audio();
        let project_id = player.project_id.clone();
        let export_id = project_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let result = host_recording::export_project(
                        &path, duration, &plan, dimensions, &audio, cancel, progress,
                    );
                    if let Ok(file) = &result {
                        let _ = host_recording::remember_export(&export_id, file);
                    }
                    result
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(player) = this.player.as_mut()
                    && player.project_id == project_id
                {
                    player.exporting = false;
                    player.export_cancel = None;
                    player.export_progress = None;
                    player.export_note = Some(match result {
                        Ok(output) => {
                            player.output = output.to_string_lossy().into_owned();
                            if let Some(p) = this.projects.iter_mut().find(|p| p.id == project_id) {
                                p.last_export.clone_from(&player.output);
                            }
                            format!("{} · {}", tr("已导出"), output.display())
                        }
                        Err(message) => message.to_owned(),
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

    fn player_toggle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
                player.session = None;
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
            player.playing = true;
        }
        self.player_seek_to(position, cx);
        self.start_player_tick(w, cx);
    }

    fn player_step(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else {
            return;
        };
        let current = player_position(player) as i64;
        let duration = player.duration_ms as i64;
        let target = (current + delta_ms).clamp(0, duration.max(0)) as u64;
        self.player_seek_to(target, cx);
    }

    pub(super) fn player_close(&mut self, cx: &mut Context<Self>) {
        self.player_save_edit(cx);
        if let Some(error) = self.player.as_ref().and_then(|p| p.save_error) {
            self.message = Some(error.into());
            cx.notify();
            return;
        }
        self.cancel_player_export();
        if let Some(p) = self.player.as_mut() {
            p.clear_image(cx);
        }
        self.player = None;
        self.player_tick = None;
        self.message = None;
        self.rename = None;
        cx.emit(EditorChanged);
        self.hit = Some(search::Highlight::new("录制项目", Some(&self.scroll), cx));
        cx.notify();
    }

    fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some((id, field)) = &self.rename else {
            return;
        };
        if field.read(cx).composing() {
            return;
        }
        let name = field.read(cx).query().trim().to_owned();
        match host_recording::rename_project(id, &name) {
            Ok(()) => {
                if let Some(p) = self.player.as_mut().filter(|p| &p.project_id == id) {
                    p.name.clone_from(&name);
                    p.error = None;
                }
                if let Some(p) = self.projects.iter_mut().find(|p| &p.id == id) {
                    p.name = name;
                }
                self.rename = None;
                self.message = None;
                self.refresh_projects(cx);
            }
            Err(e) => {
                if let Some(p) = self.player.as_mut() {
                    p.error = Some(e.into());
                } else {
                    self.message = Some(e.into());
                }
            }
        }
        cx.notify();
    }

    fn play_project(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.player_open(index, false, w, cx);
    }
    fn reveal_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        self.message = host_recording::locate_project(&project.id)
            .err()
            .map(str::to_owned);
        cx.notify();
    }
    fn remove_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        match host_recording::remove_project(&project.id) {
            Ok(()) => {
                self.message = None;
                self.confirm_delete = None;
                self.refresh_projects(cx);
            }
            Err(message) => self.message = Some(message.to_owned()),
        }
        cx.notify();
    }
    fn restore_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        match host_recording::restore_project(&project.id) {
            Ok(()) => {
                self.message = None;
                self.confirm_delete = None;
                self.refresh_projects(cx);
            }
            Err(message) => self.message = Some(message.to_owned()),
        }
        cx.notify();
    }
    fn delete_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        let id = project.id.clone();
        if self.confirm_delete.as_deref() != Some(id.as_str()) {
            self.confirm_delete = Some(id);
            cx.notify();
            return;
        }
        self.confirm_delete = None;
        match host_recording::delete_project_media(&id) {
            Ok(()) => {
                self.message = None;
                self.recovery_message = Some("已删除录制素材".to_owned());
                if self
                    .player
                    .as_ref()
                    .is_some_and(|player| player.project_id == id)
                {
                    self.cancel_player_export();
                    if let Some(p) = self.player.as_mut() {
                        p.clear_image(cx);
                    }
                    self.player = None;
                    self.player_tick = None;
                    cx.emit(EditorChanged);
                }
                self.pending_recovery = host_recording::recovery_pending(&self.settings);
                self.refresh_projects(cx);
            }
            Err(message) => self.message = Some(message.to_owned()),
        }
        cx.notify();
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        if !self.status.active() {
            return;
        }
        let answer = Home::request_from(self.owner as HWND, RECORD_SHOW_BAR);
        self.message = (answer == 0).then(|| "录制状态不可用".to_owned());
        cx.notify();
    }

    fn open_directory(&mut self, cx: &mut Context<Self>) {
        match host_recording::open_output_dir(&self.settings) {
            Ok(()) => self.message = None,
            Err(message) => self.message = Some(message.to_owned()),
        }
        cx.notify();
    }

    fn spot(&self, label: &str, row: Div) -> Div {
        search::mark(self.hit.as_ref(), &[label], row)
    }

    fn option_control(id: &'static str, text: &'static str) -> Stateful<Div> {
        Self::option_control_owned(id, tr(text).to_owned())
    }

    fn gain_control(
        &self,
        id: &'static str,
        label: &'static str,
        gain: u32,
        microphone: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.picker.button(
            id,
            tr(label).to_owned(),
            tr(gain_key(gain)).to_owned(),
            184.,
            true,
            Some(gain.to_string()),
            || {
                GAIN_LEVELS
                    .into_iter()
                    .map(|gain| (Some(gain.to_string()), tr(gain_key(gain)).to_owned()))
                    .collect()
            },
            move |this, key, _w, cx| {
                let Some(gain) = key
                    .and_then(|key| key.parse::<u32>().ok())
                    .filter(|gain| GAIN_LEVELS.contains(gain))
                else {
                    return;
                };
                let mut next = this.settings.clone();
                if microphone {
                    next.audio_microphone_gain = gain;
                } else {
                    next.audio_system_gain = gain;
                }
                this.save_settings(next, cx);
            },
            cx,
        )
    }

    fn option_control_owned(
        id: &'static str,
        text: impl Into<gpui::SharedString>,
    ) -> Stateful<Div> {
        let text = text.into();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(text.clone())
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .h(px(if general::compact() { 28. } else { 32. }))
            .px(px(12.))
            .rounded(general::edge(6.))
            .text_size(px(13.))
            .border_1()
            .text_color(rgb(0x244362))
            .bg(rgb(0xfafcfe))
            .border_color(rgb(0xd7e1ec))
            .hover(|v| v.bg(rgb(0xe3edf7)))
            .active(|v| v.bg(gpui::rgb(general::colors().pressed)))
            .focus_visible(|v| v.border_color(rgb(0x20344a)))
            .w(px(184.))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(
                div()
                    .flex_none()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(11.))
                    .child("\u{e70d}"),
            )
    }
}

impl Render for Page {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            host_recording::PHASE_STARTING => (tr("准备中"), 0xb56a00),
            host_recording::PHASE_RECORDING => (tr("录制中"), 0x2e7d51),
            host_recording::PHASE_PAUSED => (tr("已暂停"), 0xb56a00),
            host_recording::PHASE_STOPPING => (tr("正在停止"), 0xb56a00),
            host_recording::PHASE_ERROR => (tr("录制失败"), 0xb42318),
            _ if !self.status_known => (tr("录制状态不可用"), 0x637486),
            host_recording::PHASE_SAVED => (tr("录制已保存"), 0x2e7d51),
            host_recording::PHASE_PARTIAL => (tr("录制中断，已保存部分视频"), 0xb56a00),
            phase => (tr(host_recording::result_label(phase)), 0x637486),
        };
        let detail = match self.status.phase {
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
            _ if self.status.error_code != 0 => {
                tr(host_recording::error_key(self.status.error_code)).to_owned()
            }
            host_recording::PHASE_SAVED => self.last_output.clone().unwrap_or_default(),
            phase => tr(host_recording::result_label(phase)).to_owned(),
        };
        let audio_line = self
            .status
            .audio_known
            .then(|| tr(host_recording::audio_tracks_key(self.status.audio_tracks)).to_owned());
        let audio_warning = (self.status.audio_known && self.status.audio_warning != 0)
            .then(|| tr(host_recording::audio_warning_key(self.status.audio_warning)).to_owned());
        let target_ready = match self.mode.as_str() {
            "region" => true,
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
                .w(px(92.))
                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
        } else if self.status.phase == host_recording::PHASE_STOPPING {
            control("record-stopping", "正在停止录制...", false)
                .w(px(118.))
                .opacity(0.6)
        } else if !target_ready || !self.status_known || self.recovering {
            control("record-start", start_label, false)
                .w(px(112.))
                .opacity(0.55)
                .cursor_default()
        } else {
            control("record-start", start_label, true)
                .tab_index(0)
                .w(px(112.))
                .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx)))
        };
        let pause_action = match self.status.phase {
            host_recording::PHASE_RECORDING => Some(
                control("record-pause", "暂停录制", false)
                    .tab_index(0)
                    .w(px(92.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            ),
            host_recording::PHASE_PAUSED if self.status.error_code == 0 => Some(
                control("record-resume", "继续录制", true)
                    .tab_index(0)
                    .w(px(92.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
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
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(24.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(if self.player.is_some() {
                                    "录制剪辑"
                                } else {
                                    "录屏工作台"
                                })),
                        )
                        .child(note(self.source_summary()).truncate()),
                )
                .children(self.settings_receipt.view(_w, cx))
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
        let status_group = (!self.status_known || self.status.phase != host_recording::PHASE_IDLE)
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
                    .when_some(audio_line, |row, text| row.child(note(text)))
                    .when_some(audio_warning, |row, text| {
                        row.child(note(text).text_color(rgb(0xb56a00)))
                    })
            });
        let storage = self.storage_card(cx);
        let microphone_id = self.settings.audio_microphone_device_id.trim();
        let microphone_missing = !microphone_id.is_empty()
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
            tr("已选设备不可用").to_owned()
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
        let frame_rate_control = self.picker.button(
            "record-frame-rate",
            tr("帧率").to_owned(),
            tr(frame_rate_key(self.settings.frame_rate)).to_owned(),
            184.,
            true,
            Some(self.settings.frame_rate.to_string()),
            || {
                FRAME_RATES
                    .into_iter()
                    .map(|rate| (Some(rate.to_string()), tr(frame_rate_key(rate)).to_owned()))
                    .collect()
            },
            |this, key, _w, cx| {
                let Some(rate) = key
                    .and_then(|key| key.parse::<u32>().ok())
                    .filter(|rate| FRAME_RATES.contains(rate))
                else {
                    return;
                };
                let mut next = this.settings.clone();
                next.frame_rate = rate;
                this.save_settings(next, cx);
            },
            cx,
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
        );
        let countdown_control = self.picker.button(
            "record-countdown",
            tr("倒计时").to_owned(),
            tr(countdown_key(self.settings.countdown)).to_owned(),
            184.,
            true,
            Some(self.settings.countdown.to_string()),
            || {
                COUNTDOWNS
                    .into_iter()
                    .map(|seconds| {
                        (Some(seconds.to_string()), tr(countdown_key(seconds)).to_owned())
                    })
                    .collect()
            },
            |this, key, _w, cx| {
                let Some(seconds) = key
                    .and_then(|key| key.parse::<u32>().ok())
                    .filter(|seconds| COUNTDOWNS.contains(seconds))
                else {
                    return;
                };
                let mut next = this.settings.clone();
                next.countdown = seconds;
                this.save_settings(next, cx);
            },
            cx,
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
        let audio_group = self.spot("声音", toolbar::group())
            .child(
                self.spot("系统声音", toolbar::entry(false))
                    .child(icon("\u{e8d6}"))
                    .child(general::label("系统声音", "通过 WASAPI 回环录制默认播放设备；可单独使用或与麦克风混合，失败时保留可用音轨"))
                    .child(
                        switch("record-system-audio", "系统声音", self.settings.audio_system)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_system(cx))),
                    ),
            )
            .child(
                self.spot("系统音量", toolbar::entry(false))
                    .child(icon("\u{e8d6}"))
                    .child(general::label("系统音量", "系统声音增益；100% 为原始音量"))
                    .child(self.gain_control(
                        "record-system-gain",
                        "系统音量",
                        self.settings.audio_system_gain,
                        false,
                        cx,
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
                        microphone_label.clone(),
                        184.,
                        true,
                        (!microphone_id.is_empty()).then(|| microphone_id.to_owned()),
                        move || microphone_choices,
                        |this, key, _w, cx| {
                            if this.status.active() {
                                this.message = Some("正在录制，请先点击停止".to_owned());
                                cx.notify();
                                return;
                            }
                            let mut next = this.settings.clone();
                            next.audio_microphone_device_id = key.unwrap_or_default();
                            this.save_settings(next, cx);
                        },
                        cx,
                    )),
            )
            .child(
                self.spot("麦克风音量", toolbar::entry(true))
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风音量", "麦克风增益；100% 为原始音量"))
                    .child(self.gain_control(
                        "record-mic-gain",
                        "麦克风音量",
                        self.settings.audio_microphone_gain,
                        true,
                        cx,
                    )),
            );

        let recovery_section = if !self.status.active() && self.pending_recovery > 0 {
            let text = platform_win::tr_format!(
                "发现 {n} 个中断录制，恢复时将按原格式另存为 MP4 或 WebM，保留原素材。",
                "Found {n} interrupted recordings. Recovery saves a new MP4 or WebM in the original format and keeps the source.",
                "發現 {n} 個中斷錄製，復原時將按原格式另存為 MP4 或 WebM，保留原素材。",
                n = self.pending_recovery
            );
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(toolbar::heading("中断录制恢复"))
                    .child(
                        self.spot(
                            "中断录制恢复",
                            toolbar::group()
                                .px(px(18.))
                                .py(px(12.))
                                .child(note(text))
                                .child(
                                    div().mt(px(6.)).child(
                                        control(
                                            "record-recover",
                                            if self.recovering {
                                                "正在恢复录制，请稍候"
                                            } else {
                                                "恢复中断录制"
                                            },
                                            !self.recovering,
                                        )
                                        .tab_index(0)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.recover_recordings(cx)
                                            }),
                                        ),
                                    ),
                                ),
                        ),
                    ),
            )
        } else {
            None
        };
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
            .when(self.player.is_none() || self.status.active(), |page| {
                page.when_some(status_group, |page, section| page.child(section))
            })
            .when_some(self.message.clone(), |page, message| {
                page.child(note(platform_win::locale::tr_error(&message)).text_color(rgb(0xb42318)))
            })
            .when_some(self.recovery_message.clone(), |page, message| {
                page.child(note(platform_win::locale::tr_error(&message)).text_color(rgb(0x2e7d51)))
            });
        if let Some(player) = player_section {
            return page.child(player);
        }
        page.when(
            !self.status.active() && self.settings.audio_system,
            |page| {
                page.child(note(if self.mode == "window" {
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
