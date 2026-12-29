use super::*;
use gpui::{FontWeight, LineCap, PathBuilder, PathStyle, Pixels, StrokeOptions, point};
use platform_win::battery::{Batch, Device, Issue, Kind, Level, READERS};
use std::f32::consts::{PI, TAU};
use std::ops::Range;
use std::time::{Duration, Instant};

const CACHE_TIME: Duration = Duration::from_secs(15);
const READ_BUDGET: Duration = Duration::from_millis(1200);
const DISPLAY_LIMIT: Duration = Duration::from_millis(1500);

mod readings;
#[cfg(all(test, todo_view_tests))]
mod fixture;
use readings::{Reading, Readings, State};

pub(super) struct Page {
    readings: Readings,
    order: Vec<(Kind, String)>,
    timeout: Option<gpui::Task<()>>,
    expiry: Option<gpui::Task<()>>,
    refresh: FocusHandle,
}

impl Page {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            readings: Default::default(),
            order: Vec::new(),
            timeout: None,
            expiry: None,
            refresh: cx.focus_handle().tab_index(0).tab_stop(true),
        }
    }

    pub(super) fn show(&mut self, cx: &mut Context<Self>) {
        self.readings.show();
        self.request(false, cx);
        cx.notify();
    }

    pub(super) fn leave(&mut self) {
        self.readings.visible = false;
        // Existing calls may finish into the cache. No driver is restarted,
        // and neither progress nor timeouts invalidate an off-screen page.
    }

    fn request(&mut self, force: bool, cx: &mut Context<Self>) {
        let started = Instant::now();
        if !self.readings.start(started, force) {
            return;
        }
        for (index, reader) in READERS.into_iter().enumerate() {
            if !self.readings.current(index, started) {
                continue;
            }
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
                        if page
                            .readings
                            .progress(index, started, devices, Instant::now())
                        {
                            cx.notify();
                        }
                    });
                }
                let batch = task.await;
                let _ = this.update(cx, |page, cx| {
                    if page.readings.finish(index, started, batch, Instant::now()) {
                        cx.notify();
                    }
                    if !page.readings.reading {
                        page.timeout = None;
                    }
                });
            })
            .detach();
        }
        let limit = cx.background_executor().timer(DISPLAY_LIMIT);
        self.timeout = Some(cx.spawn(async move |this, cx| {
            limit.await;
            let _ = this.update(cx, |page, cx| {
                if page.readings.timeout(started) {
                    cx.notify();
                }
            });
        }));
        // Only age the visible caption. This one-shot never reads the hardware.
        let expiry = cx.background_executor().timer(CACHE_TIME);
        self.expiry = Some(cx.spawn(async move |this, cx| {
            expiry.await;
            let _ = this.update(cx, |page, cx| {
                if page.readings.visible {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
}

// Readers complete out of order. Only reorder the already-merged presentation,
// never the source batches or their priority. Identically labelled siblings
// each keep one slot, and a disconnected device leaves no placeholder.
fn keep_card_positions(order: &mut Vec<(Kind, String)>, rows: &mut [Reading<'_>]) {
    let mut placed = 0;
    for (kind, name) in order.iter() {
        if let Some(relative) = rows[placed..].iter().position(|r| {
            r.device.kind == *kind && r.device.name == *name
        }) {
            rows[placed..=placed + relative].rotate_right(1);
            placed += 1;
        }
    }
    if placed != order.len() {
        order.clear();
        placed = 0;
    }
    order.extend(rows[placed..].iter().map(|r| (r.device.kind, r.device.name.clone())));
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

fn level_text(level: Level, state: State) -> String {
    match level {
        Level::Percent(n) => format!("{n}%"),
        Level::Estimated(n) => format!("≈{n}%"),
        Level::Bars(n, total) => format!("{n}/{total}"),
        Level::Unknown if state == State::Reading => tr("读取中…").to_owned(),
        Level::Unknown => tr("未上报").to_owned(),
    }
}

fn meter(level: Level, state: State, compact: bool) -> Div {
    let previous = state == State::Previous && !matches!(level, Level::Unknown);
    let value = level_text(level, state);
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
    } else if previous {
        if compact { 13. } else { 15. }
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
        .flex_col()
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
                .line_height(px(font_size + 2.))
                .child(value),
        )
        .when(previous, |d| {
            d.child(
                note("上次读数")
                    .text_size(px(10.))
                    .line_height(px(12.))
                    .whitespace_nowrap(),
            )
        })
}

fn card(index: usize, reading: Reading<'_>, compact: bool) -> Div {
    let device = reading.device;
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
        .tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Tooltip(name.clone().into())).into());
    let card = div();
    #[cfg(all(test, todo_view_tests))]
    let card = card.debug_selector(|| format!("battery-card-{}", device.name));
    card.flex_none()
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
        .child(meter(device.level, reading.state, compact))
        // A second line and the timestamp may arrive after the first batch.
        .child(div().w_full().h(px(36.)).flex().items_center().child(caption))
        .child(div().h(px(16.)).when_some(reading.success, |v,(sample,[hh,mm,ss])| {
            v.child(note(format!("{hh:02}:{mm:02}:{ss:02}"))
                .id(("battery-clock", index))
                .text_size(px(11.))
                .line_height(px(16.))
                .tooltip(move |_,cx| {
                    let seconds = sample.elapsed().as_secs();
                    cx.new(|_| crate::panel_chrome::Tooltip(platform_win::tr_format!(
                        "上次成功读取距今 {seconds} 秒", "Last successful reading {seconds} s ago", "上次成功讀取距今 {seconds} 秒"
                    ).into())).into()
                }))
        }))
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
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reading = self.readings.reading;
        let compact = general::compact();
        let mut messages = Vec::new();
        let mut devices = self.readings.rows(Instant::now());
        keep_card_positions(&mut self.order, &mut devices);
        for issue in self.readings.issues() {
            let message = match issue {
                Issue::Incomplete => "部分外设未响应，请稍后刷新。",
                Issue::ReaderUnavailable => "扩展读取器不可用，部分外设可能无法显示。",
                Issue::MicDriver => {
                    "已识别 DJI 麦克风接收器。读取电量需要为状态接口（MI_06）启用 WinUSB 驱动。"
                }
                Issue::MicUnavailable => "暂时读不到 DJI 麦克风电量，请检查接收器连接后刷新。",
                Issue::NoTransmitters => "DJI 接收器未连接发射器。",
            };
            if !messages.contains(&message) {
                messages.push(message);
            }
        }
        let refresh = action_button(
            "battery-refresh",
            tr(if reading { "读取中…" } else { "刷新" }).into(),
            false,
            !reading,
        )
        .w(px(92.))
        .when(!reading, |v| {
            v.track_focus(&self.refresh)
                .on_click(cx.listener(|this, _, _, cx| this.request(true, cx)))
        });
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(page_heading(tr("设备电量"), window_frame::breakpoint_width(w).into()))
            .child(refresh);
        let mut page = div().flex().flex_col().w_full().gap(px(10.)).child(header);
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
                            .map(|(i, reading)| card(i, reading, compact)),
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
