use super::*;
use gpui::FontWeight;
use platform_win::battery::{Batch, Device, Issue, Kind, Level, READERS};
use std::time::{Duration, Instant};

const CACHE_TIME: Duration = Duration::from_secs(15);
const READ_BUDGET: Duration = Duration::from_millis(1200);
const DISPLAY_LIMIT: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Source {
    last: Batch,
    // A slow driver can outlive the display deadline. Never queue another
    // read for this source until the previous call actually returns.
    pending: Option<Instant>,
}

pub(super) struct Page {
    sources: [Source; READERS.len()],
    last_request: Option<Instant>,
    timeout: Option<gpui::Task<()>>,
    refresh: FocusHandle,
}

impl Page {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            sources: Default::default(),
            last_request: None,
            timeout: None,
            refresh: cx.focus_handle().tab_index(0).tab_stop(true),
        }
    }

    pub(super) fn show(&mut self, cx: &mut Context<Self>) {
        if self.last_request.is_none_or(|t| t.elapsed() >= CACHE_TIME) {
            self.request(cx);
        }
    }

    fn request(&mut self, cx: &mut Context<Self>) {
        if self.timeout.is_some() {
            return;
        }
        let started = Instant::now();
        self.last_request = Some(started);
        for (index, reader) in READERS.into_iter().enumerate() {
            if self.sources[index].pending.is_some() {
                continue;
            }
            self.sources[index].pending = Some(started);
            let task = cx.background_spawn(async move { reader(started + READ_BUDGET) });
            cx.spawn(async move |this, cx| {
                let batch = task.await;
                let _ = this.update(cx, |page, cx| {
                    page.sources[index].pending = None;
                    if page.last_request != Some(started) || page.timeout.is_none() {
                        return;
                    }
                    page.sources[index].last = batch;
                    if !page.sources.iter().any(|s| s.pending == Some(started)) {
                        page.timeout = None;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        let limit = cx.background_executor().timer(DISPLAY_LIMIT);
        self.timeout = Some(cx.spawn(async move |this, cx| {
            limit.await;
            let _ = this.update(cx, |page, cx| {
                if page.last_request != Some(started) {
                    return;
                }
                // Do not show a previous session's level as a current reading.
                for source in &mut page.sources {
                    if source.pending == Some(started) {
                        source.last = Batch {
                            devices: vec![],
                            issue: Some(Issue::Incomplete),
                        };
                    }
                }
                page.timeout = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn label(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Mouse => ("鼠标", "\u{e962}"),
        Kind::Keyboard => ("键盘", "\u{e765}"),
        Kind::Headphones => ("耳机", "\u{e7f6}"),
        Kind::Speaker => ("音箱", "\u{e7f5}"),
        Kind::Gamepad => ("游戏手柄", "\u{e7fc}"),
        Kind::Microphone => ("麦克风", "\u{e720}"),
        Kind::Other => ("蓝牙外设", "\u{e702}"),
    }
}

fn meter(level: Level) -> Div {
    let track = rgb(0xe0e6ee);
    let fill = rgb(match level {
        Level::Percent(0..=10) | Level::Bars(1) => 0xb42318,
        Level::Percent(11..=20) | Level::Bars(2) => 0xc17e21,
        _ => 0x36865e,
    });
    let bar = div().w_full().h(px(5.)).rounded_full();
    match level {
        Level::Bars(remaining) => bar.flex().gap(px(3.)).children((0..7).map(|i| {
            div()
                .flex_1()
                .h_full()
                .rounded_full()
                .bg(if i < remaining { fill } else { track })
        })),
        Level::Percent(percent) => bar.bg(track).when(percent > 0, |bar| {
            bar.child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(fill)
                    .w(gpui::relative(f32::from(percent) / 100.)),
            )
        }),
        Level::Unknown => bar,
    }
}

struct FullName(String);
impl Render for FullName {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p_2()
            .max_w(px(360.))
            .rounded_md()
            .shadow_sm()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x152d47))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

fn card(index: usize, device: &Device) -> Div {
    let (kind, glyph) = label(device.kind);
    let name = device.name.clone();
    let value = match device.level {
        Level::Percent(n) => format!("{n}%"),
        Level::Bars(n) => format!("{n}/7"),
        Level::Unknown => tr("未上报").to_owned(),
    };
    let unknown = matches!(device.level, Level::Unknown);
    let low = matches!(device.level, Level::Percent(0..=10) | Level::Bars(1));
    let compact = general::compact();
    let caption = div()
        .id(("battery-name", index))
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(14.))
        .child(name.clone())
        .tooltip(move |_, cx| cx.new(|_| FullName(name.clone())).into());
    div()
        .min_w_0()
        .p(px(if compact { 12. } else { 16. }))
        .border_1()
        .border_color(rgb(0xe0e6ee))
        .rounded(general::radius())
        .bg(rgb(0xffffff))
        .flex()
        .flex_col()
        .gap(px(if compact { 10. } else { 15. }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(if compact { 33. } else { 40. }))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(0xe3edf9))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph).text_size(px(19.)).text_color(rgb(0x244362))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(caption)
                        .child(note(kind)),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(if unknown {
                            12.
                        } else if compact {
                            19.
                        } else {
                            22.
                        }))
                        .text_color(rgb(if unknown {
                            0x637486
                        } else if low {
                            0xb42318
                        } else {
                            0x152d47
                        }))
                        .child(value),
                ),
        )
        .child(meter(device.level))
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reading = self.timeout.is_some();
        let width = f32::from(w.viewport_size().width) - 272.;
        let columns = ((width / 310.) as u16).clamp(1, 3);
        let mut messages = Vec::new();
        let mut devices: Vec<&Device> = Vec::new();
        for source in &self.sources {
            devices.extend(&source.last.devices);
            if source.pending == self.last_request && reading {
                continue;
            }
            if let Some(issue) = source.last.issue {
                let message = match issue {
                    Issue::Incomplete => "部分外设未响应，请稍后刷新。",
                    Issue::MicDriver => "DJI 麦克风接收器的电量接口未启用 WinUSB，暂时无法读取。",
                    Issue::MicUnavailable => "暂时读不到 DJI 麦克风电量，请检查接收器连接后刷新。",
                    Issue::NoTransmitters => "DJI 接收器未连接发射器。",
                };
                if !messages.contains(&message) {
                    messages.push(message);
                }
            }
        }
        let refresh = control(
            "battery-refresh",
            if reading { "读取中…" } else { "刷新" },
            false,
        )
        .track_focus(&self.refresh)
        .focus_visible(|v| v.border_color(rgb(0x155fb0)))
        .when(reading, |v| v.opacity(0.65))
        .when(!reading, |v| {
            v.on_click(cx.listener(|this, _, _, cx| this.request(cx)))
        });
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("设备电量")),
            )
            .child(refresh);
        let mut page = div().flex().flex_col().w_full().gap(px(14.)).child(header);
        if !devices.is_empty() {
            page = page.child(
                div()
                    .grid()
                    .grid_cols(columns)
                    .w_full()
                    .gap(px(12.))
                    .children(
                        devices
                            .into_iter()
                            .enumerate()
                            .map(|(i, device)| card(i, device)),
                    ),
            );
        } else if !reading && messages.is_empty() {
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .py(px(54.))
                    .gap(px(12.))
                    .child(icon("\u{e772}").text_size(px(32.)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("未发现可读取电量的外设")),
                    )
                    .child(note("请唤醒外设，确认蓝牙或接收器已连接后刷新。")),
            );
        }
        page.children(messages.into_iter().map(note))
    }
}
