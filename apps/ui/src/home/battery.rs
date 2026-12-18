use super::*;
use gpui::{FontWeight, LineCap, PathBuilder, PathStyle, Pixels, StrokeOptions, point};
use platform_win::battery::{Batch, Device, Issue, Kind, Level, READERS};
use std::f32::consts::{PI, TAU};
use std::ops::Range;
use std::time::{Duration, Instant};

const CACHE_TIME: Duration = Duration::from_secs(15);
const READ_BUDGET: Duration = Duration::from_millis(1200);
const DISPLAY_LIMIT: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Source {
    last: Batch,
    partial: Vec<Device>,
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
            self.sources[index].partial.clear();
            let (tx, rx) = async_channel::bounded(8);
            let task = cx.background_spawn(async move {
                reader(started + READ_BUDGET, &|devices| {
                    // Never hold up a driver waiting for the UI. The final
                    // batch also includes any updates skipped here.
                    let _ = tx.try_send(devices.to_vec());
                })
            });
            cx.spawn(async move |this, cx| {
                while let Ok(mut devices) = rx.recv().await {
                    while let Ok(more) = rx.try_recv() {
                        devices.extend(more);
                    }
                    let _ = this.update(cx, |page, cx| {
                        if page.last_request != Some(started) || page.timeout.is_none() {
                            return;
                        }
                        let source = &mut page.sources[index];
                        source.partial.extend(devices);
                        // First visit streams immediately. On refresh, keep the
                        // previous cards together until the new batch is ready.
                        if source.last.devices.is_empty() {
                            source.partial.sort_by(|a, b| a.name.cmp(&b.name));
                            cx.notify();
                        }
                    });
                }
                let batch = task.await;
                let _ = this.update(cx, |page, cx| {
                    page.sources[index].pending = None;
                    if page.last_request != Some(started) || page.timeout.is_none() {
                        return;
                    }
                    page.sources[index].partial.clear();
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
                        source.last.devices = std::mem::take(&mut source.partial);
                        source.last.issue = Some(Issue::Incomplete);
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
        Kind::Pen => ("手写笔", "\u{ed63}"),
        Kind::Peripheral => ("外设", "\u{e772}"),
        Kind::Other => ("蓝牙外设", "\u{e702}"),
    }
}

fn paint_ring(bounds: Bounds<Pixels>, level: Level, window: &mut Window) {
    if !bounds.intersects(&window.content_mask().bounds) {
        return;
    }
    let track = rgb(0xe0e6ee);
    let fill = rgb(match level {
        Level::Percent(0..=10)
        | Level::Estimated(0..=10)
        | Level::Bars(0, _)
        | Level::Bars(1, 7..=10) => 0xb42318,
        Level::Percent(11..=20)
        | Level::Estimated(11..=20)
        | Level::Bars(1, _)
        | Level::Bars(2, 7..=10) => 0xc17e21,
        _ => 0x36865e,
    });
    let outer = bounds.size.width * 0.5;
    let stroke = px(5.);
    if !matches!(level, Level::Bars(..)) {
        let color = if matches!(level, Level::Percent(100) | Level::Estimated(100)) {
            fill
        } else {
            track
        };
        window.paint_quad(
            gpui::outline(bounds, color, Default::default())
                .corner_radii(outer)
                .border_widths(stroke),
        );
    }

    let center = bounds.center();
    let radius = outer - stroke * 0.5;
    // Start at twelve o'clock and sweep clockwise.
    let at = |angle: f32| {
        point(
            center.x + radius * angle.sin(),
            center.y - radius * angle.cos(),
        )
    };
    let mut arcs = |range: Range<u8>, step: f32, gap: Pixels, color: gpui::Rgba| {
        if range.is_empty() {
            return;
        }
        // Account for both caps so a nearly full ring still has a visible gap.
        let rounded = step > (stroke + gap) / radius;
        let inset = if rounded {
            (stroke + gap) / (radius * 2.)
        } else {
            0.
        };
        let mut path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: stroke.into(),
            line_cap: if rounded {
                LineCap::Round
            } else {
                LineCap::Butt
            },
            ..Default::default()
        }));
        for i in range {
            let start = f32::from(i) * step + inset;
            let end = f32::from(i + 1) * step - inset;
            path.move_to(at(start));
            path.arc_to(
                point(radius, radius),
                px(0.),
                end - start > PI,
                true,
                at(end),
            );
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    match level {
        Level::Percent(n @ 1..=99) | Level::Estimated(n @ 1..=99) => {
            arcs(0..1, TAU * f32::from(n) / 100., px(0.), fill)
        }
        Level::Bars(n, total) if total > 0 => {
            let step = TAU / f32::from(total);
            arcs(0..n, step, px(2.), fill);
            arcs(n..total, step, px(2.), track);
        }
        _ => {}
    }
}

fn meter(level: Level, compact: bool) -> Div {
    let value = match level {
        Level::Percent(n) => format!("{n}%"),
        Level::Estimated(n) => format!("≈{n}%"),
        Level::Bars(n, total) => format!("{n}/{total}"),
        Level::Unknown => tr("未上报").to_owned(),
    };
    let color = match level {
        Level::Percent(0..=10)
        | Level::Estimated(0..=10)
        | Level::Bars(0, _)
        | Level::Bars(1, 7..=10) => 0xb42318,
        Level::Unknown => 0x637486,
        _ => 0x152d47,
    };
    let font_size = if matches!(level, Level::Unknown) {
        platform_win::locale::pick(12., 9., 12.)
    } else if matches!(level, Level::Bars(_, 10..) | Level::Estimated(_)) {
        if compact { 14. } else { 16. }
    } else if compact {
        17.
    } else {
        19.
    };
    div()
        .relative()
        .flex_none()
        .size(px(if compact { 64. } else { 72. }))
        .mb(px(if compact { 4. } else { 6. }))
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| paint_ring(bounds, level, window),
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .whitespace_nowrap()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(font_size))
                .text_color(rgb(color))
                .child(value),
        )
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

fn card(index: usize, device: &Device, compact: bool) -> Div {
    let (kind, glyph) = label(device.kind);
    let name = device.name.clone();
    let caption = div()
        .id(("battery-name", index))
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .line_clamp(2)
        .text_ellipsis()
        .text_center()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(if compact { 12. } else { 13. }))
        .line_height(px(18.))
        .child(name.clone())
        .tooltip(move |_, cx| cx.new(|_| FullName(name.clone())).into());
    div()
        .flex_none()
        .w(px(if compact { 116. } else { 132. }))
        .max_w_full()
        .min_w_0()
        .px(px(6.))
        .py(px(if compact { 7. } else { 10. }))
        .border_1()
        .border_color(rgb(0xe0e6ee))
        .rounded(general::radius())
        .bg(rgb(0xffffff))
        .flex()
        .flex_col()
        .items_center()
        .child(meter(device.level, compact))
        .child(caption)
        .child(
            div()
                .mt_auto()
                .flex()
                .items_center()
                .gap(px(4.))
                .line_height(px(16.))
                .child(icon(glyph).text_size(px(12.)).text_color(rgb(0x637486)))
                .child(note(kind).whitespace_nowrap().text_size(px(if compact {
                    11.
                } else {
                    12.
                }))),
        )
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reading = self.timeout.is_some();
        let compact = general::compact();
        let mut messages = Vec::new();
        let mut devices: Vec<&Device> = Vec::new();
        for source in &self.sources {
            // Compare sources, never sibling slots on the same USB receiver.
            let previous = devices.len();
            let rows = if source.last.devices.is_empty() {
                &source.partial
            } else {
                &source.last.devices
            };
            for device in rows {
                if let Some(id) = device.container
                    && let Some(existing) = devices[..previous]
                        .iter_mut()
                        .find(|other| other.container == Some(id))
                {
                    if matches!(existing.level, Level::Unknown)
                        || matches!(
                            (existing.level, device.level),
                            (Level::Bars(..) | Level::Estimated(_), Level::Percent(_))
                        )
                    {
                        *existing = device;
                    }
                    continue;
                }
                devices.push(device);
            }
            if source.pending == self.last_request && reading {
                continue;
            }
            if let Some(issue) = source.last.issue {
                let message = match issue {
                    Issue::Incomplete => "部分外设未响应，请稍后刷新。",
                    Issue::ReaderUnavailable => "扩展读取器不可用，部分外设可能无法显示。",
                    Issue::MicDriver => "已识别 DJI 麦克风接收器。读取电量需要为状态接口（MI_06）启用 WinUSB 驱动。",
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
                    .flex()
                    .flex_wrap()
                    .w_full()
                    .gap(px(if compact { 6. } else { 8. }))
                    .children(
                        devices
                            .into_iter()
                            .enumerate()
                            .map(|(i, device)| card(i, device, compact)),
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
