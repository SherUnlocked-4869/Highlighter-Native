//! Compact floating recording control bar shown by the resident host during a
//! session. It sends only bar-channel commands and never steals HOME_WINDOW.
use super::*;
use crate::palette::Palette;
use gpui::{
    Bounds, Context, Div, FocusHandle, Pixels, Role, Stateful, Window, WindowBounds, WindowOptions,
    div, point, prelude::*, px, size,
};
use highlighter_host::{
    home::{RECORD_DISCARD, RECORD_STATUS, RECORD_STOP, RECORD_TOGGLE_PAUSE},
    recording as host_recording,
};
use platform_win::locale::tr;
use std::rc::Rc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromRect,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, IsWindowVisible, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

fn parse_region() -> Option<[i32; 4]> {
    let mut args = std::env::args().skip(2);
    if args.next().as_deref() != Some("--region") {
        return None;
    }
    let value = args.next()?;
    if value.len() != 32 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut rect = [0i32; 4];
    for (index, out) in rect.iter_mut().enumerate() {
        *out = u32::from_str_radix(&value[index * 8..index * 8 + 8], 16).ok()? as i32;
    }
    Some(rect)
}

struct Placement {
    display: Rc<dyn gpui::PlatformDisplay>,
    bounds: Bounds<Pixels>,
    outside: bool,
}

fn region_placement(cx: &App, rect: [i32; 4]) -> Option<Placement> {
    let r = RECT {
        left: rect[0],
        top: rect[1],
        right: rect[2],
        bottom: rect[3],
    };
    let monitor = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
    let display = cx
        .displays()
        .into_iter()
        .find(|display| u64::from(display.id()) == monitor as u64)
        .or_else(|| home::display(cx))?;
    let area = display.visible_bounds();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let scale = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        (info.rcMonitor.right - info.rcMonitor.left) as f32
            / display.bounds().size.width.as_f32()
    } else {
        1.
    };
    let selection = Bounds::new(
        point(
            px(rect[0] as f32 / scale),
            px(rect[1] as f32 / scale),
        ),
        size(
            px((rect[2] - rect[0]) as f32 / scale),
            px((rect[3] - rect[1]) as f32 / scale),
        ),
    );
    let width = px(500.).min(area.size.width);
    let height = px(56.).min(area.size.height);
    let gap = px(10.);
    let clamp_x = |x: Pixels| {
        x.max(area.left())
            .min((area.right() - width).max(area.left()))
    };
    let clamp_y = |y: Pixels| {
        y.max(area.top())
            .min((area.bottom() - height).max(area.top()))
    };
    let candidates = [
        (clamp_x(selection.left()), selection.bottom() + gap),
        (clamp_x(selection.left()), selection.top() - height - gap),
        (selection.right() + gap, clamp_y(selection.top())),
        (selection.left() - width - gap, clamp_y(selection.top())),
    ];
    for (x, y) in candidates {
        if x >= area.left()
            && y >= area.top()
            && x + width <= area.right()
            && y + height <= area.bottom()
        {
            return Some(Placement {
                display,
                bounds: Bounds::new(point(x, y), size(width, height)),
                outside: true,
            });
        }
    }
    // The selection left no room on this display. This position is allowed
    // only if the window is really excluded from capture before it is shown.
    let x = area.origin.x + ((area.size.width - width) / 2.).max(px(0.));
    let y = area.origin.y + px(14.);
    Some(Placement {
        display,
        bounds: Bounds::new(point(x, y), size(width, height)),
        outside: false,
    })
}

fn default_placement(cx: &App) -> Option<Placement> {
    let display = home::display(cx)?;
    let area = display.visible_bounds();
    let width = px(500.).min(area.size.width);
    let height = px(56.).min(area.size.height);
    let x = area.origin.x + ((area.size.width - width) / 2.).max(px(0.));
    let y = area.origin.y + px(14.);
    Some(Placement {
        display,
        bounds: Bounds::new(point(x, y), size(width, height)),
        outside: false,
    })
}

