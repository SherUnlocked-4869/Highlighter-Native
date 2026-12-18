//! 录屏工作台、录制历史和剪辑预览。
mod workbench;
mod preflight;
use super::*;
use highlighter_host::{
    home::{
        RECORD_RECOVER, RECORD_RECOVERY_STATUS, RECORD_REGION, RECORD_SHOW_BAR, RECORD_START, RECORD_START_WINDOW,
        RECORD_STATUS, RECORD_STOP,
    },
    home::RECORD_TOGGLE_PAUSE,
    recording as host_recording,
    settings::recording::{
        self as recording_settings, RecordingSettings, COUNTDOWNS, FRAME_RATES, GAIN_LEVELS,
        QUALITY_LEVELS, countdown_key, frame_rate_key, gain_key, quality_key,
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

const VOLUME_LEVELS: [u32; 4] = [50, 100, 150, 200];
fn volume_key(volume: u32) -> &'static str {
    match volume {
        50 => "音量 50%",
        150 => "音量 150%",
        200 => "音量 200%",
        _ => "音量 100%",
    }
}
fn next_volume(volume: u32) -> u32 {
    let index = VOLUME_LEVELS.iter().position(|level| *level == volume).unwrap_or(1);
    VOLUME_LEVELS[(index + 1) % VOLUME_LEVELS.len()]
}
fn export_format_label(format: &str) -> &'static str {
    match format {
        "webm" => "WebM",
        "gif" => "GIF",
        _ => "MP4",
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
    image: Option<Arc<gpui::Image>>,
    loading: bool,
    error: Option<String>,
    bar_bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    seeking: bool,
    last_scrub: Option<Instant>,
    trim_start_ms: u64,
    trim_end_ms: u64,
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
    idle_busy: bool,
    idle_task: Option<gpui::Task<()>>,
    format: String,
    exporting: bool,
    export_cancel: Option<Arc<AtomicBool>>,
    export_progress: Option<Arc<AtomicU32>>,
    export_note: Option<String>,
    export_task: Option<gpui::Task<()>>,
}

impl PlayerState {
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
    hit_label: Option<&'static str>,
    hit_pending: Rc<std::cell::Cell<bool>>,
    focus: FocusHandle,
}

fn idle_status() -> host_recording::Status {
    host_recording::Status { phase: host_recording::PHASE_IDLE, ..Default::default() }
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
        let _ = w;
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
            hit_label: None,
            hit_pending: Rc::new(std::cell::Cell::new(false)),
            focus: cx.focus_handle(),
        }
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
        if self.player.is_none() || event.is_held {
            return false;
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        if self
            .player
            .as_ref()
            .is_some_and(|player| player.annotation_input.read(cx).focus_handle(cx).is_focused(w))
        {
            if event.keystroke.key == "enter"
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
        self.start_poll(w, cx);
    }

    pub(super) fn open_last_take(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status.phase, host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL)
            && self.status.error_code != host_recording::ERROR_INDEX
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
        self.mic_check = None;
        self.mic_tick = None;
        self.probe_task = None;
        self.visible = false;
        self.open_after_refresh = None;
        self.poll_task = None;
        self.hit_label = None;
        self.hit_pending.set(false);
        self.cancel_player_export();
        self.player = None;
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
        let task = cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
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
                        if this.mode == "window" { this.refresh_windows(cx); }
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
        });
        self.poll_task = Some(task);
    }

    pub(super) fn focus_hit(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if name == "录屏" {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            w.refresh();
            return;
        }
        let target = match name {
            "开始录制" | "停止录制" | "开始区域录制" | "当前状态" => "当前状态",
            "打开保存目录" | "保存位置" | "最近保存" => "保存位置",
            "最近录制" | "录制历史" => "录制项目",
            "帧率" | "画质" | "倒计时" | "录制参数" | "鼠标高亮" => "录制参数",
            "系统声音" | "系统音量" | "麦克风" | "麦克风音量" | "麦克风设备" => "声音",
            "选择录制保存目录" | "恢复默认目录" | "录制保存目录" => "保存位置",
            "实际保留音轨" => "当前状态",
            "中断录制恢复" | "恢复中断录制" => "中断录制恢复",
            "标注文字" | "添加标注" | "删除标注" | "分析空闲片段" | "空闲片段" | "系统音轨"
            | "麦克风音轨" => "内置播放器",
            "录制项目" | "内置播放器" | "播放" => "录制项目",
            "录制目标" | "录制目标（显示器）" | "录制显示器" | "录制窗口" | "窗口录制"
            | "全屏录制" | "区域录制" | "录制模式" => "录制目标",
            _ => name,
        };
        self.hit_label = Some(target);
        self.hit_pending.set(true);
        cx.notify();
        w.refresh();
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
            if let Some(player) = self.player.as_mut() && player.playing {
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
        if self.selected.is_empty() && let [first] = self.monitors.as_slice() {
            self.selected = first.id.clone();
        }
        cx.notify();
    }

    fn save_settings(&mut self, next: RecordingSettings, cx: &mut Context<Self>) {
        match self.settings.save_changes(next) {
            Some(saved) => {
                if saved.audio_microphone_device_id != self.settings.audio_microphone_device_id
                    || saved.audio_microphone != self.settings.audio_microphone {
                    self.mic_check = None;
                    self.mic_tick = None;
                }
                self.settings = saved;
                self.message = None;
            }
            None => self.message = Some("无法保存录屏设置".to_owned()),
        }
        cx.notify();
    }

    fn select_display(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
            return;
        }
        let Some(monitor) = self.monitors.get(index) else { return };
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
        let Some(window) = self.windows.get(index) else { return };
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

    fn choose_microphone(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some("正在录制，请先点击停止".to_owned());
            cx.notify();
            return;
        }
        self.microphones = host_recording::microphones();
        cx.notify();
        let mut labels: Vec<String> = vec![tr("默认输入设备").to_owned()];
        labels.extend(self.microphones.iter().map(|device| device.name.clone()));
        let selected = self.settings.audio_microphone_device_id.as_str();
        let current = if selected.is_empty() {
            0
        } else {
            self.microphones
                .iter()
                .position(|device| device.id == selected)
                .map_or(0, |index| index + 1)
        };
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let Some(index) = crate::home::toolbar::choose(&refs, current, w) else { return };
        let id = if index == 0 {
            String::new()
        } else {
            self.microphones
                .get(index - 1)
                .map(|device| device.id.clone())
                .unwrap_or_default()
        };
        let mut next = self.settings.clone();
        next.audio_microphone_device_id = id;
        self.save_settings(next, cx);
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

    fn choose_frame_rate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<&str> = FRAME_RATES.iter().map(|rate| tr(frame_rate_key(*rate))).collect();
        let current = FRAME_RATES.iter().position(|rate| *rate == self.settings.frame_rate).unwrap_or(0);
        let Some(index) = crate::home::toolbar::choose(&labels, current, w) else { return };
        let mut next = self.settings.clone();
        next.frame_rate = FRAME_RATES[index];
        self.save_settings(next, cx);
    }

    fn choose_quality(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<&str> = QUALITY_LEVELS.iter().map(|quality| tr(quality_key(quality))).collect();
        let current = QUALITY_LEVELS.iter().position(|quality| *quality == self.settings.quality).unwrap_or(0);
        let Some(index) = crate::home::toolbar::choose(&labels, current, w) else { return };
        let mut next = self.settings.clone();
        next.quality = QUALITY_LEVELS[index].to_owned();
        self.save_settings(next, cx);
    }

    fn choose_countdown(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<&str> = COUNTDOWNS.iter().map(|seconds| tr(countdown_key(*seconds))).collect();
        let current = COUNTDOWNS.iter().position(|seconds| *seconds == self.settings.countdown).unwrap_or(0);
        let Some(index) = crate::home::toolbar::choose(&labels, current, w) else { return };
        let mut next = self.settings.clone();
        next.countdown = COUNTDOWNS[index];
        self.save_settings(next, cx);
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

    fn choose_gain(&mut self, microphone: bool, w: &mut Window, cx: &mut Context<Self>) {
        let current_gain = if microphone {
            self.settings.audio_microphone_gain
        } else {
            self.settings.audio_system_gain
        };
        let labels: Vec<&str> = GAIN_LEVELS.iter().map(|gain| gain_key(*gain)).collect();
        let current = GAIN_LEVELS.iter().position(|gain| *gain == current_gain).unwrap_or(0);
        let Some(index) = crate::home::toolbar::choose(&labels, current, w) else { return };
        let mut next = self.settings.clone();
        if microphone {
            next.audio_microphone_gain = GAIN_LEVELS[index];
        } else {
            next.audio_system_gain = GAIN_LEVELS[index];
        }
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
        self.probe_task = None;
        self.recovery_message = None;
        self.cancel_player_export();
        self.player = None;
        self.player_tick = None;
        let region = self.mode == "region";
        let command = if self.mode == "window" {
            if self.window_task.is_some() || self.selected_window == 0
                || !self.windows.iter().any(|window| window.handle == self.selected_window && window.available())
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
            if !self.monitors.iter().any(|monitor| monitor.id == self.selected) {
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
            host_recording::PHASE_STARTING | host_recording::PHASE_RECORDING | host_recording::PHASE_PAUSED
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
        if self.recovering { return; }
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
                    Ok(items) => this.projects = items,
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
        if !self.visible || self.status.active() || self.player.is_some() { return; }
        let mut jobs: Vec<(String, String, u64)> = Vec::new();
        for project in indices.iter().filter_map(|&i| self.projects.get(i)) {
            if jobs.len() + self.project_thumb_tasks.len() >= 2 { break; }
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
                    .background_spawn(async move { host_recording::video_thumbnail(&path, time, 160) })
                    .await;
                let image = bytes.ok().map(|bytes| {
                    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
                });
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
        let Some(player) = self.player.as_mut() else { return };
        let position = position_ms.min(player.duration_ms);
        player.session = None;
        player.position_ms = position;
        player.start_ms = position;
        player.play_started = None;
        player.image = None;
        player.loading = true;
        player.error = None;
        let path = player.path.clone();
        let seek = if position == player.duration_ms { position.saturating_sub(100) } else { position };
        let audio = player.audio();
        let end = player.trim_end_ms;
        match host_recording::start_player(&path, seek, 12, 960, player.playing, end, Some(&audio)) {
            Ok(session) => player.session = Some(session),
            Err(message) => {
                player.loading = false;
                player.playing = false;
                player.error = Some(message.to_owned());
            }
        }
        cx.notify();
    }

    fn player_open(&mut self, index: usize, play: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.open_after_refresh = None;
        let Some(project) = self.projects.get(index).cloned() else { return };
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
            let result = cx.background_spawn(async move { host_recording::media_info(&path) }).await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.probe_task = None;
                let Some(item) = this.projects.iter_mut().find(|p|
                    p.id == project.id && p.path == project.path && !p.removed && !p.missing
                ) else { return };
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

    fn load_project(&mut self, project: host_recording::Project, play: bool, w: &mut Window, cx: &mut Context<Self>) {
        let duration_ms = project.duration_ms;
        let plan = host_recording::latest_edit_plan(&project);
        let mut trim_start_ms = plan.as_ref().map(|plan| plan.trim_start_ms).unwrap_or(0);
        let mut trim_end_ms = plan.as_ref().map(|plan| plan.trim_end_ms).unwrap_or(duration_ms);
        if duration_ms > 0 {
            trim_start_ms = trim_start_ms.min(duration_ms);
            trim_end_ms = trim_end_ms.clamp(trim_start_ms, duration_ms);
            if trim_end_ms <= trim_start_ms {
                trim_start_ms = 0;
                trim_end_ms = duration_ms;
            }
        } else {
            trim_start_ms = 0;
            trim_end_ms = 0;
        }
        let mute = plan.as_ref().is_some_and(|plan| plan.mute);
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
        let annotations = plan.as_ref().map(|plan| plan.annotations.clone()).unwrap_or_default();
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
        self.player = Some(PlayerState {
            project_id: project.id,
            name: project.name,
            path: project.path,
            duration_ms,
            position_ms: 0,
            playing: play && !self.status.active(),
            start_ms: 0,
            play_started: None,
            session: None,
            image: None,
            loading: true,
            error: None,
            bar_bounds: Rc::new(RefCell::new(None)),
            seeking: false,
            last_scrub: None,
            trim_start_ms,
            trim_end_ms,
            has_audio: !project.tracks.is_empty() || !project.system_track.is_empty() || !project.microphone_track.is_empty(),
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
            idle_busy: false,
            idle_task: None,
            format: "mp4".to_owned(),
            exporting: false,
            export_cancel: None,
            export_progress: None,
            export_note: None,
            export_task: None,
        });
        self.player_seek_to(trim_start_ms, cx);
        self.start_player_tick(w, cx);
        cx.notify();
    }

    fn start_player_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.player_tick.is_some() {
            return;
        }
        let task = cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let alive = this.update_in(cx, |this, _w, cx| {
                let Some(player) = this.player.as_mut() else {
                    return false;
                };
                if player.session.is_none() && !player.exporting { return true; }
                let mut stop_session = false;
                if let Some(session) = player.session.as_ref() {
                    if session.audio_failed() {
                        player.error = Some("音频输出不可用，继续静音预览".into());
                    }
                    if let Some(bytes) = session.take_latest() {
                        player.image = Some(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            bytes,
                        )));
                        player.loading = false;
                        if player.playing {
                            player.play_started.get_or_insert_with(Instant::now);
                        } else {
                            stop_session = true;
                        }
                    } else if session.finished() {
                        player.loading = false;
                        if player.image.is_none() {
                            player.error = Some("无法读取预览画面，请尝试播放原片".to_owned());
                        }
                        if player.playing {
                            player.position_ms = player_position(player);
                            player.playing = false;
                            player.play_started = None;
                        }
                        stop_session = true;
                    }
                }
                if stop_session {
                    player.session = None;
                }
                if player.playing
                    && let Some(started) = player.play_started
                {
                    let current = player
                        .start_ms
                        .saturating_add(started.elapsed().as_millis() as u64);
                    let end = if player.trim_end_ms > 0 {
                        player.trim_end_ms.min(player.duration_ms)
                    } else {
                        player.duration_ms
                    };
                    if end > 0 && current >= end {
                        player.position_ms = end;
                        player.playing = false;
                        player.play_started = None;
                        player.session = None;
                        player.loading = false;
                    } else {
                        player.position_ms = current;
                    }
                }
                cx.notify();
                true
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        });
        self.player_tick = Some(task);
    }

    fn player_set_trim(&mut self, start: bool, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        let duration = player.duration_ms;
        if duration == 0 {
            return;
        }
        let position = player_position(player).min(duration);
        if let Some(player) = self.player.as_mut() {
            if start {
                player.trim_start_ms = position.min(player.trim_end_ms.saturating_sub(1));
            } else {
                player.trim_end_ms = position
                    .max(player.trim_start_ms.saturating_add(1))
                    .min(duration);
            }
        }
        cx.notify();
    }

    fn player_preview_trim(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        let start = player.trim_start_ms.min(player.duration_ms);
        if let Some(player) = self.player.as_mut() {
            player.position_ms = start;
            player.playing = true;
            player.play_started = None;
        }
        self.player_seek_to(start, cx);
        self.start_player_tick(w, cx);
    }

    fn apply_mix(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_ref() && player.playing {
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

    fn player_cycle_volume(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        player.volume = next_volume(player.volume);
        self.apply_mix(cx);
    }

    fn player_toggle_system_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.system_mute = !player.system_mute;
        }
        self.apply_mix(cx);
    }

    fn player_cycle_system_volume(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.system_volume = next_volume(player.system_volume);
        }
        self.apply_mix(cx);
    }

    fn player_toggle_microphone_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.microphone_mute = !player.microphone_mute;
        }
        self.apply_mix(cx);
    }

    fn player_cycle_microphone_volume(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.microphone_volume = next_volume(player.microphone_volume);
        }
        self.apply_mix(cx);
    }

    fn player_add_annotation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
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
        player.annotations.push(host_recording::TextAnnotation {
            start_ms: start,
            end_ms: end,
            text,
        });
        let len = player.annotation_input.read(cx).query().encode_utf16().count();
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
        }
        cx.notify();
    }

    fn player_analyze_idle(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        if player.idle_busy {
            return;
        }
        player.idle_busy = true;
        player.idle_note = None;
        player.idle_suggestions.clear();
        let path = player.path.clone();
        let project_id = player.project_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { host_recording::suggest_idle_segments(&path, 2000) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(player) = this.player.as_mut()
                    && player.project_id == project_id
                {
                    player.idle_busy = false;
                    player.idle_task = None;
                    match result {
                        Ok(segments) => {
                            player.idle_note =
                                segments.is_empty().then(|| "未发现空闲片段".to_owned());
                            player.idle_suggestions = segments;
                        }
                        Err(message) => {
                            player.idle_note = Some(message.to_owned());
                        }
                    }
                }
                cx.notify();
            });
        });
        if let Some(player) = self.player.as_mut() {
            player.idle_task = Some(task);
        }
        cx.notify();
    }

    fn player_use_idle_edge(&mut self, index: usize, as_start: bool, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        let Some(segment) = player.idle_suggestions.get(index).cloned() else { return };
        let duration = player.duration_ms;
        if as_start {
            let candidate = segment.end_ms.min(duration);
            if candidate < player.trim_end_ms {
                player.trim_start_ms = candidate;
                player.export_note = None;
            } else {
                player.export_note = Some("裁剪范围无效".to_owned());
            }
        } else {
            let candidate = segment.start_ms.max(1).min(duration);
            if candidate > player.trim_start_ms {
                player.trim_end_ms = candidate;
                player.export_note = None;
            } else {
                player.export_note = Some("裁剪范围无效".to_owned());
            }
        }
        cx.notify();
    }

    fn player_cycle_format(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        player.format = match player.format.as_str() {
            "mp4" => "webm".to_owned(),
            "webm" => "gif".to_owned(),
            _ => "mp4".to_owned(),
        };
        cx.notify();
    }

    fn player_save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        let audio = player.audio();
        let result = host_recording::save_project_edit_plan(
            &player.project_id,
            player.trim_start_ms,
            player.trim_end_ms,
            &audio,
            &player.annotations,
        );
        let success = result.is_ok();
        let saved = match result {
            Ok(edit) => {
                if let Some(project) = self.projects.iter_mut().find(|project| project.id == player.project_id) {
                    project.edits.push(edit);
                }
                "编辑记录已保存（原片未修改）".to_owned()
            }
            Err(message) => message.to_owned(),
        };
        if let Some(player) = self.player.as_mut() {
            player.export_note = Some(saved);
        }
        if success {
            self.message = None;
            self.refresh_projects(cx);
        }
        cx.notify();
    }

    fn player_start_export(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        if player.exporting {
            return;
        }
        if player.duration_ms == 0 || player.trim_end_ms <= player.trim_start_ms {
            player.export_note = Some("裁剪范围无效".to_owned());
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
        let format = player.format.clone();
        let start = player.trim_start_ms;
        let end = player.trim_end_ms;
        let audio = player.audio();
        let annotations = player.annotations.clone();
        let project_id = player.project_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    host_recording::export_project(
                        &path,
                        &format,
                        start,
                        end,
                        &audio,
                        &annotations,
                        cancel,
                        progress,
                    )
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
                            format!("{}: {}", tr("已导出"), output.display())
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
        let Some(player) = self.player.as_ref() else { return };
        if player.playing {
            let position = player_position(player);
            if let Some(player) = self.player.as_mut() {
                player.position_ms = position;
                player.playing = false;
                player.play_started = None;
                player.session = None;
                player.loading = false;
            }
            cx.notify();
            return;
        }
        let position = if let Some(player) = self.player.as_mut() {
            let end = player.trim_end_ms.min(player.duration_ms).max(player.trim_start_ms);
            if player.duration_ms > 0
                && (player.position_ms < player.trim_start_ms || player.position_ms >= end)
            {
                player.position_ms = player.trim_start_ms.min(player.duration_ms);
            }
            player.playing = true;
            player.position_ms
        } else {
            return;
        };
        self.player_seek_to(position, cx);
        self.start_player_tick(w, cx);
    }

    fn player_step(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        let current = player_position(player) as i64;
        let duration = player.duration_ms as i64;
        let target = (current + delta_ms).clamp(0, duration.max(0)) as u64;
        self.player_seek_to(target, cx);
    }

    fn player_scrub_at(&mut self, x: f32, final_seek: bool, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        let Some(bounds) = player.bar_bounds.borrow().clone() else { return };
        let width = bounds.size.width.as_f32();
        if width <= 0.0 {
            return;
        }
        if !final_seek
            && player
                .last_scrub
                .is_some_and(|last| last.elapsed() < Duration::from_millis(120))
        {
            return;
        }
        let ratio = ((x - bounds.origin.x.as_f32()) / width).clamp(0.0, 1.0);
        let duration = player.duration_ms;
        if let Some(player) = self.player.as_mut() {
            player.last_scrub = Some(Instant::now());
        }
        self.player_seek_to((f64::from(ratio) * duration as f64).round() as u64, cx);
    }

    fn player_close(&mut self, cx: &mut Context<Self>) {
        self.cancel_player_export();
        self.player = None;
        self.player_tick = None;
        cx.notify();
    }

    fn play_project(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.player_open(index, false, w, cx);
    }
    fn reveal_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else { return };
        self.message = host_recording::locate_project(&project.id)
            .err()
            .map(str::to_owned);
        cx.notify();
    }
    fn remove_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else { return };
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
        let Some(project) = self.projects.get(index) else { return };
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
        let Some(project) = self.projects.get(index) else { return };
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
                if self.player.as_ref().is_some_and(|player| player.project_id == id) {
                    self.cancel_player_export();
                    self.player = None;
                    self.player_tick = None;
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
        let Some(_hit) = self.hit_label.filter(|hit| *hit == label) else {
            return row;
        };
        let row = row.bg(rgb(0xe5f1ff)).border_color(rgb(0x4184cd));
        if !self.hit_pending.get() {
            return row;
        }
        let pending = Rc::downgrade(&self.hit_pending);
        let scroll = self.scroll.clone();
        row.on_children_prepainted(move |children, w, _| {
            let Some(first) = children.first() else { return };
            let Some(flag) = pending.upgrade() else { return };
            if !flag.replace(false) {
                return;
            }
            let mut offset = scroll.offset();
            offset.y += scroll.bounds().center().y - first.center().y;
            let scroll = scroll.clone();
            let live = pending.clone();
            w.on_next_frame(move |w, _| {
                if live.upgrade().is_some() {
                    scroll.set_offset(offset);
                    w.refresh();
                }
            });
        })
    }

    fn option_control(id: &'static str, text: &'static str) -> Stateful<Div> {
        Self::option_control_owned(id, tr(text).to_owned())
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
            .h(px(30.))
            .px(px(12.))
            .rounded_md()
            .text_size(px(12.5))
            .border_1()
            .text_color(rgb(0x244362))
            .bg(rgb(0xfafcfe))
            .border_color(rgb(0xd7e1ec))
            .hover(|v| v.bg(rgb(0xe3edf7)))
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
        let stoppable = matches!(
            self.status.phase,
            host_recording::PHASE_STARTING | host_recording::PHASE_RECORDING | host_recording::PHASE_PAUSED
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
            host_recording::PHASE_ERROR => tr(host_recording::error_key(self.status.error_code)).to_owned(),
            _ if self.status.error_code != 0 => tr(host_recording::error_key(self.status.error_code)).to_owned(),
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
                self.window_task.is_none() && self.selected_window != 0
                    && self.windows.iter().any(|window| window.handle == self.selected_window && window.available())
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
        let width = (f32::from(_w.viewport_size().width) - 272.).clamp(300., 980.);
        let header = self.spot("当前状态", div().flex().items_center().flex_wrap().gap(px(10.))
            .child(div().flex_1().min_w_0()
                .child(div().text_size(px(24.)).font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(if self.player.is_some() { "录制剪辑" } else { "录屏工作台" })))
                .child(note(self.source_summary()).truncate()))
            .when(self.player.is_none() && !self.status.active() && self.settings.audio_microphone
                && self.mic_check.is_none(), |row| row.child(control("record-mic-check", "检查麦克风", false)
                    .tab_index(0).on_click(cx.listener(|this, _, _, cx| this.check_microphone(cx)))))
            .when(stoppable, |row| row.child(control("record-show-bar", "显示控制条", false)
                .tab_index(0).on_click(cx.listener(|this, _, _, cx| this.show_bar(cx)))))
            .when_some(pause_action, |row, button| row.child(button))
            .when(self.player.is_none() || self.status.active(), |row| row.child(action))
            .when(self.player.is_some(), |row| row.child(control("record-back", "返回工作台", false)
                .tab_index(0).on_click(cx.listener(|this, _, _, cx| this.player_close(cx))))));
        let status_group = (!self.status_known || self.status.phase != host_recording::PHASE_IDLE).then(|| {
            toolbar::group().gap(px(4.)).border_color(rgb(state_color))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(state_color)).child(state_text))
                .when(detail != state_text, |row| row.child(note(detail)))
                .when_some(audio_line, |row, text| row.child(note(text)))
                .when_some(audio_warning, |row, text| row.child(note(text).text_color(rgb(0xb56a00))))
        });
        let storage = self.storage_card(cx);
        let microphone_id = self.settings.audio_microphone_device_id.trim();
        let microphone_missing = !microphone_id.is_empty()
            && !self.microphones.iter().any(|device| device.id == microphone_id);
        let microphone_label = if microphone_id.is_empty() {
            tr("默认输入设备").to_owned()
        } else if let Some(device) = self.microphones.iter().find(|device| device.id == microphone_id) {
            device.name.clone()
        } else {
            tr("已选设备不可用").to_owned()
        };
        let params_group = toolbar::group().px(px(18.)).py(px(8.));
        let params_group = self
            .spot("录制参数", params_group)
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e916}"))
                    .child(general::label("帧率", "录制画面每秒帧数；录制期间更改只影响下次录制"))
                    .child(
                        Self::option_control("record-frame-rate", tr(frame_rate_key(self.settings.frame_rate)))
                            .on_click(cx.listener(|this, _, w, cx| this.choose_frame_rate(w, cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e9d9}"))
                    .child(general::label("画质", "标准、高清或极高；更高画质需要更多编码性能"))
                    .child(
                        Self::option_control("record-quality", tr(quality_key(&self.settings.quality)))
                            .on_click(cx.listener(|this, _, w, cx| this.choose_quality(w, cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e714}"))
                    .child(general::label("鼠标高亮", "录制时在鼠标指针周围绘制高亮光圈；仅影响下一次录制"))
                    .child(
                        switch("record-cursor-highlight", "鼠标高亮", self.settings.cursor_highlight)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_cursor_highlight(cx))),
                    ),
            )
            .child(
                toolbar::entry(true)
                    .child(icon("\u{e823}"))
                    .child(general::label("倒计时", "点击开始到实际录制前的准备时间；期间可以停止"))
                    .child(
                        Self::option_control("record-countdown", tr(countdown_key(self.settings.countdown)))
                            .on_click(cx.listener(|this, _, w, cx| this.choose_countdown(w, cx))),
                    ),
            );

        let audio_group = self.spot("声音", toolbar::group())
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e8d6}"))
                    .child(general::label("系统声音", "通过 WASAPI 回环录制默认播放设备；可单独使用或与麦克风混合，失败时保留可用音轨"))
                    .child(
                        switch("record-system-audio", "系统声音", self.settings.audio_system)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_system(cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e8d6}"))
                    .child(general::label("系统音量", "系统声音增益；100% 为原始音量"))
                    .child(
                        Self::option_control(
                            "record-system-gain",
                            tr(gain_key(self.settings.audio_system_gain)),
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.choose_gain(false, w, cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风", "默认关闭。仅在开始录制或点击「检查麦克风」时采集声音。"))
                    .child(
                        switch("record-microphone", "麦克风", self.settings.audio_microphone)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_microphone(cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e720}"))
                    .child(general::label(
                        "麦克风设备",
                        if microphone_missing {
                            "已选设备不可用；请重新选择麦克风设备，录制时若设备仍不可用将保留其余音轨"
                        } else {
                            "选择开始录制时采集的输入设备；默认使用系统默认输入设备"
                        },
                    ))
                    .child(
                        Self::option_control_owned("record-mic-device", microphone_label)
                            .on_click(cx.listener(|this, _, w, cx| this.choose_microphone(w, cx))),
                    ),
            )
            .child(
                toolbar::entry(true)
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风音量", "麦克风增益；100% 为原始音量"))
                    .child(
                        Self::option_control(
                            "record-mic-gain",
                            tr(gain_key(self.settings.audio_microphone_gain)),
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.choose_gain(true, w, cx))),
                    ),
            );

        let recovery_section = if !self.status.active() && self.pending_recovery > 0 {
            let text = platform_win::tr_format!(
                "发现 {n} 个中断录制素材，可恢复为新的 WebM 文件；恢复过程不会覆盖原素材。",
                "Found {n} interrupted recording material(s) that can be recovered into new WebM files without overwriting the source.",
                "發現 {n} 個中斷錄製素材，可恢復為新的 WebM 檔案；恢復過程不會覆蓋原素材。",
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
                                        control("record-recover", if self.recovering { "正在恢复录制，请稍候" } else { "恢复中断录制" }, !self.recovering)
                                            .tab_index(0)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.recover_recordings(cx)
                                            })),
                                    ),
                                ),
                        ),
                    ),
            )
        } else {
            None
        };
        let player_section = if let Some(player) = self.player.as_ref() {
            let position = player_position(player);
            let duration = player.duration_ms.max(1);
            let fraction = (position as f32 / duration as f32).clamp(0.0, 1.0);
            let trim_start_fraction =
                (player.trim_start_ms as f32 / duration as f32).clamp(0.0, 1.0);
            let trim_end_fraction =
                (player.trim_end_ms as f32 / duration as f32).clamp(0.0, 1.0);
            let trim_fraction = (trim_end_fraction - trim_start_fraction).max(0.0);
            let canvas_bounds = player.bar_bounds.clone();
            let play_label = if player.playing { "暂停" } else { "播放" };
            let active_annotation = player
                .annotations
                .iter()
                .find(|annotation| position >= annotation.start_ms && position < annotation.end_ms)
                .map(|annotation| annotation.text.clone());
            let has_tracks = !player.system_track.is_empty() || !player.microphone_track.is_empty();
            let has_system_track = !player.system_track.is_empty();
            let has_microphone_track = !player.microphone_track.is_empty();
            let mute_label = if player.mute { "取消静音" } else { "静音音轨" };
            let volume_label = tr(volume_key(player.volume));
            let format_label = export_format_label(&player.format);
            let system_mute_label = if player.system_mute { "取消静音" } else { "静音音轨" };
            let microphone_mute_label = if player.microphone_mute { "取消静音" } else { "静音音轨" };
            let system_volume_label = tr(volume_key(player.system_volume));
            let microphone_volume_label = tr(volume_key(player.microphone_volume));
            let idle_busy = player.idle_busy;
            let idle_note = player.idle_note.clone();
            let annotation_list = if player.annotations.is_empty() {
                None
            } else {
                let mut list = div().flex().flex_col().gap(px(4.));
                for (index, annotation) in player.annotations.iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .truncate()
                                    .child(format!(
                                        "{} – {} · {}",
                                        duration_ms_text(annotation.start_ms),
                                        duration_ms_text(annotation.end_ms),
                                        annotation.text
                                    )),
                            )
                            .child(
                                control(("record-annotation-remove", index), "删除标注", false)
                                    .tab_index(0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.player_remove_annotation(index, cx)
                                    })),
                            ),
                    );
                }
                Some(list)
            };
            let idle_list = if player.idle_suggestions.is_empty() {
                None
            } else {
                let mut list = div().flex().flex_col().gap(px(4.));
                for (index, segment) in player.idle_suggestions.iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .child(format!(
                                        "{} {} – {} ({})",
                                        tr("空闲"),
                                        duration_ms_text(segment.start_ms),
                                        duration_ms_text(segment.end_ms),
                                        duration_ms_text(
                                            segment.end_ms.saturating_sub(segment.start_ms)
                                        )
                                    )),
                            )
                            .child(
                                control(("record-idle-start", index), "设为裁剪起点（跳过空闲）", false)
                                    .tab_index(0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.player_use_idle_edge(index, true, cx)
                                    })),
                            )
                            .child(
                                control(("record-idle-end", index), "设为裁剪终点（跳过空闲）", false)
                                    .tab_index(0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.player_use_idle_edge(index, false, cx)
                                    })),
                            ),
                    );
                }
                Some(list)
            };
            let frame = if let Some(image) = player.image.as_ref() {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui::img(image.clone())
                            .max_w_full()
                            .max_h(px(360.))
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    .into_any_element()
            } else if player.loading {
                div()
                    .h(px(180.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(note("正在加载画面…"))
                    .into_any_element()
            } else {
                div()
                    .h(px(180.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(note("无画面"))
                    .into_any_element()
            };
            let progress = div()
                .relative()
                .w_full()
                .h(px(18.))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                        if let Some(player) = this.player.as_mut() {
                            player.seeking = true;
                        }
                        this.player_scrub_at(event.position.x.as_f32(), true, cx);
                    }),
                )
                .on_mouse_move(cx.listener(
                    |this, event: &gpui::MouseMoveEvent, _, cx| {
                        if event.dragging()
                            && this.player.as_ref().is_some_and(|player| player.seeking)
                        {
                            this.player_scrub_at(event.position.x.as_f32(), false, cx);
                        }
                    },
                ))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                        if let Some(player) = this.player.as_mut() {
                            player.seeking = false;
                        }
                        this.player_scrub_at(event.position.x.as_f32(), true, cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                        if let Some(player) = this.player.as_mut() {
                            player.seeking = false;
                        }
                        this.player_scrub_at(event.position.x.as_f32(), true, cx);
                    }),
                )
                .child(
                    gpui::canvas(
                        move |bounds, _, _| {
                            *canvas_bounds.borrow_mut() = Some(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.))
                        .h(px(6.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(0xd8e4f2)),
                )
                .child(
                    div()
                        .absolute()
                        .left(gpui::relative(trim_start_fraction))
                        .top(px(4.))
                        .h(px(10.))
                        .w(gpui::relative(trim_fraction))
                        .bg(rgb(0x155fb0).alpha(0.18)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.))
                        .h(px(6.))
                        .w(gpui::relative(fraction))
                        .rounded_full()
                        .bg(rgb(0x155fb0)),
                )
                .child(
                    div()
                        .absolute()
                        .left(gpui::relative(fraction))
                        .top(px(3.))
                        .ml(px(-6.))
                        .size(px(12.))
                        .rounded_full()
                        .bg(rgb(0x155fb0)),
                );
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().flex().items_center().flex_wrap().gap(px(10.))
                        .child(toolbar::heading("画面预览"))
                        .child(note(if player.has_audio { "预览和导出使用当前音轨设置。" } else { "无声" }).flex_1())
                        .child(control("play-source", "播放原片", false).tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(player) = this.player.as_mut() {
                                    player.position_ms = player_position(player);
                                    player.session = None;
                                    player.playing = false;
                                    player.play_started = None;
                                    player.loading = false;
                                    player.error = highlighter_host::local_search::open_path(&player.path)
                                        .err().map(str::to_owned);
                                    cx.notify();
                                }
                            }))))
                    .child(
                        self.spot(
                            "内置播放器",
                            toolbar::group()
                                .px(px(18.))
                                .py(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(13.))
                                                .truncate()
                                                .child(player.name.clone()),
                                        )
                                        .child(note(format!(
                                            "{} / {}",
                                            duration_ms_text(position),
                                            duration_ms_text(player.duration_ms)
                                        ))),
                                )
                                .child(frame)
                                .when_some(active_annotation, |panel, text| {
                                    panel.child(
                                        div()
                                            .px(px(10.))
                                            .py(px(6.))
                                            .rounded_md()
                                            .bg(rgb(0xeaf4ff))
                                            .border_1()
                                            .border_color(rgb(0x78aee0))
                                            .text_size(px(13.))
                                            .text_color(rgb(0x155fb0))
                                            .child(text),
                                    )
                                })
                                .child(progress)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div().flex_1().min_w_0().child(note(format!(
                                                "{} {} – {} ({})",
                                                tr("裁剪范围"),
                                                duration_ms_text(player.trim_start_ms),
                                                duration_ms_text(player.trim_end_ms),
                                                duration_ms_text(
                                                    player
                                                        .trim_end_ms
                                                        .saturating_sub(player.trim_start_ms)
                                                )
                                            ))),
                                        )
                                        .child(
                                            control("record-edit-trim-start", "设起点为当前位置", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_set_trim(true, cx)
                                                })),
                                        )
                                        .child(
                                            control("record-edit-trim-end", "设终点为当前位置", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_set_trim(false, cx)
                                                })),
                                        )
                                        .child(
                                            control("record-edit-preview-trim", "预览裁剪", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, w, cx| {
                                                    this.player_preview_trim(w, cx)
                                                })),
                                        ),
                                )
                                .when(has_system_track, |panel| {
                                    panel.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(note("系统音轨"))
                                            .child(
                                                control("record-edit-system-mute", system_mute_label, false)
                                                    .tab_index(0)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.player_toggle_system_mute(cx)
                                                    })),
                                            )
                                            .child(
                                                control("record-edit-system-volume", system_volume_label, false)
                                                    .tab_index(0)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.player_cycle_system_volume(cx)
                                                    })),
                                            ),
                                    )
                                })
                                .when(has_microphone_track, |panel| {
                                    panel.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(note("麦克风音轨"))
                                            .child(
                                                control(
                                                    "record-edit-microphone-mute",
                                                    microphone_mute_label,
                                                    false,
                                                )
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_toggle_microphone_mute(cx)
                                                })),
                                            )
                                            .child(
                                                control(
                                                    "record-edit-microphone-volume",
                                                    microphone_volume_label,
                                                    false,
                                                )
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_cycle_microphone_volume(cx)
                                                })),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .when(!has_tracks, |row| {
                                            row.child(
                                                control("record-edit-mute", mute_label, false)
                                                    .tab_index(0)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.player_toggle_mute(cx)
                                                    })),
                                            )
                                            .child(
                                                control("record-edit-volume", volume_label, false)
                                                    .tab_index(0)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.player_cycle_volume(cx)
                                                    })),
                                            )
                                        })
                                        .child(
                                            control("record-edit-format", format_label, false)
                                            .tab_index(0)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.player_cycle_format(cx)
                                            })),
                                        )
                                        .child(
                                            control("record-edit-save", "保存编辑记录", true)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_save_edit(cx)
                                                })),
                                        )
                                        .child(div().flex_1())
                                        .child(if player.exporting {
                                            control("record-export-cancel", "取消导出", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_cancel_export(cx)
                                                }))
                                        } else {
                                            control("record-export", "导出", true)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_start_export(cx)
                                                }))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .rounded_md()
                                                .bg(rgb(0xffffff))
                                                .border_1()
                                                .border_color(rgb(0xd7e1ec))
                                                .overflow_hidden()
                                                .child(player.annotation_input.clone()),
                                        )
                                        .child(
                                            control("record-annotation-add", "添加标注", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, w, cx| {
                                                    this.player_add_annotation(w, cx)
                                                })),
                                        ),
                                )
                                .when_some(annotation_list, |panel, list| panel.child(list))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(note("空闲片段建议：分析画面中静止的片段，可用来跳过停顿并缩小裁剪范围。"))
                                        .child(div().flex_1())
                                        .child(if idle_busy {
                                            control("record-idle-analyze", "分析空闲片段", false)
                                                .opacity(0.6)
                                        } else {
                                            control("record-idle-analyze", "分析空闲片段", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_analyze_idle(cx)
                                                }))
                                        }),
                                )
                                .when(idle_busy, |panel| {
                                    panel.child(note("正在分析空闲片段…"))
                                })
                                .when_some(idle_note, |panel, message| {
                                    panel.child(note(platform_win::locale::tr_error(&message)))
                                })
                                .when_some(idle_list, |panel, list| panel.child(list))
                                .when(player.exporting, |panel| {
                                    let permille = player
                                        .export_progress
                                        .as_ref()
                                        .map(|progress| progress.load(Ordering::Relaxed))
                                        .unwrap_or(0);
                                    panel.child(note(format!(
                                        "{} {}%",
                                        tr("导出中"),
                                        (permille / 10).min(100)
                                    )))
                                })
                                .when_some(player.export_note.clone(), |panel, message| {
                                    panel.child(note(platform_win::locale::tr_error(&message)))
                                })
                                .child(note("播放器快捷键：空格 播放/暂停 · ←/→ 后退/前进 5 秒 · Esc 关闭播放器。仅响应上述允许动作，不采集输入内容。"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            control("record-player-play", play_label, true)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, w, cx| {
                                                    this.player_toggle(w, cx)
                                                })),
                                        )
                                        .child(
                                            control("record-player-back", "后退 5 秒", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_step(-5000, cx)
                                                })),
                                        )
                                        .child(
                                            control("record-player-forward", "前进 5 秒", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_step(5000, cx)
                                                })),
                                        )
                                        .child(div().flex_1())
                                        .child(
                                            control("record-player-close", "关闭播放器", false)
                                                .tab_index(0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.player_close(cx)
                                                })),
                                        ),
                                )
                                .when_some(player.error.clone(), |panel, error| {
                                    panel.child(note(platform_win::locale::tr_error(&error)).text_color(rgb(0xb42318)))
                                }),
                        ),
                    ),
            )
        } else {
            None
        };
        let page = div()
            .id("recording-workbench")
            .flex()
            .flex_col()
            .gap(px(10.))
            .track_focus(&self.focus)
            .child(header)
            .when(self.probe_task.is_some(), |page| page.child(note("正在读取录制信息…")))
            .when_some(status_group, |page, section| page.child(section))
            .when_some(self.message.clone(), |page, message| {
                page.child(note(platform_win::locale::tr_error(&message)).text_color(rgb(0xb42318)))
            })
            .when_some(self.recovery_message.clone(), |page, message| {
                page.child(note(platform_win::locale::tr_error(&message)).text_color(rgb(0x2e7d51)))
            });
        if let Some(player) = player_section {
            return page.child(player);
        }
        page.when(!self.status.active() && self.settings.audio_system, |page| {
                page.child(note(if self.mode == "window" {
                    "系统声音还会录入其他应用的声音。"
                } else { "系统声音录制 Windows 混音，可能包含选区外的声音。" }))
            })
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
