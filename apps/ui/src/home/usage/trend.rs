//! Shared presentation for daily, hourly and monthly usage buckets.
//! The row key is a local date, an ISO local hour or a year-month.
use super::*;
use platform_win::locale::pick;
use gpui::{FontWeight, Rgba, relative};

const HEIGHT: f32 = 140.;
const LABEL_WIDTH: f32 = 52.;

// Only the guide and bubble move. Hit targets, date and figures always refer
// to the actual pointer/keyboard selection, even during a quick reversal.
impl TrendGuide {
    fn sample(self, now: Instant) -> (f32, f32) {
        let t = (now.duration_since(self.at).as_secs_f32() / 0.115).min(1.);
        let remain = (1. - t).powi(3);
        (self.to.0 + (self.from.0 - self.to.0) * remain,
         self.to.1 + (self.from.1 - self.to.1) * remain)
    }
}

fn primary() -> Rgba {
    if general::is_dark() { gpui::rgb(0x95c7ff) } else { accent() }
}

fn series() -> [Rgba; 3] {
    if general::is_dark() {
        [primary(), gpui::rgb(0x507fb8), gpui::rgb(0x52cbb9)]
    } else {
        [primary(), gpui::rgb(0x9bc3f3), gpui::rgb(0x178e81)]
    }
}

fn token_parts(t: &Totals) -> [u64; 3] {
    [t.input_tokens.saturating_add(t.cache_creation_input_tokens), t.cached_input_tokens, t.output_tokens]
}

const PART_NAMES: [&str; 3] = [
    "config.usage.trend.input", "config.usage.trend.cache", "config.usage.trend.output",
];

fn date_tick(key: &str) -> String {
    if let Some((_, time)) = key.split_once('T') {
        time.to_owned()
    } else if key.len() == 10 {
        key.get(5..).unwrap_or(key).replace('-', "/")
    } else {
        key.to_owned()
    }
}

fn date_label(key: &str) -> String {
    if let Some(day) = husage::time::parse_day(key) {
        let prefix = pick("周", "", "週");
        format!("{key}  {prefix}{}", weekday_label((day + 3).rem_euclid(7) as usize))
    } else {
        key.replace('T', " ")
    }
}

fn cost_status(row: &DailyRow) -> CostState {
    cost_state(&row.totals, row.cost_cny, row.unpriced_models)
}

// Up to three evenly spaced grid lines, with whole units for counts. Prices can be
// much smaller than one cent, and active time is measured in seconds.
fn grid_step(max: f64, metric: TrendMetric) -> f64 {
    let lower = if metric == TrendMetric::Cost { 0.000001 } else { 1. };
    let step = (max / 3.).max(lower);
    if metric == TrendMetric::Active {
        for seconds in [1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 900., 1800.,
                        3600., 7200., 10800., 14400., 21600., 28800., 43200., 86400.] {
            if seconds >= step { return seconds; }
        }
        return (step / 86400.).ceil() * 86400.;
    }
    let base = 10_f64.powf(step.log10().floor());
    let unit = [1., 1.5, 2., 2.5, 3., 4., 5., 6., 7.5, 8., 10.].into_iter()
        .find(|&m| base * m >= step).unwrap_or(10.) * base;
    if metric == TrendMetric::Cost { unit } else { unit.ceil() }
}

fn grid_label(value: f64, metric: TrendMetric) -> String {
    match metric {
        _ if value == 0. => "0".into(),
        TrendMetric::Cost if value < 1000. => cost_amount(value),
        TrendMetric::Cost => format!("¥{}", compact(value.round() as u64)),
        TrendMetric::Active if value >= 3600. => format!("{}h", value / 3600.),
        TrendMetric::Active if value >= 60. => format!("{}m", value / 60.),
        TrendMetric::Active => format!("{value}s"),
        _ => compact(value.round() as u64),
    }
}

fn tick_indices(n: usize, width: f32, peak: Option<usize>) -> Vec<usize> {
    if n <= 1 { return vec![0]; }
    let target = match n { 2..=7 => n, 8..=31 => 6, _ => 5 };
    let count = target.min((width / 58.) as usize).max(2);
    let mut ticks: Vec<_> = (0..count)
        .map(|i| (i * (n - 1) + (count - 1) / 2) / (count - 1)).collect();
    // Keep endpoints, but prefer showing the peak over a nearby interior tick.
    if let Some(peak) = peak
        && !ticks.contains(&peak)
        && let Some(i) = (1..count - 1).min_by_key(|i| ticks[*i].abs_diff(peak))
        && ticks[i - 1] < peak && peak < ticks[i + 1]
        && (peak - ticks[i - 1]).min(ticks[i + 1] - peak) as f32 * width / n as f32 >= LABEL_WIDTH
    {
        ticks[i] = peak;
    }
    ticks
}

