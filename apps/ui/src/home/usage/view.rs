//! Rendering for the usage dashboard. Each method returns GPUI elements;
//! state transitions and async work stay in the parent module.
use super::*;
use super::super::general;
use super::jobs::Operation;
use super::format::{compact_tokens as compact, format_cost_amount as cost_amount, full_tokens as full, share_pct};
use super::query::{DailyRow, DetailSession, WeekdayHour};
use gpui::prelude::*;
use highlighter_host::usage::pricing::{CostState, cost_state};
use platform_win::locale::{Language, usage_text};
use std::collections::BTreeMap;

#[path = "detail.rs"]
mod detail;
#[path = "daily_scroll.rs"]
mod daily_scroll;
#[path = "heatmap.rs"]
mod heatmap;
#[path = "trend.rs"]
mod trend;

const PERIOD_TABS: [(Period, &str); 6] = [
    (Period::Today, "config.usage.tab.day"),
    (Period::Last7, "config.usage.kpi.last-7d"),
    (Period::Last30, "config.usage.kpi.last-30d"),
    (Period::Last90, "config.usage.dashboard.last-90d"),
    (Period::All, "config.usage.tab.total"),
    (Period::Custom, "config.usage.tab.custom"),
];

fn u(key: &str) -> String { usage_text(key).to_owned() }
fn uf(key: &str, args: &[(&str, String)]) -> String {
    let mut text = usage_text(key).to_owned();
    for (name, value) in args { text = text.replace(&format!("{{{name}}}"), value); }
    text
}
fn ink() -> gpui::Rgba { rgb(0x152d47) }
fn muted() -> gpui::Rgba { rgb(0x637486) }
fn faint() -> gpui::Rgba { muted() }
fn line() -> gpui::Rgba { rgb(0xe0e6ee) }
fn accent() -> gpui::Rgba { chart_accent() }
fn card() -> Div {
    div().rounded(general::radius()).border_1().border_color(line()).bg(rgb(0xffffff)).p(px(12.)).min_w_0()
}
fn chart_accent() -> gpui::Rgba {
    gpui::rgb(general::colors().link)
}
fn chart_empty() -> gpui::Rgba {
    gpui::rgb(general::colors().divider)
}
fn chart_mix(value: u32) -> gpui::Rgba {
    let base = chart_accent();
    let other = chart_empty();
    let t = (value.min(100) as f32) / 100.0;
    gpui::Rgba { r: other.r + (base.r - other.r) * t, g: other.g + (base.g - other.g) * t, b: other.b + (base.b - other.b) * t, a: 1.0 }
}
fn chart_heat_color(level: u8) -> gpui::Rgba {
    match level { 0 => chart_empty(), 1 => chart_mix(25), 2 => chart_mix(50), 3 => chart_mix(75), _ => chart_mix(100) }
}

fn usage_lang() -> format::UsageLang {
    match platform_win::locale::current() {
        Language::Simplified => format::UsageLang::ZhCn,
        Language::English => format::UsageLang::EnUs,
        Language::Traditional => format::UsageLang::ZhTw,
    }
}
fn cache_rate(totals: &Totals) -> Option<f64> {
    format::cache_hit_pct(totals.input_tokens, totals.cached_input_tokens, totals.cache_creation_input_tokens)
}
fn duration_text(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).floor() as u64;
    uf("config.usage.dashboard.duration", &[("hours", (minutes / 60).to_string()), ("minutes", (minutes % 60).to_string())])
}
fn cost_text(totals: &Totals, cost: Option<f64>, unpriced: u64) -> String {
    match cost_state(totals, cost, unpriced) {
        CostState::None => u("config.usage.cost.no-activity"),
        CostState::Unpriced => if unpriced > 0 { uf("config.usage.dashboard.unpriced-models", &[("count", unpriced.to_string())]) } else { u("config.usage.dashboard.unpriced") },
        CostState::Partial => uf("config.usage.cost.partial", &[("amount", cost.map(cost_amount).unwrap_or_default()), ("count", unpriced.to_string())]),
        CostState::Zero => u("config.usage.cost.zero"),
        CostState::Priced => cost_amount(cost.unwrap_or(0.0)),
    }
}
fn weekday_label(index: usize) -> String {
    u(match index { 0 => "config.usage.weekday.mon", 1 => "config.usage.weekday.tue", 2 => "config.usage.weekday.wed", 3 => "config.usage.weekday.thu", 4 => "config.usage.weekday.fri", 5 => "config.usage.weekday.sat", _ => "config.usage.weekday.sun" })
}
fn tab_button(id: impl Into<gpui::ElementId>, text: String, active: bool) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(text.clone()).aria_toggled(if active { Toggled::True } else { Toggled::False }).tab_index(0)
        .flex().items_center().justify_center().h(px(28.)).px(px(10.)).rounded(general::edge(6.)).border_1()
        .focus_visible(|v| v.border_color(ink()))
        .border_color(rgb(if active { 0xcdd8e5 } else { 0xffffff })).bg(rgb(if active { 0xffffff } else { 0xedf2f8 }))
        .text_size(px(12.)).text_color(if active { ink() } else { rgb(0x445972) }).font_weight(if active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL })
        .cursor_pointer().hover(move |d| d.bg(rgb(if active { 0xffffff } else { 0xe1eaf4 }))).child(text)
}
fn button(id: impl Into<gpui::ElementId>, text: String, primary: bool, enabled: bool) -> Stateful<Div> {
    action_button(id, text.into(), primary, enabled)
}

impl Usage {
    fn content_width(w: &Window) -> gpui::Pixels {
        let width = crate::window_frame::breakpoint_width(w);
        let sidebar = px(crate::home::navigation::sidebar_width(width.into()));
        (width - sidebar - px(36.)).max(px(280.))
    }

    pub(super) fn hit_wrap(&self, names: &[&str], child: Div) -> Div {
        search::mark(self.hit.as_ref(), names, child)
    }

