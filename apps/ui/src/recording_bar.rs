//! Compact floating recording control bar shown by the resident host during a
//! session. It sends only bar-channel commands and never steals HOME_WINDOW.
use super::*;
use crate::palette::Palette;
use gpui::{
    Bounds, Context, Div, FocusHandle, Role, Stateful, Window, WindowBounds, WindowOptions, div,
    point, prelude::*, px, size,
};
use highlighter_host::{
    home::{RECORD_STATUS, RECORD_STOP, RECORD_TOGGLE_PAUSE},
    recording as host_recording,
};
use platform_win::locale::tr;
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

pub(super) fn launch() {
    gpui_platform::application().run(move |cx: &mut App| {
        let Some(display) = home::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds();
        let width = px(460.).min(area.size.width);
        let height = px(56.).min(area.size.height);
        let x = area.origin.x + ((area.size.width - width) / 2.).max(px(0.));
        let y = area.origin.y + px(14.);
        let bounds = Bounds::new(point(x, y), size(width, height));
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                focus: false,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: window_frame::custom_titlebar("Highlighter · 录屏控制"),
                ..Default::default()
            },
            |w, cx| cx.new(|cx| Bar::new(w, cx)),
        );
        cx.spawn(async move |cx| {
            if opening.await.is_err() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

struct Bar {
    owner: usize,
    palette: Palette,
    phase: u8,
    elapsed_secs: u32,
    error_code: u8,
    known: bool,
    missing: u32,
    idle_ticks: u32,
    focus: FocusHandle,
    poll_task: Option<gpui::Task<()>>,
}

fn format_time(seconds: u32) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

impl Bar {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        window_frame::install(w, cx, Some("Highlighter · 录屏控制"));
        let palette = Palette::load(w);
        if let Some(hwnd) = home::handle(w) {
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let style = (style | WS_EX_TOOLWINDOW as isize | WS_EX_NOACTIVATE as isize)
                    & !(WS_EX_APPWINDOW as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                );
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }
        }
        let owner = home::handle(w).map_or(0, |hwnd| hwnd as usize);
        let mut bar = Self {
            owner,
            palette,
            phase: host_recording::PHASE_STARTING,
            elapsed_secs: 0,
            error_code: 0,
            known: false,
            missing: 0,
            idle_ticks: 0,
            focus: cx.focus_handle(),
            poll_task: None,
        };
        bar.poll(cx);
        bar.start_poll(cx);
        bar
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let packed = host_recording::request_bar(self.owner as HWND, RECORD_STATUS);
        if packed == 0 {
            self.known = false;
            self.missing += 1;
            cx.notify();
            return self.missing >= 12;
        }
        self.missing = 0;
        let (phase, elapsed_secs, error_code) = host_recording::unpack(packed);
        self.phase = phase;
        self.elapsed_secs = elapsed_secs;
        self.error_code = error_code;
        self.known = true;
        if matches!(phase, host_recording::PHASE_IDLE | host_recording::PHASE_ERROR) {
            self.idle_ticks += 1;
        } else {
            self.idle_ticks = 0;
        }
        cx.notify();
        self.idle_ticks >= 6
    }

    fn start_poll(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let quit = this
                .update(cx, |this, cx| {
                    let quit = this.poll(cx);
                    if quit {
                        cx.quit();
                    }
                    quit
                })
                .unwrap_or(true);
            if quit {
                break;
            }
        });
        self.poll_task = Some(task);
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.phase,
            host_recording::PHASE_RECORDING | host_recording::PHASE_PAUSED
        ) {
            return;
        }
        let answer = host_recording::request_bar(self.owner as HWND, RECORD_TOGGLE_PAUSE);
        if answer != 0 {
            let (phase, elapsed_secs, error_code) = host_recording::unpack(answer);
            self.phase = phase;
            self.elapsed_secs = elapsed_secs;
            self.error_code = error_code;
            self.known = true;
            self.idle_ticks = 0;
        }
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.active() {
            return;
        }
        let answer = host_recording::request_bar(self.owner as HWND, RECORD_STOP);
        if answer != 0 {
            self.phase = host_recording::PHASE_STOPPING;
            self.known = true;
        }
        cx.notify();
    }

    fn active(&self) -> bool {
        matches!(
            self.phase,
            host_recording::PHASE_STARTING
                | host_recording::PHASE_RECORDING
                | host_recording::PHASE_PAUSED
                | host_recording::PHASE_STOPPING
        )
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        enabled: bool,
    ) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(tr(label))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .h(px(32.))
            .px(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if primary { p.primary } else { p.line })
            .bg(if primary { p.primary } else { p.surface })
            .text_color(if primary { p.on_primary } else { p.text })
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|button| button.bg(if primary { p.primary } else { p.hover }))
                    .focus_visible(|button| button.border_color(p.accent))
            })
            .when(!enabled, |button| button.opacity(0.45).cursor_default())
            .child(tr(label))
    }

    fn render_content(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (state_label, state_color) = match self.phase {
            host_recording::PHASE_STARTING => (tr("准备中"), p.accent),
            host_recording::PHASE_RECORDING => (tr("录制中"), p.positive),
            host_recording::PHASE_PAUSED => (tr("已暂停"), p.primary),
            host_recording::PHASE_STOPPING => (tr("正在停止"), p.muted),
            host_recording::PHASE_ERROR => (tr("录制失败"), p.danger),
            _ if !self.known => (tr("未录制"), p.muted),
            _ => (tr("未录制"), p.muted),
        };
        let active = self.active();
        let can_pause = matches!(
            self.phase,
            host_recording::PHASE_RECORDING | host_recording::PHASE_PAUSED
        );
        let paused = self.phase == host_recording::PHASE_PAUSED;
        let stopping = self.phase == host_recording::PHASE_STOPPING;
        let mut row = window_frame::title_region()
            .size_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .rounded(p.radius)
            .border_1()
            .border_color(p.line)
            .bg(p.surface)
            .text_color(p.text)
            .font_family("Microsoft YaHei UI")
            .child(
                div()
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .bg(if active { p.danger } else { p.muted }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(state_color)
                    .child(state_label),
            )
            .child(
                div()
                    .flex_none()
                    .font_family("Cascadia Mono")
                    .text_size(px(16.))
                    .text_color(p.text)
                    .child(format_time(self.elapsed_secs)),
            )
            .child(div().flex_1());
        if self.phase == host_recording::PHASE_ERROR {
            row = row.child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(11.))
                    .text_color(p.danger)
                    .child(tr(host_recording::error_key(self.error_code))),
            );
        }
        if can_pause {
            let label = if paused { "继续录制" } else { "暂停录制" };
            row = row.child(
                self.button(
                    if paused { "record-bar-resume" } else { "record-bar-pause" },
                    label,
                    paused,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            );
        }
        row = row.child(
            self.button("record-bar-stop", "停止录制", false, active && !stopping)
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
        );
        row
    }
}

impl Render for Bar {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .id("recording-bar")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.background)
            .p(px(2.))
            .track_focus(&self.focus)
            .child(self.render_content(cx))
    }
}