impl Usage {
    pub(super) fn trend_card(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let rows = self.daily.as_ref().map(|d| d.rows.as_slice()).unwrap_or_default();
        // The daily query emits local calendar days in ascending order.
        let start = rows.len().saturating_sub(TREND_PAGE_DAYS);
        let metrics = self.hit_wrap(&["趋势指标"], self.trend_metrics(false, cx));
        let wide = Self::content_width(w) >= px(pick(632., 745., 682.));
        let more = div().id("usage-trend-expand").role(Role::Button)
            .aria_label(u("config.usage.trend.expand"))
            .track_focus(&self.expand_focus)
            .flex().items_center().gap(px(4.)).rounded(px(6.)).px(px(6.)).h(px(28.))
            .text_size(px(12.)).text_color(primary()).cursor_pointer()
            .hover(|d| d.bg(rgb(0xe8f1fb))).focus(|d| d.bg(rgb(0xe0ecfa)))
            .child(pick("查看详情", "View details", "查看詳情")).child("↗")
            .on_click(cx.listener(|this, _, w, cx| this.open_modal(w, cx)));
        let mut header = div().flex().items_center().justify_between().gap(px(6.))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                .child(u("config.usage.dashboard.daily-trend")));
        let mut root = card().p(px(15.)).flex().flex_col().gap(px(8.));
        if wide {
            root = root.child(header.child(metrics).child(more));
        } else {
            header = header.child(more);
            root = root.child(header).child(metrics);
        }
        root.child(self.animated_plot(&rows[start..], false, start != 0, w, cx))
    }

    pub(super) fn animated_plot(
        &self, rows: &[DailyRow], detail: bool, truncated: bool, w: &Window, cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let start = rows.first().map_or("", |r| r.day.as_str());
        let end = rows.last().map_or("", |r| r.day.as_str());
        let id = format!("plot-{detail}-{start}-{end}-{}-{}", self.trend_metric.label(), self.include_cache);
        enter(self.trend_plot(rows, detail, truncated, w, cx), id, Effect::Chart)
    }

    pub(super) fn trend_metrics(&self, detail: bool, cx: &mut Context<Self>) -> Div {
        let mut metrics = div().flex().flex_wrap().items_center().min_w_0().gap(px(2.))
            .p(px(3.)).rounded(px(9.)).bg(rgb(0xf1f5fa));
        for (i, metric) in TrendMetric::ALL.into_iter().enumerate() {
            let id = if detail { "usage-detail-metric" } else { "usage-trend-metric" };
            let active = self.trend_metric == metric;
            let text = u(metric.label());
            let button = div().id((id, i)).role(Role::Button).aria_label(text.clone())
                .aria_toggled(if active { Toggled::True } else { Toggled::False })
                .tab_index(0).flex().items_center().justify_center().px(px(7.)).h(px(26.))
                .rounded(general::edge(6.)).cursor_pointer().text_size(px(12.)).text_color(muted())
                .border_1().border_color(gpui::transparent_black())
                .font_weight(FontWeight::MEDIUM)
                .when(active, |d| d.bg(rgb(0xffffff)).text_color(primary()).shadow_sm())
                .hover(|d| d.bg(rgb(0xe8f1fb)).text_color(primary())).focus_visible(|d| d.border_color(ink()))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trend_metric = metric;
                    this.trend_cursor = None;
                    this.trend_hover = None;
                    cx.notify();
                }));
            metrics = metrics.child(button);
        }
        metrics
    }

    fn trend_metric_value(&self, row: &DailyRow) -> f64 {
        match self.trend_metric {
            TrendMetric::Token => display_tokens(&row.totals, self.include_cache) as f64,
            TrendMetric::Output => row.totals.output_tokens as f64,
            TrendMetric::Records => row.totals.conversation_count as f64,
            TrendMetric::Sessions => row.sessions as f64,
            TrendMetric::Cost => row.cost_cny.unwrap_or(0.),
            TrendMetric::Active => row.active_seconds,
        }
    }

    fn value_label(&self, row: &DailyRow, brief: bool) -> String {
        let number = |v| if brief { compact(v) } else { full(v) };
        match self.trend_metric {
            TrendMetric::Token => format!("{} Token", number(display_tokens(&row.totals, self.include_cache))),
            TrendMetric::Output => format!("{} {}", number(row.totals.output_tokens), u(TrendMetric::Output.label())),
            TrendMetric::Records => format!("{} {}", number(row.totals.conversation_count), pick("条", "records", "筆")),
            TrendMetric::Sessions => format!("{} {}", number(row.sessions), pick("个会话", "sessions", "個工作階段")),
            TrendMetric::Cost if brief && cost_status(row) == CostState::Partial =>
                format!("{}+", cost_amount(row.cost_cny.unwrap_or(0.))),
            TrendMetric::Cost => cost_text(&row.totals, row.cost_cny, row.unpriced_models),
            TrendMetric::Active if row.active_seconds > 0. && row.active_seconds < 60. =>
                format!("{} {}", row.active_seconds.ceil(), pick("秒", "s", "秒")),
            TrendMetric::Active if !brief =>
                format!("{} {} {}", duration_text(row.active_seconds),
                    row.active_seconds as u64 % 60, pick("秒", "s", "秒")),
            TrendMetric::Active => duration_text(row.active_seconds),
        }
    }

    fn trend_summary(&self, peak: Option<&DailyRow>, partial: bool, narrow: bool) -> Div {
        let is_cost = self.trend_metric == TrendMetric::Cost;
        let mut info = div().flex().justify_between().items_center().gap(px(4.)).min_h(px(22.))
            .when(narrow, |d| d.flex_col().items_start().min_h(px(40.)))
            .text_size(px(11.5)).text_color(muted());
        if let Some(row) = peak {
            let label = if is_cost && partial {
                pick("已计价峰值", "Peak priced amount", "已計價峰值")
            } else {
                pick("峰值", "Peak", "峰值")
            };
            info = info.child(div().flex().items_center().gap(px(7.)).child(label)
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(ink())
                    .child(self.value_label(row, true)))
                .child(date_tick(&row.day)));
        } else if is_cost && !partial {
            info = info.child(u("config.usage.cost.zero"));
        } else if is_cost {
            info = info.child(pick("部分数据未计价", "Some usage is unpriced", "部分資料未計價"));
        }
        let mut legend = div().flex().flex_wrap().items_center().gap(px(9.)).text_size(px(11.));
        if is_cost {
            legend = legend.child(format!("?  {}", u("config.usage.dashboard.unpriced")))
                .child(div().text_color(rgb(0xc17e21)).child(format!("+  {}", pick("部分计价","Partial","部分計價"))))
                .child(format!("—  {}", u("config.usage.cost.zero")));
        } else if self.trend_metric == TrendMetric::Token && self.include_cache {
            for (label, color) in PART_NAMES.into_iter().zip(series()) {
                legend = legend.child(div().flex().items_center().gap(px(4.))
                    .child(div().size(px(8.)).rounded(px(2.)).bg(color)).child(u(label)));
            }
        }
        info.child(legend)
    }

    fn trend_tip(&self, row: &DailyRow, x: f32, bar_height: f32) -> Div {
        let mut tip = div().w(px(206.)).flex_none().p(px(10.)).flex().flex_col().gap(px(3.))
            .border_1().border_color(line()).rounded(px(9.)).bg(rgb(0xffffff)).shadow_lg()
            .text_size(px(11.)).text_color(muted())
            .child(date_label(&row.day))
            .child(div().text_size(px(13.)).text_color(ink()).font_weight(FontWeight::SEMIBOLD)
                .child(self.value_label(row, false)));
        if self.trend_metric == TrendMetric::Token {
            for (i, (key, value)) in PART_NAMES.into_iter().zip(token_parts(&row.totals)).enumerate() {
                let name = if i == 1 && !self.include_cache {
                    pick("缓存（未计入）", "Cache (excluded)", "快取（未計入）").to_owned()
                } else { u(key) };
                tip = tip.child(div().flex().justify_between().gap(px(5.)).child(name)
                    .child(div().text_color(ink()).child(full(value))));
            }
        }
        // An absolute, inert anchor neither changes the row height nor steals
        // mouse events from adjacent columns. The hint also works inside a modal.
        div().absolute().size(px(0.)).left(relative(x)).top(px(HEIGHT - bar_height))
            .child(gpui::deferred(gpui::anchored().anchor(gpui::Anchor::BottomCenter)
                .offset(gpui::point(px(0.), px(-8.)))
                .snap_to_window_with_margin(px(8.)).child(tip))
                .priority(if self.modal.is_some() { 10 } else { 0 }))
    }

    fn trend_plot(
        &self,
        rows: &[DailyRow],
        detail: bool,
        truncated: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut root = div().flex().flex_col().min_w_0().gap(px(7.));
        if truncated && let (Some(from), Some(to)) = (rows.first(), rows.last()) {
            let range = pick("仅显示所选区间最后 90 天", "Last 90 days of selection only", "僅顯示所選區間最後 90 天");
            root = root.child(div().text_size(px(11.)).text_color(muted())
                .child(format!("{range}   {} – {}", from.day, to.day)));
        }
        let metric = self.trend_metric;
        let width = if detail {
            (w.viewport_size().width - px(48.)).min(px(916.))
        } else {
            Self::content_width(w).min(px(1284.))
        };
        let narrow = width < px(pick(490., 665., 510.));
        let cost = metric == TrendMetric::Cost;
        let unpriced = cost && rows.iter().any(|r| cost_status(r) == CostState::Unpriced);
        let partial = cost && rows.iter().any(|r| cost_status(r) == CostState::Partial);
        let all_unknown = cost && rows.iter().all(|r|
            matches!(cost_status(r), CostState::None | CostState::Unpriced));
        if rows.is_empty() || all_unknown {
            let msg = if rows.is_empty() { u("config.usage.trend.empty") }
                else if unpriced {
                    pick("尚未计价，设置模型单价后即可查看费用趋势。",
                         "Add model prices to see the cost trend.",
                         "尚未計價，設定模型單價後即可查看費用趨勢。").to_owned()
                }
                else { u("config.usage.cost.no-activity") };
            let height = HEIGHT + if narrow { 79. } else { 61. };
            return root.child(div().h(px(height)).flex().items_center().justify_center()
                .text_size(px(12.)).text_color(muted()).child(msg));
        }

        let mut max = 0.;
        let mut peak = None;
        for (i, row) in rows.iter().enumerate() {
            let value = self.trend_metric_value(row);
            if value > max { max = value; peak = Some(i); }
        }
        let step = grid_step(max, metric);
        let divisions = if cost || max == 0. { 3 } else { (max / step).ceil().clamp(1., 3.) as usize };
        let scale = step * divisions as f64;
        let axis = if cost { 70. } else { 48. };
        let available = (f32::from(width) - axis - 56.).max(1.);
        let ticks = tick_indices(rows.len(), available, peak);
        let mut plot = div().relative().h(px(HEIGHT)).mt(px(8.)).mb(px(24.))
            .ml(px(axis)).mr(px(18.)).flex_none();
        for n in 0..=divisions {
            let gridline = div().flex_1().border_t_1().border_color(line())
                .when(n > 0, |d| d.border_dashed());
            let label = grid_label(step * n as f64, metric);
            plot = plot.child(div().absolute().left(px(-axis)).right_0()
                .bottom(px(HEIGHT * n as f32 / divisions as f32 - 8.)).h(px(16.)).flex().items_center()
                .child(div().w(px(axis)).flex_none().pr(px(7.)).flex().justify_end()
                    .text_size(px(10.5)).text_color(muted()).whitespace_nowrap().child(label))
                .child(gridline));
        }

        // Keep one keyboard stop, even at 90 days. Only the foremost chart
        // owns the focus handle; the daily chart stays visible behind details.
        let interactive = detail == self.modal.is_some();
        let last = rows.len() - 1;
        let cursor = self.trend_cursor.or(peak).unwrap_or(last).min(last);
        let focused = self.trend_focus.is_focused(w) && w.last_input_was_keyboard();
        let active = if interactive && w.is_window_active() {
            self.trend_hover.filter(|i| *i <= last).or_else(|| focused.then_some(cursor))
        } else { None };
        let mut bars = div().id(if detail { "detail-plot" } else { "daily-plot" })
            .size_full().flex().items_end();
        if let Some(i) = active {
            let width = 1. / rows.len() as f32;
            let target = ((i as f32 + 0.5) * width, (self.trend_metric_value(&rows[i]) / scale) as f32 * HEIGHT);
            let now = Instant::now();
            let mut guide = self.guide.get().unwrap_or(TrendGuide { from: target, to: target, at: now });
            if guide.to != target {
                guide = TrendGuide { from: guide.sample(now), to: target, at: now };
            }
            let (x, height) = if !cx.reduce_motion() && guide.from != target
                && now.duration_since(guide.at).as_millis() < 115 && motion::frame(w)
            {
                guide.sample(now)
            } else {
                guide.from = target;
                target
            };
            self.guide.set(Some(guide));
            plot = plot.child(div().absolute().top_0().h_full().rounded(px(5.))
                .left(relative(x - width / 2.)).w(relative(width)).bg(primary().alpha(0.09)))
                .child(self.trend_tip(&rows[i], x, height));
        } else if interactive {
            self.guide.set(None);
        }
        if interactive {
            let selected = &rows[cursor];
            let day = (selected.day.len() == 10).then(|| selected.day.clone());
            let aria = format!("{}  {}  {}", u(metric.label()), date_label(&selected.day),
                               self.value_label(selected, false));
            bars = bars.role(Role::Group).aria_label(aria).track_focus(&self.trend_focus)
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    let pos = this.trend_cursor.unwrap_or(cursor).min(last);
                    let next = match e.keystroke.key.as_str() {
                        "left" => pos.saturating_sub(1),
                        "right" => (pos + 1).min(last),
                        "home" => 0,
                        "end" => last,
                        "enter" | "space" if !e.is_held && day.is_some() => {
                            cx.stop_propagation();
                            if let Some(key) = &day { this.open_day(key.clone(), w, cx); }
                            return;
                        }
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.trend_cursor = Some(next);
                    this.trend_hover = None;
                    cx.notify();
                }));
        }
        for (i, row) in rows.iter().enumerate() {
            let highlight = active == Some(i);
            let height = (self.trend_metric_value(row) / scale) as f32 * HEIGHT;
            let id = if detail { "usage-detail-col" } else { "usage-trend-col" };
            let mut slot = div().id((id, i)).flex_1().min_w_0().h_full().relative()
                .flex().flex_col().items_center().justify_end();
            if interactive {
                slot = slot.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if detail != this.modal.is_some() { return; }
                    if *hovered { this.trend_hover = Some(i); }
                    else if this.trend_hover == Some(i) { this.trend_hover = None; }
                    else { return; }
                    cx.notify();
                }));
                if row.day.len() == 10 {
                    let day = row.day.clone();
                    slot = slot.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| {
                        this.open_day(day.clone(), w, cx);
                    }));
                }
            }
            let emphasized = highlight || peak == Some(i);
            slot = slot.child(self.trend_bar(row, height, emphasized, available / rows.len() as f32));
            if ticks.contains(&i) {
                slot = slot.child(div().absolute().top(px(HEIGHT + 5.))
                    .left(relative(0.5)).ml(px(-LABEL_WIDTH / 2.)).w(px(LABEL_WIDTH))
                    .flex().justify_center().whitespace_nowrap().text_size(px(10.5))
                    .text_color(if emphasized { primary() } else { muted() })
                    .when(emphasized, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(date_tick(&row.day)));
            }
            bars = bars.child(slot);
        }
        root.child(self.trend_summary(peak.map(|i| &rows[i]), unpriced || partial, narrow))
            .child(plot.child(bars))
    }

    fn trend_bar(&self, row: &DailyRow, height: f32, emphasized: bool, slot_width: f32) -> Div {
        let mut bar = div().w(relative(0.44)).max_w(px(32.)).min_w(px(1.)).flex_none();
        let mut color = if emphasized { primary() }
            else if general::is_dark() { gpui::rgb(0x5689c5) } else { gpui::rgb(0x85b8f4) };
        if self.trend_metric == TrendMetric::Cost {
            match cost_status(row) {
                CostState::None => return bar.h(px(0.)),
                CostState::Unpriced if slot_width >= 10. => {
                    return div().text_size(px(11.)).text_color(muted()).child("?");
                }
                CostState::Unpriced => return bar.h(px(3.)).rounded_full().bg(muted()),
                CostState::Zero => return bar.h(px(1.)).bg(primary()),
                CostState::Partial => {
                    color = rgb(0xc17e21);
                    if height <= 0. { return bar.h(px(1.)).bg(color); }
                }
                CostState::Priced => {}
            }
        }
        if height <= 0. { return bar.h(px(0.)); }
        let h = height.max(1.);
        let radius = px(5_f32.min(h / 2.).min(slot_width * 0.22));
        bar = bar.h(px(h));
        if self.trend_metric == TrendMetric::Token && self.include_cache {
            let parts = token_parts(&row.totals);
            let sum: f64 = parts.iter().map(|v| *v as f64).sum();
            if sum > 0. {
                let mut stack = bar.flex().flex_col();
                let mut top = true;
                for (value, fill) in parts.into_iter().zip(series()).rev() {
                    if value == 0 { continue; }
                    let segment = px(h * (value as f64 / sum) as f32);
                    stack = stack.child(div().w_full().h(segment).bg(fill)
                        .when(top, |d| d.rounded_tl(radius.min(segment)).rounded_tr(radius.min(segment))));
                    top = false;
                }
                return stack;
            }
        }
        bar.rounded_tl(radius).rounded_tr(radius).bg(color)
    }
}