    fn refresh_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let text = if self.scanning { u("config.usage.state.scanning-title") } else { u("config.usage.refresh") };
        button("usage-refresh", text, false, !self.scanning)
            .when(!self.scanning, |d| d.on_click(cx.listener(|this, _, w, cx| this.request_scan(w, cx))))
    }

    pub(super) fn consent_page(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut root = div().flex().flex_col().gap(px(12.)).w_full();
        root = root.child(div().flex().items_start().justify_between().gap(px(12.))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(muted()).child(u("config.usage.subtitle")))
            .child(search::mark(self.hit.as_ref(), &["刷新"], self.consent_refresh_button(cx))));
        let coverage = self.coverage_card(cx, true);
        root = root.child(self.hit_wrap(&["覆盖状态"], coverage));
        if let Some(message) = self.load_error.as_ref().or(self.message.as_ref()) {
            root = root.child(div().text_size(px(12.)).text_color(muted()).child(platform_win::locale::tr_error(message)));
        }
        let mut consent = card().p(px(20.)).flex().flex_col().gap(px(10.))
            .child(div().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.consent.title")))
            .child(div().text_size(px(13.)).text_color(muted()).child(u("config.usage.consent.body")));
        for key in ["config.usage.consent.point-readonly", "config.usage.consent.point-local", "config.usage.consent.point-optout"] {
            consent = consent.child(div().flex().gap(px(6.)).text_size(px(12.5)).text_color(muted()).child("•").child(u(key)));
        }
        consent = consent.child(div().flex().justify_end().pt(px(4.))
            .child(button("usage-enable", u("config.usage.consent.enable"), true, true).on_click(cx.listener(|this, _, w, cx| this.enable(w, cx)))));
        root.child(self.hit_wrap(&["数据来源与统计设置", "开启统计"], consent))
    }

    fn consent_refresh_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("usage-consent-refresh", u("config.usage.refresh"), false, true)
            .on_click(cx.listener(|this, _, _, cx| { this.reload_queries(cx); this.message = None; cx.notify(); }))
    }

    pub(super) fn loading_page(&mut self, w: &mut Window, cx: &mut Context<Self>, show_wait: bool) -> Div {
        let offset = (-self.scroll.offset().y).max(px(0.));
        div().w_full().flex().flex_col().gap(px(10.)).child(self.toolbar(w, cx))
            .child(div().mt(offset).flex().items_center().justify_center().min_h(px(180.)).rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xffffff))
                .when(!show_wait, |d| d.opacity(0.))
                .text_size(px(12.5)).text_color(muted()).child(u("config.usage.state.loading")))
    }

    pub(super) fn load_error_page(&mut self, cx: &mut Context<Self>) -> Div {
        let body = self.load_error.as_deref().map(platform_win::locale::tr_error).unwrap_or_else(|| u("config.usage.state.error-body"));
        div().w_full().flex().flex_col().gap(px(12.)).child(self.coverage_card(cx, false)).child(self.error_card(body.clone(), cx))
    }

    fn error_card(&self, body: String, cx: &mut Context<Self>) -> Div {
        card().p(px(28.)).flex().flex_col().items_center().gap(px(8.))
            .child(div().text_size(px(17.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.state.error-title")))
            .child(div().max_w(px(560.)).text_size(px(12.5)).text_color(muted()).child(body))
            .child(button("usage-retry", u("config.usage.state.retry"), true, true).on_click(cx.listener(|this, _, w, cx| { this.reload_queries(cx); this.request_scan(w, cx); })))
    }

    fn state_banner(&self, state: ViewState, cx: &mut Context<Self>) -> Option<Div> {
        let (title, body) = match state {
            ViewState::Scanning => ("config.usage.state.scanning-title", "config.usage.state.scanning-body"),
            ViewState::Empty => ("config.usage.state.empty-title", "config.usage.state.empty-body"),
            ViewState::Absent => ("config.usage.state.absent-title", "config.usage.state.absent-body"),
            ViewState::Unreadable => ("config.usage.state.unreadable-title", "config.usage.state.unreadable-body"),
            ViewState::Error => ("config.usage.state.error-title", "config.usage.state.error-body"),
            _ => return None,
        };
        let mut banner = div().flex().items_center().justify_between().gap(px(12.)).flex_wrap().p(px(12.))
            .rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xf6f9fd))
            .child(div().flex_1().min_w(px(220.)).flex().flex_col().gap(px(2.))
                .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u(title)))
                .child(div().text_size(px(12.)).text_color(muted()).child(u(body))));
        if state != ViewState::Scanning {
            banner = banner.child(button("usage-banner-refresh", u("config.usage.refresh"), false, !self.scanning).on_click(cx.listener(|this, _, w, cx| this.request_scan(w, cx))));
        }
        Some(banner)
    }

    fn coverage_card(&mut self, cx: &mut Context<Self>, disabled: bool) -> Div {
        let mut heading_inner = div().flex().items_center().gap(px(6.))
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.sources-settings")));
        if !disabled { heading_inner = heading_inner.child(self.last_scan_text()); }
        let mut heading = div().id("usage-coverage-toggle").role(Role::Button).flex().items_center().gap(px(6.)).child(heading_inner);
        if !disabled {
            heading = heading.tab_index(0).aria_expanded(self.sources_open).cursor_pointer()
                .border_1().border_color(gpui::transparent_black()).rounded(general::edge(6.))
                .hover(|d| d.bg(rgb(0xe3edf7))).focus_visible(|d| d.border_color(ink()))
                .child(motion::chevron(self.sources_open, muted()))
                .on_click(cx.listener(|this, _, _, cx| { this.sources_open = !this.sources_open; cx.notify(); }));
        }
        let mut inner = div().flex().flex_col().gap(px(8.)).w_full();
        let detected = self.sources.iter().filter(|s| s.detected || matches!(s.state, SourceState::Ok | SourceState::Empty)).count();
        let mut chips = div().flex().flex_wrap().items_center().gap(px(6.));
        for source in UsageSource::ALL {
            let status = self.sources.get(source as usize).cloned().unwrap_or_else(|| SourceStatus::new(SourceState::Absent));
            let state_text = if disabled { u("config.usage.coverage.not-enabled") } else {
                u(match status.state {
                    SourceState::Ok => "config.usage.coverage.state-ok", SourceState::Empty => "config.usage.coverage.state-empty",
                    SourceState::Unreadable => "config.usage.coverage.state-unreadable", SourceState::Absent => "config.usage.coverage.state-absent",
                    SourceState::Error => "config.usage.coverage.state-error",
                })
            };
            let mut chip = div().flex().items_center().gap(px(6.)).px(px(8.)).h(px(26.)).rounded(px(13.)).border_1().border_color(line()).bg(rgb(0xffffff))
                .text_size(px(11.5)).text_color(muted())
                .child(div().size(px(6.)).rounded_full().bg(if status.state == SourceState::Ok { rgb(0x36865e) } else { chart_accent() }))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).child(source.label()))
                .child(state_text);
            if !disabled && status.files > 0 {
                let mut detail = format!("· {}", uf("config.usage.coverage.files", &[("count", status.files.to_string())]));
                if let Some(bytes) = status.size_bytes {
                    detail.push_str(&format!(" · {}", uf("config.usage.coverage.source-size", &[("size", size_label(bytes))])));
                }
                chip = chip.child(div().text_color(muted()).child(detail));
            }
            chips = chips.child(chip);
        }
        inner = inner.child(div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(12.)).text_color(muted())
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).child(u("config.usage.coverage.title")))
            .when(!disabled, |d| d.child(uf("config.usage.coverage.detected", &[("detected", detected.to_string()), ("total", "3".to_owned())]))))
            .child(chips);
        if !disabled {
            for status in &self.sources {
                if let Some(error) = &status.last_error {
                    inner = inner.child(div().text_size(px(11.)).text_color(rgb(0xb42318)).child(platform_win::locale::tr_error(error)));
                }
            }
        }
        if !disabled {
            let mut meta = div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(11.5)).text_color(muted());
            if let Some(time) = self.last_scan_at && time > 0 {
                let relative = format::relative_time_lang(husage::time::now_epoch(), time, usage_lang());
                meta = meta.child(uf("config.usage.coverage.last-scan-relative", &[
                    ("time", husage::time::format_local_datetime(time, TimeZone::Local)),
                    ("relative", relative),
                ]));
            } else {
                meta = meta.child(u("config.usage.coverage.never-scanned"));
            }
            meta = meta.child(uf("config.usage.coverage.retention", &[("months", "24".to_owned())]));
            meta = meta.child(uf("config.usage.coverage.db-size", &[("size", size_label(self.db_size_bytes))]));
            meta = meta.child(uf("config.usage.coverage.timezone", &[("zone", husage::time::local_time_zone_label())]));
            if let Some(message) = &self.message && self.scanning { meta = meta.child(platform_win::locale::tr_error(message)); }
            let available = !self.scanning && !self.clearing && !self.jobs.busy();
            let clear = button("usage-clear", u("config.usage.clear"), false, available)
                .when(available, |d| d.text_color(rgb(0xac4240))
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_clear(w, cx))));
            meta = meta.child(div().flex_1()).child(search::mark(self.hit.as_ref(), &["清除数据"], clear));
            inner = inner.child(meta);
            if self.scanning {
                let (scan_text, percent) = match &self.scan_progress {
                    Some(progress) if progress.total > 0 => {
                        let label = progress.source.map(|s| s.label().to_owned()).unwrap_or_default();
                        let detail = uf("config.usage.coverage.scanning", &[("done", progress.done.to_string()), ("total", progress.total.to_string())]);
                        (if label.is_empty() { detail } else { format!("{label} · {detail}") }, (progress.done as f32 / progress.total as f32 * 100.0).clamp(0.0, 100.0))
                    }
                    _ => (u("config.usage.state.scanning-title"), 0.0),
                };
                let track = div().h(px(4.)).w_full().rounded_full().bg(chart_empty())
                    .child(motion::Progress(percent / 100.0));
                inner = inner.child(div().flex().flex_col().gap(px(3.)).w_full()
                    .child(div().text_size(px(11.5)).text_color(muted()).child(scan_text))
                    .child(track));
            }
        }
        let mut wrapper = card();
        if disabled {
            let available = !self.scanning && !self.clearing && !self.jobs.busy() && self.store.is_some() && self.loaded;
            let size = if self.loaded { uf("config.usage.coverage.db-size", &[("size", size_label(self.db_size_bytes))]) }
                else { u("config.usage.state.loading") };
            let clear = button("usage-clear", u("config.usage.clear"), false, available)
                .when(available, |d| d.text_color(rgb(0xac4240))
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_clear(w, cx))));
            inner = inner.child(div().flex().items_center().justify_between().text_size(px(12.)).text_color(muted())
                .child(size).child(search::mark(self.hit.as_ref(), &["清除数据"], clear)));
            wrapper = wrapper.child(heading).child(div().mt(px(8.)).child(inner));
        }
        else {
            let reveal = self.hit.as_ref().is_some_and(|h| h.matches(&["数据来源与统计设置", "覆盖状态", "清除数据"]));
            let rows = self.sources_open.then(|| div().mt(px(8.)).child(inner));
            wrapper = wrapper.child(heading).child(self.folded_sources.panel(rows, reveal));
        }
        wrapper
    }

    fn last_scan_text(&self) -> Div {
        let text = if let Some(time) = self.last_scan_at && time > 0 {
            uf("config.usage.coverage.last-scan", &[("time", husage::time::format_local_datetime(time, TimeZone::Local))])
        } else { String::new() };
        div().text_size(px(11.)).text_color(muted()).text_ellipsis().child(text)
    }

    fn confirm_clear(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.scanning { self.message = Some("正在扫描，请稍后再清除".into()); cx.notify(); return; }
        if self.clearing || self.jobs.busy() { return; }
        let Some(store) = self.store.clone() else { return };
        let message = u("config.usage.clear-confirm");
        let clear_label = u("config.usage.clear");
        let cancel_label = u("取消");
        let answer = w.prompt(gpui::PromptLevel::Warning, message.as_str(), None, &[clear_label.as_str(), cancel_label.as_str()], cx);
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |this, _w, cx| {
                    if this.visible && this.store.as_ref().is_some_and(|s| s.dir() == store.dir()) {
                        this.clear_all(cx);
                    }
                });
            }
        }).detach();
    }

    pub(super) fn clear_all(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return; };
        if self.clearing || self.scanning || self.jobs.busy() { return; }
        self.clearing = true;
        self.forget_page();
        self.import_preview = None;
        self.import_text = None;
        self.message = None;
        let clear = cx.background_spawn(async move { (store.clear_usage(), store) });
        cx.spawn(async move |this, cx| {
            let (result, store) = clear.await;
            let _ = this.update(cx, |this, cx| {
                this.clearing = false;
                if this.store.as_ref().is_some_and(|s| s.dir() == store.dir()) {
                    this.message = Some(match result {
                        Ok(()) => u("config.usage.clear-done"),
                        Err(error) => platform_win::tr_format!("{}：{}", "{}: {}", "{}：{}", u("config.usage.clear-failed"), platform_win::locale::tr_error(error.message())),
                    });
                }
                this.reload_queries(cx);
            });
        }).detach();
        cx.notify();
    }
}

