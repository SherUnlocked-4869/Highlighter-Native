//! 录屏工作台. First slice coordinates the resident host recorder: selected
//! display, frame-rate/quality/countdown preferences, start/stop and status.
use super::*;
use highlighter_host::{
    home::{
        RECORD_RECOVER, RECORD_SHOW_BAR, RECORD_START, RECORD_START_WINDOW, RECORD_STATUS,
        RECORD_STOP,
    },
    home::RECORD_TOGGLE_PAUSE,
    recording as host_recording,
    settings::recording::{
        self as recording_settings, RecordingSettings, COUNTDOWNS, FRAME_RATES, GAIN_LEVELS,
        QUALITY_LEVELS, countdown_key, frame_rate_key, gain_key, quality_key,
    },
};
use std::rc::Rc;
use std::time::Duration;

pub(super) struct Page {
    owner: usize,
    scroll: gpui::ScrollHandle,
    settings: RecordingSettings,
    monitors: Vec<host_recording::MonitorInfo>,
    selected: String,
    windows: Vec<host_recording::WindowInfo>,
    selected_window: isize,
    target_window: bool,
    status: host_recording::Status,
    status_known: bool,
    last_output: Option<String>,
    recent: Vec<host_recording::RecordedFile>,
    pending_recovery: usize,
    recovery_message: Option<String>,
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
        let mut settings = RecordingSettings::load();
        let monitors = host_recording::monitors();
        let selected = if monitors.iter().any(|monitor| monitor.id == settings.last_display_id) {
            settings.last_display_id.clone()
        } else if let Some(primary) = monitors.iter().find(|monitor| monitor.primary).or_else(|| monitors.first()) {
            let id = primary.id.clone();
            settings.last_display_id = id.clone();
            let _ = settings.save();
            id
        } else {
            String::new()
        };
        let recent = host_recording::recent_recordings(&settings, 6);
        let pending_recovery = host_recording::recovery_pending(&settings);
        let _ = w;
        Self {
            owner: owner as usize,
            scroll: gpui::ScrollHandle::new(),
            settings,
            monitors,
            selected,
            windows: Vec::new(),
            selected_window: 0,
            target_window: false,
            status: idle_status(),
            status_known: false,
            last_output: recording_settings::last_output(),
            recent,
            pending_recovery,
            recovery_message: None,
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

    pub(super) fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.refresh_status(cx);
        if !self.status.active() {
            self.refresh_monitors(cx);
            if self.target_window {
                self.windows = host_recording::windows();
                if !self.windows.iter().any(|window| window.handle == self.selected_window) {
                    self.selected_window = 0;
                }
            }
            self.recent = host_recording::recent_recordings(&self.settings, 6);
            self.pending_recovery = host_recording::recovery_pending(&self.settings);
        }
        self.start_poll(w, cx);
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.poll_task = None;
        self.hit_label = None;
        self.hit_pending.set(false);
        cx.notify();
    }

    fn start_poll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.poll_task.is_some() {
            return;
        }
        let task = cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let alive = this.update_in(cx, |this, _, cx| {
                if !this.visible {
                    return;
                }
                let was_active = this.status.active();
                this.refresh_status(cx);
                if was_active && !this.status.active() && this.status_known {
                    this.last_output = recording_settings::last_output();
                    this.recent = host_recording::recent_recordings(&this.settings, 6);
                    this.pending_recovery = host_recording::recovery_pending(&this.settings);
                }
                cx.notify();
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
            "开始录制" | "停止录制" | "当前状态" => "当前状态",
            "打开保存目录" | "保存位置" | "最近保存" => "保存位置",
            "最近录制" => "最近录制",
            "帧率" | "画质" | "倒计时" | "录制参数" | "系统声音" | "系统音量" | "麦克风"
            | "麦克风音量" => "录制参数",
            "实际保留音轨" => "当前状态",
            "中断录制恢复" | "恢复中断录制" => "中断录制恢复",
            "录制目标" | "录制目标（显示器）" | "录制窗口" => "录制目标",
            _ => name,
        };
        self.hit_label = Some(target);
        self.hit_pending.set(true);
        cx.notify();
        w.refresh();
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.owner == 0 {
            self.status_known = false;
            return;
        }
        let packed = Home::request_from(self.owner as HWND, RECORD_STATUS);
        if packed == 0 {
            self.status_known = false;
            return;
        }
        self.status = host_recording::unpack(packed);
        self.status_known = true;
        if self.status.phase == host_recording::PHASE_IDLE {
            if let Some(output) = recording_settings::last_output() {
                self.last_output = Some(output);
            }
        }
        cx.notify();
    }