pub(super) fn launch() {
    gpui_platform::application().run(move |cx: &mut App| {
        let placement = match parse_region() {
            Some(rect) => region_placement(cx, rect),
            None => default_placement(cx),
        };
        let Some(Placement { display, bounds, outside }) = placement else {
            cx.quit();
            return;
        };
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                focus: false,
                show: false,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: window_frame::custom_titlebar("Highlighter · 录屏控制"),
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| Bar::new(w, cx, bounds, outside)),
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
    countdown_secs: u8,
    known: bool,
    missing: u32,
    idle_ticks: u32,
    confirm_discard: bool,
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
    fn new(w: &mut Window, cx: &mut Context<Self>, bounds: Bounds<Pixels>, outside: bool) -> Self {
        window_frame::install(w, cx, Some("Highlighter · 录屏控制"));
        let palette = Palette::load(w);
        let window = home::handle(w);
        let owner = window.map_or(0, |hwnd| hwnd as usize);
        let mut shown = false;
        if let Some(hwnd) = window {
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let style = (style | WS_EX_TOOLWINDOW as isize | WS_EX_NOACTIVATE as isize)
                    & !(WS_EX_APPWINDOW as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                let scale = w.scale_factor();
                let x = (bounds.origin.x.as_f32() * scale).round() as i32;
                let y = (bounds.origin.y.as_f32() * scale).round() as i32;
                let width = (bounds.size.width.as_f32() * scale).round().max(1.) as i32;
                let height = (bounds.size.height.as_f32() * scale).round().max(1.) as i32;
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
                let excluded = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
                if outside || excluded {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE
                            | SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_SHOWWINDOW
                            | SWP_FRAMECHANGED,
                    );
                    shown = IsWindowVisible(hwnd) != 0;
                }
            }
        }
        if !shown && owner != 0 {
            host_recording::request_bar(owner as HWND, host_recording::BAR_UNSAFE);
        }
        let mut bar = Self {
            owner,
            palette,
            phase: host_recording::PHASE_STARTING,
            elapsed_secs: 0,
            error_code: 0,
            countdown_secs: 0,
            known: false,
            missing: 0,
            idle_ticks: 0,
            confirm_discard: false,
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
        let status = host_recording::unpack(packed);
        self.phase = status.phase;
        self.elapsed_secs = status.elapsed_secs;
        self.error_code = status.error_code;
        self.countdown_secs = status.countdown_secs;
        self.known = true;
        if !self.active() {
            self.confirm_discard = false;
        }
        if matches!(self.phase, host_recording::PHASE_IDLE | host_recording::PHASE_ERROR) {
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
            let status = host_recording::unpack(answer);
            self.phase = status.phase;
            self.elapsed_secs = status.elapsed_secs;
            self.error_code = status.error_code;
            self.countdown_secs = status.countdown_secs;
            self.known = true;
            self.idle_ticks = 0;
            self.confirm_discard = false;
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

    fn discard(&mut self, cx: &mut Context<Self>) {
        if !self.active() || self.phase == host_recording::PHASE_STOPPING {
            return;
        }
        if !self.confirm_discard {
            self.confirm_discard = true;
            cx.notify();
            return;
        }
        let answer = host_recording::request_bar(self.owner as HWND, RECORD_DISCARD);
        if answer != 0 {
            self.phase = host_recording::PHASE_STOPPING;
            self.known = true;
            self.confirm_discard = false;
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
            .when(
                self.phase == host_recording::PHASE_STARTING && self.countdown_secs > 0,
                |row| {
                    row.child(
                        div()
                            .flex_none()
                            .font_family("Cascadia Mono")
                            .text_size(px(20.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(p.accent)
                            .child(self.countdown_secs.to_string()),
                    )
                },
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
        let stop_label = if self.phase == host_recording::PHASE_STARTING {
            "取消录制"
        } else {
            "停止录制"
        };
        row = row.child(
            self.button("record-bar-stop", stop_label, false, active && !stopping)
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
        );
        if active && !stopping {
            let discard_label = if self.confirm_discard { "确认丢弃" } else { "丢弃录制" };
            row = row.child(
                self.button("record-bar-discard", discard_label, false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
            );
        }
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