impl Usage {
    pub(super) fn dashboard_page(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.state();
        let mut root = div().id("usage-dashboard-root").aria_label(u("config.route.usage")).flex().flex_col().gap(px(10.)).w_full().min_w_0().relative();
        let toolbar = self.toolbar(w, cx);
        root = root.child(toolbar);
        if let Some(banner) = self.state_banner(state, cx) { root = root.child(banner); }
        let details_status = self.summary.as_ref().and_then(|s| s.details.as_ref()).map(|d| d.status);
        if let Some(status) = details_status && status != husage::DetailStatus::Ready {
            let key = if status == husage::DetailStatus::Pending { "config.usage.dashboard.detail-pending" } else { "config.usage.dashboard.detail-partial" };
            root = root.child(div().text_size(px(12.)).text_color(muted()).child(u(key)));
        }
        if let Some(message) = &self.message {
            root = root.child(div().text_size(px(11.5)).text_color(muted()).child(platform_win::locale::tr_error(message)));
        }
        let mut dashboard = div().flex().flex_col().gap(px(10.)).w_full().min_w_0();
        dashboard = dashboard.child(self.kpi_grid(w, cx));
        let trend = self.trend_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["每日趋势"], trend));
        dashboard = dashboard.child(self.rankings(w, cx));
        let drilldown = self.drilldown(w, cx);
        dashboard = dashboard.child(drilldown);
        let tools = self.activity_card(w, cx, false);
        dashboard = dashboard.child(self.hit_wrap(&["工具调用"], tools));
        let daily = self.daily_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["每日明细"], daily));
        let pricing = self.pricing_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["模型单价"], pricing));
        let snapshots = self.snapshots_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["聚合快照"], snapshots));
        let sources = self.sources_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["数据来源与统计设置", "覆盖状态"], sources));
        root = root.child(dashboard).children(self.trail.exit(self.modal.is_some(), 90., rgb(0xffffff)));
        if let Some(detail) = &self.modal {
            // Give the full-window overlay no footprint in the page's scroll bounds.
            root = root.child(div().absolute().top_0().left_0().size(px(0.))
                .child(self.modal_card(detail, w, cx)));
        }
        root
    }

    fn interval_label(ms: u64) -> String {
        if ms == 0 { u("config.usage.dashboard.off") } else {
            uf("config.usage.dashboard.minutes", &[("count", (ms / 60_000).to_string())])
        }
    }

    fn toolbar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut periods = div().flex().flex_wrap().items_center().gap(px(2.)).p(px(3.)).rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xeef3f8));
        for (i, (period, key)) in PERIOD_TABS.iter().enumerate() {
            let active = self.period == *period;
            let button = tab_button(("usage-period", i), u(key), active);
            let button = if *period == Period::Custom { search::mark(self.hit.as_ref(), &["自定义区间"], button) } else { button };
            periods = periods.child(button.on_click(cx.listener(move |this, _, w, cx| this.select_period(*period, w, cx))));
        }
        let auto_label = u("config.usage.dashboard.auto");
        let auto_caption = format!("{}  {}", auto_label, Self::interval_label(self.auto_interval_ms));
        let mut right = div().flex().flex_wrap().items_center().gap(px(6.)).min_w_0();
        let transfer = self.loaded && !self.clearing && !self.jobs.busy();
        right = right.child(search::mark(self.hit.as_ref(), &["导出 CSV"], button("usage-export-csv", u("config.usage.dashboard.export-csv"), false, transfer)).when(transfer, |d| d.on_click(cx.listener(|this, _, w, cx| this.export_report(w, cx, false)))));
        right = right.child(search::mark(self.hit.as_ref(), &["导出 JSON"], button("usage-export-json", u("config.usage.dashboard.export-json"), false, transfer)).when(transfer, |d| d.on_click(cx.listener(|this, _, w, cx| this.export_report(w, cx, true)))));
        right = right.child(search::mark(self.hit.as_ref(), &["导入 JSON"], button("usage-import", u("config.usage.dashboard.import"), false, transfer)).when(transfer, |d| d.on_click(cx.listener(|this, _, w, cx| this.pick_import(w, cx)))));
        right = right.child(search::mark(self.hit.as_ref(), &["自动刷新"], self.filters.button(
            "usage-auto", auto_label, auto_caption,
            platform_win::locale::pick(146., 190., 146.), true,
            Some(self.auto_interval_ms.to_string()),
            || AUTO_INTERVALS.into_iter()
                .map(|ms| (Some(ms.to_string()), Self::interval_label(ms))).collect(),
            |this: &mut Self, key, w, cx| {
                if let Some(ms) = key.and_then(|k| k.parse::<u64>().ok())
                    && AUTO_INTERVALS.contains(&ms)
                {
                    this.set_interval(ms, w, cx);
                }
            },
            cx,
        )));
        right = right.child(search::mark(self.hit.as_ref(), &["刷新"], self.refresh_button(cx)));
        let toolbar = div().flex().items_center().justify_between().flex_wrap().gap(px(8.)).w_full().child(periods).child(right);
        let mut controls = div().flex().flex_col().gap(px(7.)).w_full().child(toolbar);
        if self.period == Period::Custom { controls = controls.child(self.custom_range_row(w, cx)); }
        controls.child(self.filter_row(cx))
            .child(div().text_size(px(10.5)).line_height(px(15.)).text_color(muted()).child(u("config.usage.dashboard.keyboard-hint")))
    }

    fn custom_range_row(&self, _w: &mut Window, cx: &mut Context<Self>) -> Div {
        let field = |label_key: &'static str, field: Entity<input::TextInput>| {
            div().flex().items_center().gap(px(6.)).child(div().text_size(px(11.)).text_color(muted()).child(u(label_key)))
                .child(div().w(px(120.)).h(px(28.)).rounded(px(6.)).border_1().border_color(line()).bg(rgb(0xffffff)).child(field))
        };
        let mut row = div().flex().flex_wrap().items_center().gap(px(8.))
            .child(field("config.usage.range.from", self.custom_from.clone()))
            .child(div().text_color(faint()).child("–"))
            .child(field("config.usage.range.to", self.custom_to.clone()))
            .child(button("usage-range-apply", u("config.usage.range.apply"), true, true).on_click(cx.listener(|this, _, w, cx| this.apply_custom(w, cx))))
            .child(button("usage-range-cancel", u("config.usage.range.reset"), false, true).on_click(cx.listener(|this, _, _, cx| this.cancel_custom(cx))));
        if let Some(key) = self.custom_error { row = row.child(div().text_size(px(11.5)).text_color(rgb(0xb42318)).child(u(key))); }
        row
    }

    fn filter_row(&mut self, cx: &mut Context<Self>) -> Div {
        let all_sources = u("config.usage.dashboard.all-agents");
        let all_models = u("config.usage.dashboard.all-models");
        let all_projects = u("config.usage.dashboard.all-projects");
        let source = self.filters.button(
            "usage-source-select", u("config.usage.filter.label"),
            self.source_filter.map(|s| s.label().to_owned()).unwrap_or_else(|| all_sources.clone()),
            platform_win::locale::pick(114., 124., 114.), true,
            self.source_filter.map(|s| s.as_str().to_owned()),
            || {
                let mut choices = vec![(None, all_sources)];
                choices.extend(UsageSource::ALL.map(|s| (Some(s.as_str().to_owned()), s.label().to_owned())));
                choices
            },
            |this: &mut Self, key, _, cx| this.set_source(key.as_deref().and_then(UsageSource::parse), cx),
            cx,
        );
        let model = self.filters.button(
            "usage-model-select", u("config.usage.dashboard.model"),
            self.model_filter.clone().unwrap_or_else(|| all_models.clone()),
            platform_win::locale::pick(100., 122., 100.), true,
            self.model_filter.clone(),
            || {
                let mut choices = vec![(None, all_models)];
                choices.extend(self.models.iter().map(|name| (Some(name.clone()), name.clone())));
                choices
            },
            |this: &mut Self, key, _, cx| this.set_model(key, cx),
            cx,
        );
        let caption = self.project_filter.as_ref().map(|id| {
            if self.project_label.is_empty() { id.clone() } else { self.project_label.clone() }
        }).unwrap_or_else(|| all_projects.clone());
        let project = self.filters.button(
            "usage-project-select", u("config.usage.dashboard.project"), caption.clone(),
            platform_win::locale::pick(100., 122., 100.),
            !self.projects.is_empty() || self.project_filter.is_some(),
            self.project_filter.clone(),
            || {
                let mut choices = vec![(None, all_projects)];
                if let Some(id) = &self.project_filter
                    && !self.projects.iter().any(|p| &p.id == id)
                {
                    choices.push((Some(id.clone()), caption));
                }
                choices.extend(self.projects.iter().map(|p| {
                    let title = if p.name.is_empty() { &p.id } else { &p.name };
                    (Some(p.id.clone()), title.clone())
                }));
                choices
            },
            |this: &mut Self, key, _, cx| {
                let selected = key.map(|id| {
                    let name = this.projects.iter().find(|p| p.id == id)
                        .map(|p| p.name.clone()).unwrap_or_default();
                    (id, name)
                });
                this.set_project(selected, cx);
            },
            cx,
        );
        div().flex().flex_wrap().items_center().gap(px(7.)).child(source).child(model).child(project)
    }
}

// Small trends use the selected query's own daily buckets. No extra scans,
// fabricated zero prices or scrolling clock for historical values.
fn spark(samples: &[DailyRow], color: gpui::Rgba, read: impl Fn(&DailyRow) -> Option<f64>) -> Option<Div> {
    let days = &samples[samples.len().saturating_sub(30)..];
    if days.len() < 2 { return None; }
    let points = days.iter().map(read).collect::<Option<Vec<_>>>()?;
    if points.iter().any(|v| !v.is_finite() || *v < 0.) { return None; }
    let peak = points.iter().copied().fold(0.0, f64::max);
    if peak <= 0. { return None; }
    Some(div().flex_none().w(px(62.)).h(px(24.)).child(
        gpui::canvas(|_, _, _| (), move |area, _, w, _| {
            let mut line = gpui::PathBuilder::stroke(px(1.6));
            for (i, v) in points.iter().enumerate() {
                let fraction = i as f32 / (points.len() - 1) as f32;
                let p = gpui::point(area.left() + area.size.width * fraction,
                    area.bottom() - px(2.) - (area.size.height - px(4.)) * (v / peak) as f32);
                if i == 0 { line.move_to(p); } else { line.line_to(p); }
            }
            if let Ok(path) = line.build() { w.paint_path(path, color); }
        }).size_full()
    ))
}

fn active_day(row: &DailyRow) -> bool { row.totals.active() }