    fn refresh_monitors(&mut self, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
            cx.notify();
            return;
        }
        self.monitors = host_recording::monitors();
        if !self.monitors.iter().any(|monitor| monitor.id == self.selected) {
            let previous = self.selected.clone();
            let next = self
                .monitors
                .iter()
                .find(|monitor| monitor.primary)
                .or_else(|| self.monitors.first())
                .map(|monitor| monitor.id.clone())
                .unwrap_or_default();
            self.selected = next.clone();
            let mut updated = self.settings.clone();
            updated.last_display_id = next;
            if let Some(saved) = self.settings.save_changes(updated) {
                self.settings = saved;
                self.message = (!previous.is_empty() && !self.selected.is_empty())
                    .then(|| tr("显示器不可用，已选择主显示器").to_owned());
            } else {
                self.message = Some(tr("无法保存录屏设置").to_owned());
            }
        } else {
            self.message = None;
        }
        cx.notify();
    }

    fn save_settings(&mut self, next: RecordingSettings, cx: &mut Context<Self>) {
        match self.settings.save_changes(next) {
            Some(saved) => {
                self.settings = saved;
                self.message = None;
            }
            None => self.message = Some(tr("无法保存录屏设置").to_owned()),
        }
        cx.notify();
    }

    fn select_display(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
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
            self.message = Some(tr("无法保存录屏设置").to_owned());
        }
        cx.notify();
    }

    fn refresh_windows(&mut self, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
            cx.notify();
            return;
        }
        self.windows = host_recording::windows();
        if !self.windows.iter().any(|window| window.handle == self.selected_window) {
            self.selected_window = 0;
        }
        self.message = None;
        cx.notify();
    }

    fn select_target(&mut self, window: bool, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
            cx.notify();
            return;
        }
        self.target_window = window;
        if window {
            self.refresh_windows(cx);
        } else {
            self.message = None;
            cx.notify();
        }
    }

    fn select_window(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
            cx.notify();
            return;
        }
        let Some(window) = self.windows.get(index) else { return };
        self.selected_window = window.handle;
        self.target_window = true;
        self.message = None;
        cx.notify();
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
            self.message = Some(tr("已有录制正在进行").to_owned());
            cx.notify();
            return;
        }
        self.recovery_message = None;
        let command = if self.target_window {
            if self.selected_window == 0
                || !self.windows.iter().any(|window| window.handle == self.selected_window)
            {
                self.message = Some(tr("请先选择要录制的窗口").to_owned());
                cx.notify();
                return;
            }
            RECORD_START_WINDOW | ((self.selected_window as usize) << 8)
        } else {
            if self.monitors.is_empty() || self.selected.is_empty() {
                self.message = Some(tr("显示器列表暂不可用").to_owned());
                cx.notify();
                return;
            }
            let mut next = self.settings.clone();
            next.last_display_id = self.selected.clone();
            if self.settings.save_changes(next.clone()).is_none() {
                self.message = Some(tr("无法保存录屏设置").to_owned());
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
                tr("已有录制正在进行").to_owned()
            } else if self.status.phase == host_recording::PHASE_ERROR
                && self.status.error_code != 0
            {
                tr(host_recording::error_key(self.status.error_code)).to_owned()
            } else {
                tr("录制状态不可用").to_owned()
            });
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
            self.message = Some(tr("录制状态不可用").to_owned());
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
            self.message = Some(tr("录制状态不可用").to_owned());
        } else {
            self.status = host_recording::unpack(answer);
            self.status_known = true;
            self.message = None;
        }
        cx.notify();
    }

    fn recover_recordings(&mut self, cx: &mut Context<Self>) {
        if self.status.active() {
            self.message = Some(tr("正在录制，请先点击停止").to_owned());
            cx.notify();
            return;
        }
        let answer = Home::request_from(self.owner as HWND, RECORD_RECOVER);
        if answer == 0 {
            self.recovery_message = None;
            self.message = Some(tr("无法恢复中断录制（请确认未在录制且已安装 FFmpeg）").to_owned());
        } else {
            let recovered = (answer >> 8) & 0xff;
            let failed = (answer >> 16) & 0xff;
            self.message = None;
            self.recovery_message = Some(if recovered == 0 && failed == 0 {
                tr("没有待恢复的中断录制").to_owned()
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
            self.recent = host_recording::recent_recordings(&self.settings, 6);
            self.pending_recovery = host_recording::recovery_pending(&self.settings);
        }
        cx.notify();
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        if !self.status.active() {
            return;
        }
        let answer = Home::request_from(self.owner as HWND, RECORD_SHOW_BAR);
        self.message = (answer == 0).then(|| tr("录制状态不可用").to_owned());
        cx.notify();
    }

    fn open_directory(&mut self, cx: &mut Context<Self>) {
        match host_recording::open_output_dir(&self.settings) {
            Ok(()) => self.message = None,
            Err(message) => self.message = Some(tr(message).to_owned()),
        }
        cx.notify();
    }

    fn open_recorded(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(file) = self.recent.get(index) else { return };
        let path = file.path.to_string_lossy().into_owned();
        self.message = highlighter_host::local_search::open_path(&path)
            .err()
            .map(|message| tr(message).to_owned());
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
        control(id, text, false)
            .tab_index(0)
            .w(px(184.))
            .justify_between()
            .child(
                div()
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
            _ => (tr("未录制"), 0x637486),
        };
        let detail = match self.status.phase {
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
            _ => tr("未录制").to_owned(),
        };
        let timer = duration_text(self.status.elapsed_secs);
        let audio_line = self
            .status
            .audio_known
            .then(|| tr(host_recording::audio_tracks_key(self.status.audio_tracks)).to_owned());
        let audio_warning = (self.status.audio_known && self.status.audio_warning != 0)
            .then(|| tr(host_recording::audio_warning_key(self.status.audio_warning)).to_owned());
        let target_ready = if self.target_window {
            self.selected_window != 0
                && self.windows.iter().any(|window| window.handle == self.selected_window)
        } else {
            !self.monitors.is_empty() && !self.selected.is_empty()
        };
        let stop_label = if self.status.phase == host_recording::PHASE_STARTING {
            "取消录制"
        } else {
            "停止录制"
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
        } else if !target_ready {
            control("record-start", "开始录制", false)
                .w(px(92.))
                .opacity(0.55)
                .cursor_default()
        } else {
            control("record-start", "开始录制", true)
                .tab_index(0)
                .w(px(92.))
                .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx)))
        };
        let pause_action = match self.status.phase {
            host_recording::PHASE_RECORDING => Some(
                control("record-pause", "暂停录制", false)
                    .tab_index(0)
                    .w(px(92.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            ),
            host_recording::PHASE_PAUSED => Some(
                control("record-resume", "继续录制", true)
                    .tab_index(0)
                    .w(px(92.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            ),
            _ => None,
        };
        let status_group = self
            .spot("当前状态", toolbar::group().px(px(18.)).py(px(10.)))
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e714}"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .child(tr("当前状态"))
                            .child(note(detail).when(
                                self.status.phase == host_recording::PHASE_ERROR
                                    || (self.status.phase == host_recording::PHASE_PAUSED
                                        && self.status.error_code != 0),
                                |d| d.text_color(rgb(0xb42318)),
                            ))
                            .when_some(audio_line, |column, line| column.child(note(line)))
                            .when_some(audio_warning, |column, warning| {
                                column.child(note(warning).text_color(rgb(0xb42318)))
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(state_color))
                                    .child(state_text),
                            )
                            .when(
                                matches!(
                                    self.status.phase,
                                    host_recording::PHASE_RECORDING
                                        | host_recording::PHASE_PAUSED
                                        | host_recording::PHASE_STOPPING
                                ),
                                |row| row.child(note(timer.clone())),
                            )
                            .when_some(pause_action, |row, button| row.child(button))
                            .when(stoppable, |row| {
                                row.child(
                                    control("record-show-bar", "显示控制条", false)
                                        .tab_index(0)
                                        .on_click(cx.listener(|this, _, _, cx| this.show_bar(cx))),
                                )
                            })
                            .child(action),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e8da}"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr("保存位置"))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x637486))
                                    .truncate()
                                    .child(
                                        host_recording::output_dir(&self.settings)
                                            .to_string_lossy()
                                            .into_owned(),
                                    ),
                            )
                            .child(note("录制依赖 FFmpeg（优先程序目录或 tools 下的 ffmpeg.exe，其次 PATH）并校验 libvpx/libvorbis 能力；缺失或能力不足时在页面显示具体错误，不会开始捕获。当前安装包未内置编码器。")),
                    )
                    .child(
                        control("record-open-dir", "打开保存目录", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.open_directory(cx))),
                    ),
            )
            .child(
                toolbar::entry(true)
                    .child(icon("\u{e8b7}"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr("最近保存"))
                            .child(note(
                                self.last_output
                                    .clone()
                                    .unwrap_or_else(|| tr("尚无录制文件").to_owned()),
                            )),
                    ),
            );

        let mut monitor_list = div().flex().flex_col().gap(px(6.)).py(px(6.));
        if self.monitors.is_empty() {
            monitor_list = monitor_list.child(note("显示器列表暂不可用"));
        }
        for (index, monitor) in self.monitors.iter().enumerate() {
            let selected = monitor.id == self.selected;
            let mut name = platform_win::tr_format!(
                "显示器 {n}",
                "Display {n}",
                "顯示器 {n}",
                n = index + 1
            );
            if monitor.primary {
                name.push_str(" · ");
                name.push_str(tr("主显示器"));
            }
            let detail = format!("{} × {}", monitor.width, monitor.height);
            let row = div()
                .id(("recording-display", index))
                .role(Role::Button)
                .aria_label(format!("{name} · {detail}"))
                .aria_selected(selected)
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(px(38.))
                .px(px(10.))
                .rounded_md()
                .border_1()
                .border_color(if selected { rgb(0x78aee0) } else { rgb(0xd7e1ec) })
                .bg(if selected { rgb(0xeaf4ff) } else { rgb(0xfafcfe) })
                .cursor_pointer()
                .hover(|d| d.bg(rgb(0xf1f6fc)))
                .child(
                    div()
                        .size(px(15.))
                        .rounded_full()
                        .border_1()
                        .border_color(if selected { rgb(0x155fb0) } else { rgb(0xaebdcd) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |d| {
                            d.child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(rgb(0x155fb0)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .child(name),
                )
                .child(note(detail))
                .on_click(cx.listener(move |this, _, _, cx| this.select_display(index, cx)));
            monitor_list = monitor_list.child(row);
        }
        let mut window_list = div().flex().flex_col().gap(px(6.)).py(px(6.));
        if self.windows.is_empty() {
            window_list = window_list.child(note("没有可录制的窗口"));
        }
        for (index, window) in self.windows.iter().enumerate() {
            let selected = window.handle == self.selected_window;
            let detail = if window.app.is_empty() {
                format!("{} × {}", window.width, window.height)
            } else {
                format!("{} · {} × {}", window.app, window.width, window.height)
            };
            let row = div()
                .id(("recording-window", index))
                .role(Role::Button)
                .aria_label(format!("{} · {detail}", window.title))
                .aria_selected(selected)
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(px(38.))
                .px(px(10.))
                .rounded_md()
                .border_1()
                .border_color(if selected { rgb(0x78aee0) } else { rgb(0xd7e1ec) })
                .bg(if selected { rgb(0xeaf4ff) } else { rgb(0xfafcfe) })
                .cursor_pointer()
                .hover(|d| d.bg(rgb(0xf1f6fc)))
                .child(
                    div()
                        .size(px(15.))
                        .rounded_full()
                        .border_1()
                        .border_color(if selected { rgb(0x155fb0) } else { rgb(0xaebdcd) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |d| {
                            d.child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(rgb(0x155fb0)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .truncate()
                        .child(window.title.clone()),
                )
                .child(note(detail))
                .on_click(cx.listener(move |this, _, _, cx| this.select_window(index, cx)));
            window_list = window_list.child(row);
        }

        let target_modes = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tr(if self.target_window { "录制窗口" } else { "录制显示器" }))
                    .child(note(if self.target_window {
                        "选择要录制的窗口。窗口移动时继续跟随；最小化会自动暂停；关闭或尺寸变化会结束并保存已录内容。"
                    } else {
                        "选择要录制的显示器。录制期间切换选项不会改变当前文件。"
                    })),
            )
            .child(
                control("recording-target-display", "录制显示器", !self.target_window)
                    .tab_index(0)
                    .aria_selected(!self.target_window)
                    .on_click(cx.listener(|this, _, _, cx| this.select_target(false, cx))),
            )
            .child(
                control("recording-target-window", "录制窗口", self.target_window)
                    .tab_index(0)
                    .aria_selected(self.target_window)
                    .on_click(cx.listener(|this, _, _, cx| this.select_target(true, cx))),
            );

        let refresh_row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div().flex_1().min_w_0().child(note(if self.target_window {
                    "只列出可见且有标题的窗口（最多 48 个）；本应用的窗口不列入。"
                } else {
                    "显示当前连接的活动显示器。"
                })),
            )
            .child(if self.target_window {
                control("recording-refresh-windows", "重新读取窗口", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_windows(cx)))
            } else {
                control("recording-refresh-monitors", "重新读取显示器", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_monitors(cx)))
            });

        let mut target_group = self
            .spot("录制目标", toolbar::group().px(px(18.)).py(px(10.)))
            .child(target_modes)
            .child(refresh_row);
        if self.target_window {
            target_group = target_group.child(window_list);
        } else {
            target_group = target_group.child(monitor_list);
        }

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
                    .child(general::label("麦克风", "默认关闭；启用后仅在开始录制时采集默认输入设备，可与系统声音混合"))
                    .child(
                        switch("record-microphone", "麦克风", self.settings.audio_microphone)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_microphone(cx))),
                    ),
            )
            .child(
                toolbar::entry(false)
                    .child(icon("\u{e720}"))
                    .child(general::label("麦克风音量", "麦克风增益；100% 为原始音量"))
                    .child(
                        Self::option_control(
                            "record-mic-gain",
                            tr(gain_key(self.settings.audio_microphone_gain)),
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.choose_gain(true, w, cx))),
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

        let notes_group = toolbar::group().px(px(18.)).py(px(12.))
            .child(tr("首批录制说明"))
            .child(note("当前可录制所选显示器、选中的可见窗口，也可从截图工具栏框选区域录制（沿用当前帧率、画质、倒计时与声音设置）。窗口录制跟随原窗口移动；窗口最小化会自动暂停，关闭、隐藏或改变尺寸会结束并保存已录内容，不会改录其他窗口。系统声音通过 WASAPI 回环录制默认播放设备，可能包含选区外应用的声音（默认开启）；麦克风默认关闭，开启后仅在开始录制时采集默认输入设备。两路声音各自增益并在合并时重采样与限幅，可单独或混合使用；权限拒绝、设备断开或合并失败时会保留可用视频并显示实际保留的音轨。录制项目、剪辑导出与音频轨道编辑暂未接入。"))
            .child(note("录制中请保持本应用运行；退出托盘宿主前会先结束并保存当前文件。录制期间更改选项只影响下一次录制。"));

        let mut recent_list = div().flex().flex_col().gap(px(5.)).py(px(6.));
        if self.recent.is_empty() {
            recent_list = recent_list.child(note("尚无录制文件"));
        }
        for (index, file) in self.recent.iter().enumerate() {
            recent_list = recent_list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(34.))
                    .px(px(10.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(0xd7e1ec))
                    .bg(rgb(0xfafcfe))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .truncate()
                            .child(file.name.clone()),
                    )
                    .child(note(size_text(file.size)))
                    .child(
                        control(("record-file-open", index), "打开", false)
                            .tab_index(0)
                            .on_click(cx.listener(move |this, _, _, cx| this.open_recorded(index, cx))),
                    ),
            );
        }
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
                                        control("record-recover", "恢复中断录制", true)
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
        let recent_group = self
            .spot("最近录制", toolbar::group().px(px(18.)).py(px(10.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr("最近录制"))
                            .child(note("最近保存的录制文件；点击打开默认播放器")),
                    ),
            )
            .child(recent_list);

        div()
            .id("recording-workbench")
            .flex()
            .flex_col()
            .gap(px(10.))
            .track_focus(&self.focus)
            .child(note("先选择显示器或窗口、帧率、画质、声音与倒计时，再开始录制。画面经 WGC 采集，本机 FFmpeg 编码 WebM；系统声音与麦克风可选，支持混音。"))
            .when_some(self.message.clone(), |page, message| {
                page.child(div().px(px(4.)).child(note(message).text_color(rgb(0xb42318))))
            })
            .when_some(self.recovery_message.clone(), |page, message| {
                page.child(div().px(px(4.)).child(note(message).text_color(rgb(0x2e7d51))))
            })
            .child(toolbar::heading("当前状态"))
            .child(status_group)
            .when_some(recovery_section, |page, section| page.child(section))
            .child(toolbar::heading("录制目标"))
            .child(target_group)
            .child(toolbar::heading("录制参数"))
            .child(params_group)
            .child(toolbar::heading("最近录制"))
            .child(recent_group)
            .child(toolbar::heading("首批录制说明"))
            .child(notes_group)
    }
}