impl Usage {
    fn kpi_grid(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let Some(summary) = self.summary.as_ref() else { return div(); };
        let details_ref = &summary.details;
        let totals = summary.totals.totals;
        let active_days = self.daily.as_ref().map(|d| d.rows.iter().filter(|r| active_day(r)).count()).unwrap_or(0);
        let active_hours: u64 = self.daily.as_ref().map(|d| d.rows.iter().map(|r| r.active_hours).sum()).unwrap_or(0);
        let width = Self::content_width(w);
        let cols: usize = if width >= px(1180.) { 6 } else if width >= px(555.) { 3 } else { 2 };
        let value_px = if width < px(419.) { 20. } else { 26. };
        let days = self.daily.as_ref().map(|d| d.rows.as_slice()).unwrap_or_default();
        let kpi = |family: usize, value: String, label: Div, detail: String, trend: Option<Div>| {
            let color = general::tool_ink(family);
            div().flex_1().min_w_0().p(px(13.)).min_h(px(108.)).flex().flex_col().gap(px(4.))
                .child(div().flex().items_center().gap(px(6.)).min_h(px(19.))
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(color))
                    .child(label))
                .child(div().flex().flex_wrap().items_center().justify_between().gap(px(4.))
                    .child(div().text_size(px(value_px)).font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(ink()).child(value)).children(trend))
                .child(div().text_size(px(12.)).text_color(muted()).line_height(px(17.)).child(detail))
        };
        let trends = width >= px(cols as f32 * 238.);
        let mut tiles: Vec<Div> = Vec::new();
        let session_value = details_ref.as_ref().map(|d| full(d.session_count)).unwrap_or_else(|| "—".into());
        let session_detail = match details_ref.as_ref() {
            Some(d) if d.session_count > 0 => uf("config.usage.dashboard.session-percentiles", &[("median", compact(d.median)), ("p90", compact(d.p90))]),
            _ => u("config.usage.dashboard.no-session-detail"),
        };
        tiles.push(kpi(0, session_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.sessions")), session_detail,
            if trends && details_ref.is_some() { spark(days, general::tool_ink(0), |r| Some(r.sessions as f64)) } else { None }));
        let token_label = u(if self.include_cache { "config.usage.dashboard.with-cache" } else { "config.usage.dashboard.without-cache" });
        let token_button = div().id("usage-kpi-token").role(Role::Button).aria_label(token_label.clone()).aria_toggled(if self.include_cache { Toggled::True } else { Toggled::False }).tab_index(0)
            .flex().items_center().gap(px(4.)).cursor_pointer().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).hover(|d| d.text_color(accent()))
            .child(token_label)
            .child(div().flex_none().w(px(21.)).h(px(12.)).p(px(2.)).rounded_full()
                .flex().items_center().when(self.include_cache, |d| d.justify_end())
                .bg(if self.include_cache { accent() } else { muted() })
                .child(div().size(px(8.)).rounded_full().bg(gpui::rgb(0xffffff))))
            .on_click(cx.listener(|this, _, _, cx| {
                this.include_cache = !this.include_cache;
                this.trend_cursor = None;
                this.trend_hover = None;
                cx.notify();
            }));
        let token_detail = uf("config.usage.dashboard.token-detail", &[
            ("input", compact(totals.input_tokens.saturating_add(totals.cache_creation_input_tokens))),
            ("output", compact(totals.output_tokens)), ("cache", compact(totals.cached_input_tokens)),
        ]);
        tiles.push(kpi(2, compact(totals.display_total(self.include_cache)), div().child(token_button), token_detail,
            if trends { spark(days, general::tool_ink(2), |r| Some(r.totals.display_total(self.include_cache) as f64)) } else { None }));
        let cost_value = summary.totals.cost_cny
            .map(|price| format::format_cost_amount_marked(price, summary.totals.unpriced_models))
            .unwrap_or_else(|| u("config.usage.dashboard.unpriced"));
        let cost_detail = if summary.totals.unpriced_models > 0 {
            uf("config.usage.dashboard.unpriced-models", &[("count", summary.totals.unpriced_models.to_string())])
        } else { u("config.usage.dashboard.price-unit") };
        tiles.push(kpi(3, cost_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.estimated-cost")), cost_detail,
            if trends { spark(days, general::tool_ink(3), |r| r.cost_cny.filter(|_| r.unpriced_models == 0)) } else { None }));
        let rate = cache_rate(&totals);
        tiles.push(kpi(1, compact(totals.cached_input_tokens), div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.cache-read")), rate.map(|r| uf("config.usage.dashboard.hit-rate", &[("rate", share_pct(r))])).unwrap_or_else(|| "—".into()),
            if trends { spark(days, general::tool_ink(1), |r| Some(r.totals.cached_input_tokens as f64)) } else { None }));
        let use_details = details_ref.as_ref().is_some_and(|d| d.session_count > 0);
        let (active_value, active_label) = if use_details { (duration_text(details_ref.as_ref().unwrap().active_seconds), u("config.usage.dashboard.estimated-active")) } else { (uf("config.usage.dashboard.hours", &[("count", full(active_hours))]), u("config.usage.dashboard.recorded-hours")) };
        tiles.push(kpi(5, active_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(active_label), uf("config.usage.kpi.active-days", &[("count", active_days.to_string())]),
            if trends { spark(days, general::tool_ink(5), |r| Some(if use_details { r.active_seconds } else { r.active_hours as f64 })) } else { None }));
        let (project_value, project_detail) = match details_ref.as_ref() {
            Some(d) => {
                let value = if self.project_filter.is_some() { if d.projects.iter().any(|p| self.project_filter.as_deref() == Some(p.id.as_str())) { "1".into() } else { "0".into() } } else { full(d.project_count) };
                let detail = if self.project_filter.is_none() { d.projects.first().map(|p| p.name.clone()).unwrap_or_else(|| u("config.usage.dashboard.project-directory")) } else { u("config.usage.dashboard.project-directory") };
                (value, detail)
            }
            None => ("—".into(), u("config.usage.dashboard.project-directory")),
        };
        tiles.push(kpi(4, project_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.project")), project_detail,
            None));
        let mut grid = card().p(px(0.)).flex().flex_col().w_full().overflow_hidden();
        let mut remaining = tiles.into_iter();
        for index in 0..(6 / cols) {
            let mut band = div().flex().items_stretch().w_full()
                .when(index > 0, |d| d.border_t_1().border_color(line()));
            for (i, tile) in remaining.by_ref().take(cols).enumerate() {
                band = band.child(tile.when(i > 0, |d| d.border_l_1().border_color(line())));
            }
            grid = grid.child(band);
        }
        grid
    }

    fn rankings(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let include_cache = self.include_cache;
        let mut project_rows: Vec<(String, String, u64, Option<f64>, u64, Totals)> = Vec::new();
        if let Some(details) = self.summary.as_ref().and_then(|s| s.details.as_ref()) {
            for p in &details.projects {
                if let Some(selected) = self.project_filter.as_deref() && selected != p.id { continue; }
                project_rows.push((p.id.clone(), p.name.clone(), p.totals.display_total(include_cache), p.cost_cny, p.unpriced_models, p.totals));
            }
        }
        project_rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        project_rows.truncate(5);
        let mut model_map: BTreeMap<String, (u64, Option<f64>, u64, Totals)> = BTreeMap::new();
        if let Some(breakdown) = &self.breakdown_scope {
            for m in &breakdown.models {
                let entry = model_map.entry(m.model.clone()).or_insert((0, None, 0, Totals::default()));
                entry.0 = entry.0.saturating_add(m.totals.display_total(include_cache));
                if let Some(cost) = m.cost_cny { entry.1 = Some(entry.1.unwrap_or(0.0) + cost); }
                entry.2 = entry.2.saturating_add(m.unpriced_models);
                entry.3.add(&m.totals);
            }
        }
        let mut model_rows: Vec<(String, u64, Option<f64>, u64, Totals)> = model_map.into_iter().map(|(name, (tokens, cost, unpriced, totals))| (name, tokens, cost, unpriced, totals)).collect();
        model_rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        model_rows.truncate(5);
        let project_denom = project_rows.first().map(|r| r.2).unwrap_or(0);
        let model_denom = model_rows.first().map(|r| r.1).unwrap_or(0);
        let mut project_list = div().flex().flex_col().gap(px(2.));
        if project_rows.is_empty() { project_list = project_list.child(div().text_size(px(11.5)).text_color(muted()).p(px(4.)).child(u("config.usage.trend.empty"))); }
        for (i, (id, name, tokens, cost, unpriced, totals)) in project_rows.into_iter().enumerate() {
            let ratio = if project_denom > 0 { (tokens as f32 / project_denom as f32).clamp(0.0, 1.0) } else { 0.0 };
            let selected = self.project_filter.as_deref() == Some(id.as_str());
            let id2 = id.clone(); let name2 = name.clone();
            let row = div().id(("usage-project-rank", i)).role(Role::Button).aria_label(name.clone()).tab_index(0).flex().items_center().gap(px(6.)).h(px(28.)).px(px(4.)).rounded(px(6.))
                .cursor_pointer().when(selected, |d| d.bg(rgb(0xe8f1fb))).hover(|d| d.bg(rgb(0xf2f7ff)))
                .child(div().flex_1().min_w_0().text_ellipsis().text_size(px(11.5)).child(name))
                .child(div().w(px(66.)).h(px(6.)).rounded_full().bg(chart_empty()).child(div().h_full().rounded_full().bg(chart_accent()).w(gpui::relative(ratio))))
                .child(div().w(px(44.)).text_right().text_size(px(11.)).text_color(muted()).child(compact(tokens)))
                .child(div().w(px(66.)).text_right().text_size(px(10.5)).text_color(muted()).text_ellipsis().child(cost_text(&totals, cost, unpriced)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_project(Some((id2.clone(), name2.clone())), cx)));
            project_list = project_list.child(row);
        }
        let mut model_list = div().flex().flex_col().gap(px(2.));
        if model_rows.is_empty() { model_list = model_list.child(div().text_size(px(11.5)).text_color(muted()).p(px(4.)).child(u("config.usage.trend.empty"))); }
        for (i, (name, tokens, cost, unpriced, totals)) in model_rows.into_iter().enumerate() {
            let ratio = if model_denom > 0 { (tokens as f32 / model_denom as f32).clamp(0.0, 1.0) } else { 0.0 };
            let selected = self.model_filter.as_deref() == Some(name.as_str());
            let name2 = name.clone();
            let row = div().id(("usage-model-rank", i)).role(Role::Button).aria_label(name.clone()).tab_index(0).flex().items_center().gap(px(6.)).h(px(28.)).px(px(4.)).rounded(px(6.))
                .cursor_pointer().when(selected, |d| d.bg(rgb(0xe8f1fb))).hover(|d| d.bg(rgb(0xf2f7ff)))
                .child(div().flex_1().min_w_0().text_ellipsis().text_size(px(11.5)).child(name))
                .child(div().w(px(66.)).h(px(6.)).rounded_full().bg(chart_empty()).child(div().h_full().rounded_full().bg(chart_accent()).w(gpui::relative(ratio))))
                .child(div().w(px(44.)).text_right().text_size(px(11.)).text_color(muted()).child(compact(tokens)))
                .child(div().w(px(66.)).text_right().text_size(px(10.5)).text_color(muted()).text_ellipsis().child(cost_text(&totals, cost, unpriced)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_model(Some(name2.clone()), cx)));
            model_list = model_list.child(row);
        }
        let head = |key: &'static str| div().flex().items_center().justify_between().gap(px(6.))
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u(key)))
            .child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.dashboard.rank-unit")));
        let project_card = card().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(head("config.usage.dashboard.project")).child(project_list);
        let model_card = card().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(head("config.usage.dashboard.model")).child(model_list);
        if Self::content_width(w) >= px(670.) { div().flex().gap(px(10.)).items_start().child(project_card).child(model_card) }
        else { div().flex().flex_col().gap(px(10.)).child(project_card).child(model_card) }
    }
}

impl Usage {
    fn drilldown(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let heat = self.heatmap_card(w, cx);
        let sessions = self.sessions_card(w, cx);
        let skills = self.activity_card(w, cx, true);
        let heat = self.hit_wrap(&["用量热力图"], heat);
        let sessions = self.hit_wrap(&["最耗会话"], sessions);
        let skills = self.hit_wrap(&["常用 Skills"], skills);
        if Self::content_width(w) >= px(670.) {
            div().flex().items_start().gap(px(10.)).w_full()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(10.)).child(heat).child(skills))
                .child(div().flex_1().min_w_0().child(sessions))
        } else {
            div().flex().flex_col().gap(px(10.)).w_full().child(heat).child(sessions).child(skills)
        }
    }

    fn heat_view_button(&self, id: impl Into<gpui::ElementId>, text: String, active: bool) -> Stateful<Div> {
        div().id(id).role(Role::Button).aria_label(text.clone()).aria_toggled(if active { Toggled::True } else { Toggled::False }).tab_index(0)
            .flex().items_center().justify_center().h(px(24.)).px(px(8.)).rounded(px(6.)).border_1()
            .border_color(rgb(if active { 0xcdd8e5 } else { 0xffffff })).bg(rgb(if active { 0xffffff } else { 0xeef3f8 }))
            .text_size(px(11.)).text_color(if active { ink() } else { muted() }).cursor_pointer().hover(|d| d.bg(rgb(0xe4edf6))).child(text)
    }

    fn heatmap_card(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let mut head = div().flex().items_center().flex_wrap().gap(px(6.)).justify_between().w_full()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.heatmap")));
        let mut views = div().flex().items_center().gap(px(3.)).p(px(2.)).rounded(px(8.)).bg(rgb(0xeef3f8));
        views = views.child(self.heat_view_button(("usage-heat-view", 0usize), u("config.usage.dashboard.hourly"), self.heat_view == HeatView::Hourly).on_click(cx.listener(|this, _, _, cx| this.set_heat_view(HeatView::Hourly, cx))));
        views = views.child(self.heat_view_button(("usage-heat-view", 1usize), u("config.usage.dashboard.yearly"), self.heat_view == HeatView::Yearly).on_click(cx.listener(|this, _, _, cx| this.set_heat_view(HeatView::Yearly, cx))));
        head = head.child(views).child(div().text_size(px(10.5)).text_color(muted()).child(u("本地时间")));
        let mut body = div().flex().flex_col().gap(px(8.)).w_full();
        if self.heat_view == HeatView::Hourly {
            let cells = self.daily.as_ref().map(|d| d.weekday_hours.clone()).unwrap_or_else(|| vec![WeekdayHour::default(); 168]);
            let max = cells.iter().map(|c| if self.include_cache { c.total } else { c.without_cache }).max().unwrap_or(0);
            let selected_cell = self.active_heat_cell(w);
            let mut grid = div().id("usage-heat-hourly").role(Role::Group)
                .aria_label(u("config.usage.dashboard.hour-grid"))
                .track_focus(&self.heat_focus).tab_index(0)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let pos = this.heat_cursor.unwrap_or(0).min(167);
                    let (weekday, hour) = (pos / 24, pos % 24);
                    let (next_weekday, next_hour) = match event.keystroke.key.as_str() {
                        "left" => (weekday, hour.saturating_sub(1)),
                        "right" => (weekday, (hour + 1).min(23)),
                        "up" => (weekday.saturating_sub(1), hour),
                        "down" => ((weekday + 1).min(6), hour),
                        "home" => (weekday, 0),
                        "end" => (weekday, 23),
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.heat_hover = None;
                    this.heat_cursor = Some(next_weekday * 24 + next_hour);
                    cx.notify();
                }))
                .flex().flex_col().gap(px(2.)).w_full();
            for weekday in 0..7 {
                let mut row = div().flex().items_center().gap(px(2.)).w_full()
                    .child(div().w(px(22.)).flex_none().text_size(px(10.5)).text_color(muted()).child(weekday_label(weekday)));
                for hour in 0..24 {
                    let index = weekday * 24 + hour;
                    let value = cells.get(index).map(|c| if self.include_cache { c.total } else { c.without_cache }).unwrap_or(0);
                    let level = format::hourly_heatmap_level(value, max);
                    let time = format!("{} {:02}:00", weekday_label(weekday), hour);
                    row = row.child(self.heat_cell(index, selected_cell, level, time, value, None, cx)
                        .flex_1().min_w(px(5.)).h(px(12.)));
                }
                grid = grid.child(row);
            }
            body = body.child(grid)
                .child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.dashboard.hour-grid")));
            let hottest = cells.iter().enumerate().max_by_key(|(_, c)| if self.include_cache { c.total } else { c.without_cache }).filter(|(_, c)| (if self.include_cache { c.total } else { c.without_cache }) > 0).map(|(i, _)| i);
            let peak_text = hottest.map(|i| uf("config.usage.dashboard.busiest", &[("slot", format!("{} {:02}:00", weekday_label(i / 24), i % 24))])).unwrap_or_else(|| u("config.usage.trend.empty"));
            let mut legend = div().flex().items_center().gap(px(3.));
            legend = legend.child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.heatmap.less")));
            for level in 0..5u8 { legend = legend.child(div().size(px(10.)).rounded(px(2.)).bg(chart_heat_color(level))); }
            legend = legend.child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.heatmap.more")));
            body = body.child(div().flex().items_center().justify_between().gap(px(8.)).child(div().text_size(px(11.)).text_color(muted()).child(peak_text)).child(legend));
        } else {
            match &self.heatmap {
                None => { body = body.child(div().text_size(px(12.)).text_color(muted()).child(u(if self.querying() { "config.usage.state.loading" } else { "config.usage.heatmap.empty" }))); }
                Some(heat) => {
                    if heat.active_days == 0 { body = body.child(div().text_size(px(12.)).text_color(muted()).child(u("config.usage.heatmap.empty"))); }
                    body = body.child(self.year_grid(heat, w, cx));
                    let mut legend = div().flex().items_center().gap(px(3.)).text_size(px(10.5)).text_color(muted());
                    legend = legend.child(uf("config.usage.heatmap.active-days", &[("count", heat.active_days.to_string())])).child("·").child(u("config.usage.heatmap.less"));
                    for level in 0..5u8 { legend = legend.child(div().size(px(10.)).rounded(px(2.)).bg(chart_heat_color(level))); }
                    legend = legend.child(u("config.usage.heatmap.more"));
                    body = body.child(legend);
                }
            }
        }
        card().flex().flex_col().gap(px(8.)).child(head).child(body)
    }

    fn session_metric(&self, row: &DetailSession) -> String {
        match self.session_sort {
            SessionSort::Token => compact(row.totals.display_total(self.include_cache)),
            SessionSort::Cost => cost_text(&row.totals, row.cost_cny, row.unpriced_models),
            SessionSort::Active => duration_text(row.active_seconds),
        }
    }

    fn sessions_card(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let needle = self.session_search.read(cx).query().trim().to_lowercase();
        let mut rows: Vec<&DetailSession> = self.summary.as_ref().and_then(|s| s.details.as_ref())
            .map(|d| d.session_ranks.iter().collect()).unwrap_or_default();
        if !needle.is_empty() {
            rows.retain(|r| [r.title.as_str(), r.id.as_str(), r.project_name.as_str()].into_iter().any(|v| v.to_lowercase().contains(&needle)) || r.models.iter().any(|m| m.to_lowercase().contains(&needle)));
        }
        let sort = self.session_sort;
        let include_cache = self.include_cache;
        rows.sort_unstable_by(|a, b| a.compare(b, sort, include_cache));
        let total = rows.len();
        let paired = Self::content_width(w) >= px(670.);
        let skills = self.summary.as_ref().and_then(|s| s.details.as_ref())
            .map_or(0, |details| details.skills.top.len());
        let collapsed = if paired && skills < 3 { 3 } else { 5 };
        let limit = if self.session_expanded { 100 } else { collapsed };
        rows.truncate(limit);
        let mut head = div().flex().items_center().flex_wrap().justify_between().gap(px(6.)).w_full()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.top-sessions")));
        let mut sorts = div().flex().items_center().gap(px(2.)).p(px(2.)).rounded(px(8.)).bg(rgb(0xeef3f8));
        for (i, sort) in SessionSort::ALL.iter().enumerate() {
            let sort = *sort;
            sorts = sorts.child(tab_button(("usage-session-sort", i), u(session_label(sort)), self.session_sort == sort).on_click(cx.listener(move |this, _, _, cx| this.set_session_sort(sort, cx))));
        }
        head = head.child(sorts);
        let mut card_ = card().flex().flex_col().gap(px(8.)).child(head)
            .child(div().h(px(30.)).rounded(px(8.)).border_1().border_color(line()).bg(rgb(0xffffff)).px(px(4.)).child(self.session_search.clone()));
        let mut list = div().flex().flex_col().gap(px(2.)).w_full();
        if rows.is_empty() { list = list.child(div().text_size(px(11.5)).text_color(muted()).p(px(4.)).child(u("config.usage.dashboard.no-session-detail"))); }
        for (i, row) in rows.iter().enumerate() {
            let title = if row.title.is_empty() { row.id.clone() } else { row.title.clone() };
            let meta = {
                let mut parts = Vec::new();
                if !row.project_name.is_empty() { parts.push(row.project_name.clone()); }
                parts.push(row.source.label().to_owned());
                parts.extend(row.models.iter().cloned());
                parts.join(" · ")
            };
            let token_detail = uf("config.usage.dashboard.token-detail", &[
                ("input", compact(row.totals.input_tokens.saturating_add(row.totals.cache_creation_input_tokens))),
                ("output", compact(row.totals.output_tokens)), ("cache", compact(row.totals.cached_input_tokens)),
            ]);
            let detail = format!("{} · {} · {}", token_detail,
                uf("config.usage.dashboard.record-count", &[("count", full(row.totals.conversation_count))]), duration_text(row.active_seconds));
            let mut item = div().id(("usage-session-row", i)).flex().flex_col().gap(px(2.)).p(px(6.)).rounded(px(6.)).hover(|d| d.bg(rgb(0xf5f9fe)))
                .child(div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                    .child(div().text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD).text_ellipsis().child(title))
                    .child(div().text_size(px(10.5)).text_color(muted()).text_ellipsis().child(meta)))
                    .child(div().text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).child(self.session_metric(row))))
                .child(div().text_size(px(10.5)).text_color(muted()).child(detail));
            if i + 1 < rows.len() { item = item.border_b_1().border_color(line()); }
            list = list.child(item);
        }
        let list = self.sessions_changed.row(list, chart_accent(), 100.);
        card_ = if self.session_expanded && paired && total > collapsed {
            card_.child(div().id("usage-session-scroll").max_h(px(350.)).overflow_y_scroll().child(list))
        } else {
            card_.child(list)
        };
        if total > collapsed {
            let key = if self.session_expanded { "config.usage.dashboard.show-less" } else { "config.usage.dashboard.sessions-more" };
            card_ = card_.child(button("usage-session-more", u(key), false, true).on_click(cx.listener(|this, _, _, cx| { this.session_expanded = !this.session_expanded; this.sessions_changed.start(cx); cx.notify(); })));
        }
        card_
    }

    fn activity_card(&mut self, w: &Window, cx: &mut Context<Self>, skills: bool) -> Div {
        let Some(summary) = self.summary.as_ref().and_then(|s| s.details.as_ref()).map(|d| if skills { d.skills.clone() } else { d.tools.clone() }) else {
            return card().text_size(px(12.)).text_color(muted()).child(u("config.usage.dashboard.no-activity-detail"));
        };
        let limit = if skills { 5 } else { 8 };
        let expanded = if skills { self.skills_expanded } else { self.tools_expanded };
        let show = if expanded { 64 } else { limit };
        let key = if skills { "config.usage.dashboard.skills" } else { "config.usage.dashboard.tools" };
        let detail = if skills { uf("config.usage.dashboard.skill-count", &[("calls", full(summary.calls)), ("count", full(summary.count))]) }
            else { uf("config.usage.dashboard.tool-count", &[("calls", full(summary.calls)), ("count", full(summary.sessions))]) };
        let head = div().flex().items_center().justify_between().gap(px(6.))
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u(key)))
            .child(div().text_size(px(10.5)).text_color(muted()).child(detail));
        let mut list = div().flex().flex_col().gap(px(3.)).w_full();
        let max_calls = summary.top.first().map(|r| r.calls).unwrap_or(0);
        if summary.top.is_empty() { list = list.child(div().text_size(px(11.5)).text_color(muted()).p(px(4.)).child(u("config.usage.dashboard.no-activity-detail"))); }
        let two_columns = !skills && summary.top.len() > 1 && Self::content_width(w) >= px(760.);
        let item = |row: &query::ActivityItem| {
            let ratio = if max_calls > 0 { (row.calls as f32 / max_calls as f32).clamp(0.0, 1.0) } else { 0.0 };
            div().flex_1().min_w_0().flex().items_center().gap(px(6.)).h(px(24.)).text_size(px(11.5))
                .child(div().flex_1().min_w_0().when(!skills, |d| d.max_w(px(210.)))
                    .text_ellipsis().child(row.name.clone()))
                .child(div().when(skills, |d| d.w(px(58.))).when(!skills, |d| d.flex_1().min_w(px(56.)))
                    .h(px(6.)).rounded_full().bg(chart_empty()).child(div().h_full().rounded_full().bg(chart_accent()).w(gpui::relative(ratio))))
                .child(div().w(px(38.)).text_right().text_color(ink()).child(compact(row.calls)))
                .child(div().w(px(68.)).text_right().text_size(px(10.)).text_color(muted()).text_ellipsis().child(uf("config.usage.dashboard.session-count", &[("count", full(row.sessions))])))
        };
        for chunk in summary.top[..summary.top.len().min(show)].chunks(if two_columns { 2 } else { 1 }) {
            let mut line = div().flex().gap(px(28.)).child(item(&chunk[0]));
            if two_columns {
                line = line.child(chunk.get(1).map(&item).unwrap_or_else(|| div().flex_1()));
            }
            list = list.child(line);
        }
        let mut body = div().flex().flex_col().gap(px(4.)).w_full().child(list);
        if summary.top.len() > limit {
            let label = if expanded { u("config.usage.dashboard.show-less") } else { u("config.usage.dashboard.show-more") };
            body = body.child(button(if skills { "usage-skills-more" } else { "usage-tools-more" }, label, false, true).on_click(cx.listener(move |this, _, _, cx| {
                if skills { this.skills_expanded = !this.skills_expanded; } else { this.tools_expanded = !this.tools_expanded; }
                cx.notify();
            })));
        }
        if !skills && !summary.categories.is_empty() {
            let mut cats = div().flex().flex_wrap().items_center().gap(px(6.)).pt(px(2.));
            for cat in &summary.categories {
                let key_name = format!("config.usage.dashboard.tool-{}", cat.name);
                cats = cats.child(div().flex().items_center().gap(px(4.)).text_size(px(10.5)).text_color(muted()).child(u(&key_name)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).child(compact(cat.calls))));
            }
            body = body.child(cats);
        }
        card().flex().flex_col().gap(px(6.)).child(head).child(body)
    }

    fn daily_card(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let mut rows: Vec<DailyRow> = self.daily.as_ref().map(|d| d.rows.iter().filter(|r| active_day(r)).cloned().collect()).unwrap_or_default();
        rows.sort_by(|a, b| a.day.cmp(&b.day));
        if self.daily_desc { rows.reverse(); }
        let count = rows.len();
        let narrow = Self::content_width(w) < px(560.);
        let include_cache = self.include_cache;
        let header_keys: [(&'static str, bool); 8] = [
            ("config.usage.table.date", false),
            (if include_cache { "config.usage.dashboard.total-with-cache" } else { "config.usage.dashboard.total-without-cache" }, true),
            ("config.usage.dashboard.input-no-cache", true),
            ("config.usage.table.output", true), ("config.usage.table.cache-read", true),
            ("config.usage.table.cache-hit", true), ("config.usage.dashboard.sessions", true),
            ("config.usage.dashboard.estimated-cost", true),
        ];
        let head = div().flex().items_center().justify_between().w_full()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.table.title")))
            .child(div().text_size(px(11.)).text_color(muted()).child(uf("config.usage.kpi.active-days", &[("count", count.to_string())])));
        let arrow = if self.daily_desc { "↓" } else { "↑" };
        let mut hrow = div().flex().items_center().min_h(px(32.)).border_b_1().border_color(line()).text_size(px(12.)).text_color(muted()).min_w_0();
        for (i, (key, _right)) in header_keys.iter().enumerate() {
            let text = u(key);
            if i == 0 {
                hrow = hrow.child(div().id("usage-daily-sort").role(Role::Button).tab_index(0).aria_label(format!("{text} {arrow}"))
                    .rounded(general::edge(5.)).border_1().border_color(gpui::transparent_black())
                    .hover(|d| d.bg(rgb(0xe3edf7))).focus_visible(|d| d.border_color(ink())).w(px(92.)).flex().items_center().gap(px(3.)).cursor_pointer().on_click(cx.listener(|this, _, _, cx| { this.daily_desc = !this.daily_desc; this.sorted.start(cx); cx.notify(); }))
                    .child(div().text_size(px(12.)).text_color(muted()).child(arrow)).child(text));
            } else {
                hrow = hrow.child(div().flex_1().text_right().child(text));
            }
        }
        let mut body = div().flex().flex_col().w_full();
        if rows.is_empty() {
            body = body.child(div().text_size(px(12.)).text_color(muted()).p(px(12.)).child(u("config.usage.table.empty")));
        } else {
            for row in &rows {
                let empty = !row.totals.active();
                let rate = cache_rate(&row.totals);
                let cells = [
                    full(row.totals.display_total(include_cache)),
                    full(row.totals.input_tokens.saturating_add(row.totals.cache_creation_input_tokens)),
                    full(row.totals.output_tokens),
                    full(row.totals.cached_input_tokens),
                    rate.map(share_pct).unwrap_or_else(|| "—".into()),
                    full(row.sessions),
                    if empty { "—".into() } else { cost_text(&row.totals, row.cost_cny, row.unpriced_models) },
                ];
                let mut line = div().flex().items_center().h(px(if general::compact() { 32. } else { 36. })).border_b_1().border_color(line()).text_size(px(12.)).hover(|d| d.bg(rgb(0xe3edf7))).text_color(if empty { faint() } else { ink() })
                    .child(div().w(px(92.)).text_size(px(11.)).text_color(muted()).child(row.day.clone()));
                for cell in cells { line = line.child(div().flex_1().text_right().text_ellipsis().child(if empty { "—".into() } else { cell })); }
                body = body.child(line);
            }
        }
        let body = self.sorted.row(body, chart_accent(), 100.);
        let table = div().w_full().min_w(px(if narrow { 760. } else { 720. })).flex().flex_col().child(hrow).child(body);
        // The list scrolls on its own wheel handler; the page only receives
        // the wheel once this list reaches an end. The scrollbar track sits in
        // the card's right padding so it stays clear of the last numeric column.
        let viewport = div().id("usage-daily-scroll").w_full().min_w_0()
            .max_h(px(daily_scroll::MAX_HEIGHT)).overflow_hidden()
            .track_scroll(&self.daily_scroll).child(table);
        let list = div().id("usage-daily-body").relative().w_full().min_w_0()
            .child(viewport).child(self.daily_track(cx));
        card().flex().flex_col().gap(px(6.)).child(head).child(list)
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| this.wheel_daily(event, cx)))
    }
}
impl Usage {
    fn price_error_message(errors: PriceErrors) -> Option<String> {
        if errors.limit {
            Some(u("config.usage.dashboard.price-limit"))
        } else if errors.duplicate {
            Some(u("config.usage.dashboard.price-duplicate"))
        } else if errors.model {
            Some(u("config.usage.dashboard.price-model-invalid"))
        } else if errors.effective {
            Some(u("config.usage.dashboard.price-effective-invalid"))
        } else if errors.input || errors.cached || errors.write || errors.output {
            Some(u("config.usage.dashboard.price-rate-invalid"))
        } else {
            None
        }
    }

    fn price_error_table(error: husage::PriceError) -> String {
        match error {
            husage::PriceError::TooMany => u("config.usage.dashboard.price-limit"),
            husage::PriceError::Duplicate => u("config.usage.dashboard.price-duplicate"),
            husage::PriceError::Invalid => u("config.usage.dashboard.price-invalid"),
        }
    }

    fn price_input_cell(field: Entity<input::TextInput>, width: f32, invalid: bool) -> Div {
        div().w(px(width)).h(px(28.)).rounded(px(6.)).border_1()
            .border_color(if invalid { rgb(0xb42318) } else { line() })
            .bg(rgb(0xffffff)).child(field)
    }

    fn price_cell(content: Div, width: f32, right: bool, index: usize, column: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let cell = div().id(("usage-price-cell", index * 8 + column)).w(px(width)).cursor_pointer()
            .on_click(cx.listener(move |this, _, w, cx| this.open_price_form(Some(index), None, w, cx)));
        let cell = if right { cell.text_right() } else { cell };
        cell.child(content)
    }

    fn price_edit_row(&self, cx: &mut Context<Self>) -> Div {
        if self.jobs.active() == Some(Operation::Prices) {
            return div().min_h(px(36.)).child(u("config.usage.dashboard.price-saving"));
        }
        let errors = self.price_errors;
        div().flex().items_center().gap(px(6.)).pt(px(4.)).min_h(px(36.)).min_w(px(872.)).w_full()
            .child(Self::price_input_cell(self.price_model.clone(), 174., errors.model || errors.duplicate))
            .child(Self::price_input_cell(self.price_effective.clone(), 92., errors.effective || errors.duplicate))
            .child(Self::price_input_cell(self.price_input.clone(), 76., errors.input))
            .child(Self::price_input_cell(self.price_cached.clone(), 76., errors.cached))
            .child(Self::price_input_cell(self.price_write.clone(), 76., errors.write))
            .child(Self::price_input_cell(self.price_output.clone(), 70., errors.output))
            .child(div().w(px(272.)).flex().gap(px(4.)).items_center()
                .child(button("usage-price-save", u("config.usage.dashboard.price-save"), true, true)
                    .on_click(cx.listener(|this, _, w, cx| this.save_price_form(w, cx))))
                .child(button("usage-price-cancel", tr("取消").to_owned(), false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_price_form(cx)))))
    }

    fn open_price_form(&mut self, index: Option<usize>, model: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.clearing { return; }
        self.pricing_open = true;
        self.price_receipt.clear();
        self.price_save_error = None;
        self.price_editing = Some(index.unwrap_or(usize::MAX));
        let row = index.and_then(|i| self.prices.get(i).cloned());
        self.price_origin = row.clone();
        self.price_errors.clear();
        input::sync_text(&self.price_model, model.as_deref().or(row.as_ref().map(|r| r.model.as_str())).unwrap_or(""), w, cx);
        input::sync_text(&self.price_effective, row.as_ref().map(|r| r.effective_from.as_str()).unwrap_or(""), w, cx);
        input::sync_text(&self.price_input, &row.as_ref().map(|r| r.input.to_string()).unwrap_or_default(), w, cx);
        input::sync_text(&self.price_cached, &row.as_ref().map(|r| r.cached.to_string()).unwrap_or_default(), w, cx);
        input::sync_text(&self.price_write, &row.as_ref().and_then(|r| r.cached_write).map(|v| v.to_string()).unwrap_or_default(), w, cx);
        input::sync_text(&self.price_output, &row.as_ref().map(|r| r.output.to_string()).unwrap_or_default(), w, cx);
        let focus_effective = !self.price_model.read(cx).query().trim().is_empty();
        let focus = if focus_effective { &self.price_effective } else { &self.price_model };
        w.focus(&focus.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn cancel_price_form(&mut self, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.clearing { return; }
        self.price_save_error = None;
        self.price_editing = None;
        self.price_origin = None;
        self.price_errors.clear();
        cx.notify();
    }

    fn parse_rate(field: &Entity<input::TextInput>, cx: &Context<Self>, required: bool) -> Result<Option<f64>, ()> {
        let text = field.read(cx).query().trim().to_owned();
        if text.is_empty() { return if required { Err(()) } else { Ok(None) }; }
        let value = text.parse::<f64>().map_err(|_| ())?;
        if !value.is_finite() || !(0.0..=1_000_000.0).contains(&value) { return Err(()); }
        Ok(Some(value))
    }

    fn save_price_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.clearing { return; }
        let Some(editing) = self.price_editing else { return; };
        if let Some(original) = &self.price_origin && self.prices.get(editing) != Some(original) {
            self.price_save_error = Some(Self::price_conflict());
            cx.notify();
            return;
        }
        self.price_save_error = None;
        let model = self.price_model.read(cx).query().trim().to_owned();
        let effective = self.price_effective.read(cx).query().trim().to_owned();
        let blank = [&self.price_input, &self.price_cached, &self.price_output].iter().all(|f| f.read(cx).query().trim().is_empty());
        if blank {
            if editing != usize::MAX {
                let mut next = self.prices.clone();
                if editing < next.len() { next.remove(editing); }
                self.commit_prices(next, cx);
            } else {
                self.cancel_price_form(cx);
            }
            return;
        }
        let mut errors = PriceErrors::default();
        if model.is_empty() || model.chars().count() > 256 || model.chars().any(char::is_control) {
            errors.model = true;
        }
        if !effective.is_empty() && husage::time::parse_day(&effective).is_none() {
            errors.effective = true;
        }
        let input = match Self::parse_rate(&self.price_input, cx, true) {
            Ok(Some(value)) => Some(value),
            _ => { errors.input = true; None }
        };
        let cached = match Self::parse_rate(&self.price_cached, cx, true) {
            Ok(Some(value)) => Some(value),
            _ => { errors.cached = true; None }
        };
        let output = match Self::parse_rate(&self.price_output, cx, true) {
            Ok(Some(value)) => Some(value),
            _ => { errors.output = true; None }
        };
        let write = match Self::parse_rate(&self.price_write, cx, false) {
            Ok(value) => value,
            Err(_) => { errors.write = true; None }
        };
        if errors.any() {
            self.price_errors = errors;
            let focus = if errors.model { Some(&self.price_model) }
                else if errors.effective { Some(&self.price_effective) }
                else if errors.input { Some(&self.price_input) }
                else if errors.cached { Some(&self.price_cached) }
                else if errors.write { Some(&self.price_write) }
                else if errors.output { Some(&self.price_output) }
                else { None };
            if let Some(field) = focus {
                w.focus(&field.read(cx).focus_handle(cx), cx);
            }
            cx.notify();
            return;
        }
        let row = husage::PriceVersion {
            model,
            effective_from: effective,
            input: input.unwrap_or(0.0),
            cached: cached.unwrap_or(0.0),
            cached_write: write,
            output: output.unwrap_or(0.0),
        };
        let mut next = self.prices.clone();
        if editing == usize::MAX { next.push(row); } else if editing < next.len() { next[editing] = row; } else { next.push(row); }
        self.commit_prices(next, cx);
    }

    fn price_conflict() -> String {
        platform_win::locale::pick("单价已更改，请取消编辑后重新核对。", "Prices changed. Cancel editing and check the latest values.", "單價已變更，請取消編輯後重新核對。").to_owned()
    }

    fn commit_prices(&mut self, next: Vec<husage::PriceVersion>, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.clearing { return; }
        self.price_receipt.clear();
        self.price_save_error = None;
        let deleted = next.len() < self.prices.len();
        let validated = match husage::validate_prices(&next) {
            Ok(validated) => validated,
            Err(error) => {
                let mut errors = PriceErrors::default();
                match error {
                    husage::PriceError::TooMany => errors.limit = true,
                    husage::PriceError::Duplicate => {
                        errors.duplicate = true;
                        errors.model = true;
                        errors.effective = true;
                    }
                    husage::PriceError::Invalid => {}
                }
                self.price_errors = errors;
                self.price_save_error = Some(Self::price_error_table(error));
                cx.notify();
                return;
            }
        };
        let Some(store) = self.store.clone() else {
            self.price_save_error = Some(husage::StoreError::Io.message().to_owned());
            cx.notify();
            return;
        };
        let Some(ticket) = self.jobs.begin(Operation::Prices) else { return };
        let expected = self.prices.clone();
        let job = cx.background_spawn(async move { jobs::write_prices(&store, &expected, validated) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.jobs.finish(ticket) { return; }
                match result {
                    Ok(prices) => {
                        this.price_editing = None;
                        this.price_origin = None;
                        this.price_errors.clear();
                        if this.visible {
                            this.prices = prices;
                            this.price_receipt.confirm(if deleted { "模型单价已删除" } else { "模型单价已保存" }, cx);
                        }
                        this.queries.invalidate_cache();
                        this.reload_queries(cx);
                    }
                    Err(husage::StoreError::Changed) => {
                        this.price_save_error = Some(Self::price_conflict());
                        this.queries.invalidate_cache();
                        this.reload_queries(cx);
                    }
                    Err(error) => this.price_save_error = Some(error.message().to_owned()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn delete_price(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.clearing { return; }
        let mut next = self.prices.clone();
        if index < next.len() { next.remove(index); self.commit_prices(next, cx); }
    }

    fn pricing_card(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let available = !self.clearing && !self.jobs.busy();
        let mut wrapper = card();
        let header = div().id("usage-pricing-toggle").role(Role::Button).tab_index(0).cursor_pointer()
            .flex().flex_wrap().min_h(px(32.)).items_center().justify_between().gap(px(8.))
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.pricing")))
            .child(div().text_size(px(11.)).text_color(muted()).child(u("config.usage.dashboard.price-unit")))
            .on_click(cx.listener(|this, _, _, cx| { this.pricing_open = !this.pricing_open; cx.notify(); }));
        let header = header.aria_expanded(self.pricing_open).border_1().border_color(gpui::transparent_black())
            .rounded(general::edge(6.)).hover(|d| d.bg(rgb(0xe3edf7))).focus_visible(|d| d.border_color(ink()))
            .child(motion::chevron(self.pricing_open, muted()));
        if !self.pricing_open { return wrapper.child(header).child(self.folded_prices.panel(None, false)); }
        wrapper = wrapper.child(header.children(self.price_receipt.view(w, cx)));
        let mut inner = div().flex().flex_col().gap(px(6.)).mt(px(8.)).w_full();
        let help_key = if self.models.is_empty() && self.prices.is_empty() { "config.usage.dashboard.price-no-models" } else { "config.usage.dashboard.price-help" };
        inner = inner.child(div().text_size(px(11.5)).text_color(muted()).child(u(help_key)));
        if !self.prices.is_empty() || self.price_editing.is_some() {
            let mut table = div().id("usage-price-table").flex().flex_col().gap(px(2.)).w_full().overflow_x_scroll();
            let hdr = div().min_w(px(872.)).flex().items_center().gap(px(6.)).min_h(px(32.)).text_size(px(12.)).text_color(muted())
                .child(div().w(px(174.)).child(u("config.usage.dashboard.model")))
                .child(div().w(px(92.)).child(u("config.usage.dashboard.price-effective")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.input-no-cache")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.cache-read")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.price-cached-write")))
                .child(div().w(px(70.)).text_right().child(u("config.usage.table.output")))
                .child(div().w(px(272.)));
            table = table.child(hdr);
            for (i, row) in self.prices.iter().enumerate() {
                if self.price_editing == Some(i) {
                    table = table.child(self.price_edit_row(cx));
                    continue;
                }
                let effective = if row.effective_from.is_empty() { u("config.usage.dashboard.price-always") } else { row.effective_from.clone() };
                let write = row.cached_write.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
                let line = div().flex().items_center().gap(px(6.)).min_h(px(if general::compact() { 32. } else { 36. }))
                    .min_w(px(872.)).border_t_1().border_color(line()).text_size(px(12.)).w_full()
                    .hover(|d| d.bg(rgb(0xe3edf7)))
                    .child(Self::price_cell(div().text_ellipsis().font_weight(gpui::FontWeight::SEMIBOLD).child(row.model.clone()), 174., false, i, 0, cx))
                    .child(Self::price_cell(div().text_size(px(12.)).text_color(muted()).child(effective), 92., false, i, 1, cx))
                    .child(Self::price_cell(div().child(row.input.to_string()), 76., true, i, 2, cx))
                    .child(Self::price_cell(div().child(row.cached.to_string()), 76., true, i, 3, cx))
                    .child(Self::price_cell(div().child(write), 76., true, i, 4, cx))
                    .child(Self::price_cell(div().child(row.output.to_string()), 70., true, i, 5, cx))
                    .child(div().w(px(272.)).flex().gap(px(4.)).items_center()
                        .child(button(("usage-price-edit", i), tr("编辑").to_owned(), false, available).on_click(cx.listener(move |this, _, w, cx| this.open_price_form(Some(i), None, w, cx))))
                        .child(button(("usage-price-delete", i), tr("删除").to_owned(), false, available).text_color(rgb(0xac4240)).on_click(cx.listener(move |this, _, _, cx| this.delete_price(i, cx))))
                        .child(button(("usage-price-add", i), u("config.usage.dashboard.price-add-version"), false, available).on_click(cx.listener(move |this, _, w, cx| { let model = this.prices.get(i).map(|r| r.model.clone()); this.open_price_form(None, model, w, cx); }))));
                table = table.child(line);
            }
            if self.price_editing == Some(usize::MAX) {
                table = table.child(self.price_edit_row(cx));
            }
            inner = inner.child(table);
        }
        if let Some(message) = self.price_save_error.clone().or_else(|| Self::price_error_message(self.price_errors)) {
            inner = inner.child(div().id("price-error").role(Role::Alert)
                .text_size(px(13.)).text_color(rgb(0xb42318)).child(platform_win::locale::tr_error(&message)));
        }
        inner = inner.child(div().text_size(px(11.)).text_color(muted()).child(u("config.usage.dashboard.price-inline-hint"))
            .child(" ").child(u("config.usage.dashboard.price-cached-write-help")).child(" ").child(u("config.usage.dashboard.price-version-help")));
        if self.jobs.active() == Some(Operation::Prices) && self.price_editing.is_none() {
            inner = inner.child(u("config.usage.dashboard.price-saving"));
        } else if self.price_editing.is_none() {
            inner = inner.child(button("usage-price-new", u("config.usage.dashboard.price-add-version"), false, available).on_click(cx.listener(|this, _, w, cx| this.open_price_form(None, None, w, cx))));
        }
        let jump = self.hit.as_ref().is_some_and(|h| h.matches(&["模型单价"]));
        wrapper.child(self.folded_prices.panel(Some(inner), jump))
    }
}
fn dialog_path(w: &mut Window, open: bool, title: &str, ext: &str, suggested: &str) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let owner = handle(w).unwrap_or(std::ptr::null_mut());
    let mut path = vec![0u16; 32768];
    let suggested = platform_win::wide(suggested);
    let count = suggested.len().min(path.len());
    path[..count].copy_from_slice(&suggested[..count]);
    let title = platform_win::wide(title);
    let filter = platform_win::wide(&format!("{}\0*.{ext}\0\0", title_to_filter(ext)));
    let ext = platform_win::wide(ext);
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: title.as_ptr(), lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(), nMaxFile: path.len() as u32,
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | if open { OFN_FILEMUSTEXIST } else { OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT },
        ..Default::default()
    };
    let result = unsafe { if open { GetOpenFileNameW(&mut dialog) } else { GetSaveFileNameW(&mut dialog) } };
    if result == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 { Ok(None) } else { Err(u("无法打开文件对话框").to_owned()) };
    }
    let n = path.iter().position(|&v| v == 0).ok_or_else(|| u("无效的文件名").to_owned())?;
    Ok(Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..n]))))
}
fn title_to_filter(ext: &str) -> String {
    match ext { "json" => u("config.usage.dashboard.export-json-filter"), "csv" => u("config.usage.dashboard.export-csv-filter"), _ => ext.to_owned() }
}

impl Usage {
    fn export_report(&mut self, w: &mut Window, cx: &mut Context<Self>, json: bool) {
        let Some(store) = self.store.clone() else { return; };
        let spec = match self.make_spec() { Ok(spec) => spec, Err(_) => { self.message = Some(u(RANGE_INVALID)); cx.notify(); return; } };
        let data = match store.load() { Ok(data) => data, Err(error) => { self.message = Some(error.message().to_owned()); cx.notify(); return; } };
        let report = match husage::exchange::build_report(&data, &spec, env!("CARGO_PKG_VERSION"), Self::now()) {
            Ok(report) => report,
            Err(error) => {
                self.message = Some(error.message());
                cx.notify();
                return;
            },
        };
        let ext = if json { "json" } else { "csv" };
        let default_name = report.file_name(ext);
        let owner_title = u("config.usage.dashboard.export-title");
        let path = match dialog_path(w, false, &owner_title, ext, &default_name) { Ok(Some(path)) => path, Ok(None) => return, Err(error) => { self.message = Some(error); cx.notify(); return; } };
        let text = if json { report.to_json() } else { report.to_csv() };
        match std::fs::write(&path, text.as_bytes()) {
            Ok(()) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(default_name);
                self.message = Some(uf("config.usage.dashboard.export-done", &[("file", name), ("rows", report.daily.len().to_string())]));
            }
            Err(_) => { self.message = Some(u("无法保存导出文件，请检查目标目录权限。")); }
        }
        cx.notify();
    }

    fn pick_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let title = u("config.usage.dashboard.import-title");
        let path = match dialog_path(w, true, &title, "json", "") { Ok(Some(path)) => path, Ok(None) => return, Err(error) => { self.message = Some(error); cx.notify(); return; } };
        let meta = match std::fs::metadata(&path) { Ok(meta) => meta, Err(_) => { self.message = Some(u("config.usage.dashboard.import-read-failed")); cx.notify(); return; } };
        if meta.len() > (husage::exchange::MAX_REPORT_BYTES * 3) as u64 {
            let message = tr("导入的报告超过 8 MiB 上限。").to_owned();
            self.import_preview = None; self.import_text = None;
            self.import_error = Some(message.clone());
            self.message = Some(message);
            cx.notify(); return;
        }
        let bytes = match std::fs::read(&path) { Ok(bytes) => bytes, Err(_) => { self.message = Some(u("config.usage.dashboard.import-read-failed")); cx.notify(); return; } };
        let text = match String::from_utf8(bytes) { Ok(text) => text, Err(_) => { self.import_preview = None; self.import_text = None; self.import_error = Some(u("config.usage.dashboard.import-invalid")); self.message = Some(u("config.usage.dashboard.import-invalid")); cx.notify(); return; } };
        let Some(store) = self.store.clone() else { return; };
        match husage::exchange::preview_import(&store, &text) {
            Ok(preview) => { self.import_text = Some(text); self.import_preview = Some(preview); self.import_error = None; }
            Err(error) => { let message = error.message(); self.import_preview = None; self.import_text = Some(text); self.import_error = Some(message); }
        }
        cx.notify();
    }

    fn confirm_import(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.import_text.clone() else { return; };
        let Some(store) = self.store.clone() else { return; };
        match husage::exchange::commit_import(&store, &text, Self::now()) {
            Ok(result) => {
                if result.imported {
                    self.message = Some(uf("config.usage.dashboard.import-done", &[("rows", result.total_rows.to_string())]));
                } else if result.duplicate {
                    self.message = Some(u("config.usage.dashboard.import-duplicate"));
                } else {
                    self.message = Some(u("config.usage.dashboard.import-overlap"));
                }
                self.import_text = None; self.import_preview = None; self.import_error = None;
                self.queries.invalidate_cache();
                self.reload_queries(cx);
            }
            Err(error) => { let message = error.message(); self.import_error = Some(message.clone()); self.message = Some(message); }
        }
        cx.notify();
    }

    fn cancel_import(&mut self, cx: &mut Context<Self>) {
        self.import_text = None; self.import_preview = None; self.import_error = None;
        cx.notify();
    }

    fn snapshots_card(&mut self, _w: &Window, cx: &mut Context<Self>) -> Div {
        let head = div().flex().items_center().justify_between().gap(px(8.)).flex_wrap()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.snapshots")))
            .child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.dashboard.snapshots-note")));
        let mut body = div().flex().flex_col().gap(px(6.)).w_full().mt(px(8.));
        if let Some(error) = &self.snapshot_error {
            body = body.child(div().text_size(px(11.5)).text_color(rgb(0xb42318)).child(platform_win::locale::tr_error(error)));
        }
        if let Some(error) = &self.import_error {
            body = body.child(div().text_size(px(11.5)).text_color(rgb(0xb42318)).child(platform_win::locale::tr_error(error)));
        }
        if let Some(preview) = &self.import_preview {
            let sources = preview.sources.iter().map(|s| UsageSource::parse(s).map(|v| v.label().to_owned()).unwrap_or_else(|| s.clone())).collect::<Vec<_>>().join(", ");
            let summary = uf("config.usage.dashboard.import-preview", &[
                ("sources", sources), ("from", preview.from.clone()), ("to", preview.to.clone()),
                ("rows", preview.days.to_string()), ("tokens", compact(preview.totals.total)),
            ]);
            let mut panel = div().flex().flex_col().gap(px(4.)).p(px(8.)).rounded(px(8.)).border_1().border_color(line()).bg(rgb(0xf7fafd))
                .child(div().text_size(px(11.5)).text_color(ink()).child(summary));
            if preview.duplicate { panel = panel.child(div().text_size(px(11.5)).text_color(rgb(0xc17e21)).child(u("config.usage.dashboard.import-duplicate"))); }
            else if !preview.mergeable { panel = panel.child(div().text_size(px(11.5)).text_color(rgb(0xb42318)).child(u("config.usage.dashboard.import-overlap"))); }
            let mut actions = div().flex().gap(px(6.)).items_center();
            if preview.mergeable { actions = actions.child(button("usage-import-confirm", u("config.usage.dashboard.import-confirm"), true, true).on_click(cx.listener(|this, _, _, cx| this.confirm_import(cx)))); }
            actions = actions.child(button("usage-import-cancel", u("config.usage.dashboard.import-cancel"), false, true).on_click(cx.listener(|this, _, _, cx| this.cancel_import(cx))));
            panel = panel.child(actions);
            body = body.child(panel);
        }
        if self.snapshots.is_empty() {
            body = body.child(div().text_size(px(11.5)).text_color(muted()).child(u("config.usage.dashboard.snapshot-empty")));
        } else {
            for snapshot in self.snapshots.clone() {
                let sources = snapshot.sources.iter().map(|s| UsageSource::parse(s).map(|v| v.label().to_owned()).unwrap_or_else(|| s.clone())).collect::<Vec<_>>().join(", ");
                let line = uf("config.usage.dashboard.snapshot-row", &[
                    ("sources", sources), ("from", snapshot.from), ("to", snapshot.to),
                    ("rows", snapshot.days.to_string()), ("tokens", compact(snapshot.total_tokens)),
                ]);
                body = body.child(div().text_size(px(11.5)).text_color(muted()).child(line));
            }
        }
        card().flex().flex_col().child(head).child(body)
    }

    fn sources_card(&mut self, _w: &Window, cx: &mut Context<Self>) -> Div { self.coverage_card(cx, false) }
}
