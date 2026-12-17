//! Rendering for the usage dashboard. Each method returns GPUI elements;
//! state transitions and async work stay in the parent module.
use super::*;
use super::super::general;
use super::query::{DailyRow, DetailSession, WeekdayHour};
use gpui::prelude::*;
use highlighter_host::usage::pricing::{CostState, cost_state};
use platform_win::locale::usage_text;
use std::collections::BTreeMap;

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
fn faint() -> gpui::Rgba { rgb(0x94a3b4) }
fn line() -> gpui::Rgba { rgb(0xe0e6ee) }
fn accent() -> gpui::Rgba { rgb(0x155fb0) }
fn card() -> Div {
    div().rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xffffff)).p(px(12.)).min_w_0()
}
fn chart_accent() -> gpui::Rgba {
    gpui::rgb(if general::is_dark() { 0xa7b4ff } else { 0x6978b3 })
}
fn chart_empty() -> gpui::Rgba {
    gpui::rgb(if general::is_dark() { 0x2d2e33 } else { 0xe6e6ed })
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

fn compact(value: u64) -> String { format::compact_tokens(value) }
fn full(value: u64) -> String { format::full_tokens(value) }
fn share_pct(pct: f64) -> String { format::share_pct(pct) }
fn cache_rate(totals: &Totals) -> Option<f64> {
    let prompt = totals.input_tokens.saturating_add(totals.cached_input_tokens).saturating_add(totals.cache_creation_input_tokens);
    (prompt > 0).then(|| totals.cached_input_tokens as f64 / prompt as f64 * 100.0)
}
fn duration_text(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).floor() as u64;
    uf("config.usage.dashboard.duration", &[("hours", (minutes / 60).to_string()), ("minutes", (minutes % 60).to_string())])
}
fn cost_amount(value: f64) -> String { format::format_cost_amount(value) }
fn cost_text(totals: &Totals, cost: Option<f64>, unpriced: u64) -> String {
    match cost_state(totals, cost, unpriced) {
        CostState::None => u("config.usage.cost.no-activity"),
        CostState::Unpriced => if unpriced > 0 { uf("config.usage.dashboard.unpriced-models", &[("count", unpriced.to_string())]) } else { u("config.usage.dashboard.unpriced") },
        CostState::Partial => uf("config.usage.cost.partial", &[("amount", cost.map(cost_amount).unwrap_or_default()), ("count", unpriced.to_string())]),
        CostState::Zero => u("config.usage.cost.zero"),
        CostState::Priced => cost_amount(cost.unwrap_or(0.0)),
    }
}
fn total_with_cache(totals: &Totals) -> u64 {
    if totals.total_tokens != 0 { totals.total_tokens } else { totals.billable_total_tokens }
}
fn display_tokens(totals: &Totals, include_cache: bool) -> u64 {
    let total = total_with_cache(totals);
    if include_cache { total } else { total.saturating_sub(totals.cached_input_tokens) }
}
fn weekday_label(index: usize) -> String {
    u(match index { 0 => "config.usage.weekday.mon", 1 => "config.usage.weekday.tue", 2 => "config.usage.weekday.wed", 3 => "config.usage.weekday.thu", 4 => "config.usage.weekday.fri", 5 => "config.usage.weekday.sat", _ => "config.usage.weekday.sun" })
}
fn tab_button(id: impl Into<gpui::ElementId>, text: String, active: bool) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(text.clone()).aria_toggled(if active { Toggled::True } else { Toggled::False }).tab_index(0)
        .flex().items_center().justify_center().h(px(28.)).px(px(10.)).rounded(px(8.)).border_1()
        .border_color(rgb(if active { 0xcdd8e5 } else { 0xffffff })).bg(rgb(if active { 0xffffff } else { 0xedf2f8 }))
        .text_size(px(12.)).text_color(if active { ink() } else { rgb(0x445972) }).font_weight(if active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL })
        .cursor_pointer().hover(move |d| d.bg(rgb(if active { 0xffffff } else { 0xe1eaf4 }))).child(text)
}
fn button(id: impl Into<gpui::ElementId>, text: String, primary: bool, enabled: bool) -> Stateful<Div> {
    let bg = if !enabled { rgb(0xf4f7fa) } else if primary { accent() } else { rgb(0xffffff) };
    let fg = if !enabled { faint() } else if primary { general::on_accent() } else { rgb(0x244362) };
    div().id(id).role(Role::Button).aria_label(text.clone()).tab_index(if enabled { 0 } else { -1 })
        .flex().items_center().justify_center().h(px(30.)).px(px(12.)).rounded(px(8.)).border_1()
        .border_color(if primary && enabled { accent() } else { rgb(0xd7e1ec) }).bg(bg).text_size(px(12.5)).text_color(fg)
        .when(enabled, |d| d.cursor_pointer().hover(move |v| v.bg(if primary { rgb(0x104f95) } else { rgb(0xe3edf7) }))).child(text)
}

impl Usage {
    fn content_width(w: &Window) -> gpui::Pixels {
        let width = crate::window_frame::breakpoint_width(w);
        let sidebar = if width < px(840.) { px(188.) } else { px(224.) };
        (width - sidebar - px(36.)).max(px(280.))
    }

    fn hit_wrap(&self, names: &[&str], child: Div) -> Div {
        if let Some(label) = self.hit_label && names.contains(&label) {
            let pending = self.hit_pending.clone();
            let scroll = self.scroll.clone();
            return div().rounded(px(12.)).border_1().border_color(accent())
                .on_children_prepainted(move |children, w, _| {
                    let Some(first) = children.first() else { return; };
                    if !pending.replace(false) { return; }
                    let mut offset = scroll.offset();
                    offset.y += scroll.bounds().center().y - first.center().y;
                    let scroll = scroll.clone();
                    w.on_next_frame(move |w, _| {
                        scroll.set_offset(offset);
                        w.refresh();
                    });
                })
                .child(child);
        }
        child
    }

    fn refresh_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let text = if self.scanning { u("config.usage.state.scanning-title") } else { u("config.usage.refresh") };
        button("usage-refresh", text, false, !self.scanning).on_click(cx.listener(|this, _, w, cx| this.request_scan(w, cx)))
    }

    pub(super) fn consent_page(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut root = div().flex().flex_col().gap(px(12.)).w_full();
        root = root.child(div().flex().items_start().justify_between().gap(px(12.))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(muted()).child(u("config.usage.subtitle")))
            .child(self.consent_refresh_button(cx)));
        root = root.child(self.coverage_card(cx, true));
        let mut consent = card().p(px(20.)).flex().flex_col().gap(px(10.))
            .child(div().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.consent.title")))
            .child(div().text_size(px(13.)).text_color(muted()).child(u("config.usage.consent.body")));
        for key in ["config.usage.consent.point-readonly", "config.usage.consent.point-local", "config.usage.consent.point-optout"] {
            consent = consent.child(div().flex().gap(px(6.)).text_size(px(12.5)).text_color(muted()).child("•").child(u(key)));
        }
        consent = consent.child(div().flex().justify_end().pt(px(4.))
            .child(button("usage-enable", u("config.usage.consent.enable"), true, true).on_click(cx.listener(|this, _, w, cx| this.enable(w, cx)))));
        root.child(consent)
    }

    fn consent_refresh_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("usage-consent-refresh", u("config.usage.refresh"), false, true)
            .on_click(cx.listener(|this, _, _, cx| { this.reload_queries(cx); this.message = None; cx.notify(); }))
    }

    pub(super) fn loading_page(&self) -> Div {
        div().w_full().child(div().flex().items_center().justify_center().min_h(px(180.)).rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xffffff))
            .text_size(px(12.5)).text_color(muted()).child(u("config.usage.state.loading")))
    }

    pub(super) fn load_error_page(&mut self, cx: &mut Context<Self>) -> Div {
        let body = self.load_error.clone().unwrap_or_else(|| u("config.usage.state.error-body"));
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
            heading = heading.tab_index(0).cursor_pointer()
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
            if !disabled && status.files > 0 { chip = chip.child(div().text_color(muted()).child(format!("· {}", uf("config.usage.coverage.files", &[("count", status.files.to_string())])))); }
            chips = chips.child(chip);
        }
        inner = inner.child(div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(12.)).text_color(muted())
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).child(u("config.usage.coverage.title")))
            .child(uf("config.usage.coverage.detected", &[("detected", detected.to_string()), ("total", "3".to_owned())])))
            .child(chips);
        if !disabled {
            for status in &self.sources {
                if let Some(error) = &status.last_error {
                    inner = inner.child(div().text_size(px(11.)).text_color(rgb(0xb42318)).child(error.clone()));
                }
            }
        }
        if !disabled {
            let mut meta = div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(11.5)).text_color(muted());
            if let Some(time) = self.last_scan_at && time > 0 {
                meta = meta.child(uf("config.usage.coverage.last-scan", &[("time", husage::time::format_local_datetime(time, TimeZone::Local))]));
            } else {
                meta = meta.child(u("config.usage.coverage.never-scanned"));
            }
            meta = meta.child(uf("config.usage.coverage.retention", &[("months", "24".to_owned())]));
            if let Some(message) = &self.message && self.scanning { meta = meta.child(tr(message).to_owned()); }
            meta = meta.child(div().flex_1()).child(button("usage-clear", u("config.usage.clear"), false, !self.scanning).on_click(cx.listener(|this, _, w, cx| this.confirm_clear(w, cx))));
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
                    .child(div().h_full().rounded_full().bg(chart_accent()).w(gpui::relative(percent / 100.0)));
                inner = inner.child(div().flex().flex_col().gap(px(3.)).w_full()
                    .child(div().text_size(px(11.5)).text_color(muted()).child(scan_text))
                    .child(track));
            }
        }
        let mut wrapper = card();
        if disabled { wrapper = wrapper.child(heading).child(div().mt(px(8.)).child(inner)); }
        else if self.sources_open { wrapper = wrapper.child(heading).child(div().mt(px(8.)).child(inner)); }
        else { wrapper = wrapper.child(heading); }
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
        let message = u("config.usage.clear-confirm");
        let clear_label = u("config.usage.clear");
        let cancel_label = u("取消");
        let answer = w.prompt(gpui::PromptLevel::Warning, message.as_str(), None, &[clear_label.as_str(), cancel_label.as_str()], cx);
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |this, _w, cx| { this.clear_all(cx); });
            }
        }).detach();
    }

    pub(super) fn clear_all(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return; };
        match store.clear_usage() {
            Ok(()) => { self.message = Some(u("config.usage.clear-done")); self.summary = None; self.daily = None; self.breakdown_scope = None; self.heatmap = None; self.hourly = None; self.hourly_day = None; self.modal = None; self.reload_queries(cx); }
            Err(error) => { self.message = Some(format!("{}：{}", u("config.usage.clear-failed"), error.message())); }
        }
        cx.notify();
    }
}

impl Usage {
    pub(super) fn dashboard_page(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.state();
        let mut root = div().id("usage-dashboard-root").aria_label(u("config.route.usage")).flex().flex_col().gap(px(10.)).w_full().min_w_0().relative();
        let toolbar = self.toolbar(w, cx);
        root = root.child(self.hit_wrap(&["用量", "刷新", "自动刷新", "自定义区间", "导出 CSV", "导出 JSON", "导入 JSON"], toolbar));
        if let Some(banner) = self.state_banner(state, cx) { root = root.child(banner); }
        let details_status = self.summary.as_ref().and_then(|s| s.details.as_ref()).map(|d| d.status);
        if let Some(status) = details_status && status != husage::DetailStatus::Ready {
            let key = if status == husage::DetailStatus::Pending { "config.usage.dashboard.detail-pending" } else { "config.usage.dashboard.detail-partial" };
            root = root.child(div().text_size(px(12.)).text_color(muted()).child(u(key)));
        }
        if let Some(message) = &self.message.clone() {
            root = root.child(div().text_size(px(11.5)).text_color(muted()).child(tr(message).to_owned()));
        }
        let mut dashboard = div().flex().flex_col().gap(px(10.)).w_full().min_w_0();
        dashboard = dashboard.child(self.kpi_grid(w, cx));
        let trend = self.trend_card(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["趋势指标", "每日趋势"], trend));
        dashboard = dashboard.child(self.rankings(w, cx));
        let drilldown = self.drilldown(w, cx);
        dashboard = dashboard.child(self.hit_wrap(&["用量热力图", "最耗会话", "常用 Skills"], drilldown));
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
        root = root.child(dashboard);
        if let Some(granularity) = self.modal { root = root.child(self.modal_card(w, cx, granularity)); }
        root
    }

    fn interval_label(&self) -> String {
        if self.auto_interval_ms == 0 { u("config.usage.dashboard.off") } else {
            uf("config.usage.dashboard.minutes", &[("count", (self.auto_interval_ms / 60_000).to_string())])
        }
    }

    fn toolbar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut periods = div().flex().flex_wrap().items_center().gap(px(2.)).p(px(3.)).rounded(px(12.)).border_1().border_color(line()).bg(rgb(0xeef3f8));
        for (i, (period, key)) in PERIOD_TABS.iter().enumerate() {
            let active = self.period == *period;
            let button = tab_button(("usage-period", i), u(key), active);
            periods = periods.child(button.on_click(cx.listener(move |this, _, w, cx| this.select_period(*period, w, cx))));
        }
        let auto_label = format!("{}: {}", u("config.usage.dashboard.auto"), self.interval_label());
        let mut right = div().flex().flex_wrap().items_center().gap(px(6.)).min_w_0();
        right = right.child(button("usage-export-csv", u("config.usage.dashboard.export-csv"), false, true).on_click(cx.listener(|this, _, w, cx| this.export_report(w, cx, false))));
        right = right.child(button("usage-export-json", u("config.usage.dashboard.export-json"), false, true).on_click(cx.listener(|this, _, w, cx| this.export_report(w, cx, true))));
        right = right.child(button("usage-import", u("config.usage.dashboard.import"), false, true).on_click(cx.listener(|this, _, w, cx| this.pick_import(w, cx))));
        right = right.child(button("usage-auto", auto_label, false, true).on_click(cx.listener(|this, _, _, cx| { this.open_menu = if this.open_menu == Some(FilterMenu::Auto) { None } else { Some(FilterMenu::Auto) }; cx.notify(); })));
        right = right.child(self.refresh_button(cx));
        let toolbar = div().flex().items_center().justify_between().flex_wrap().gap(px(8.)).w_full().child(periods).child(right);
        let mut controls = div().flex().flex_col().gap(px(7.)).w_full().child(toolbar);
        if self.period == Period::Custom { controls = controls.child(self.custom_range_row(w, cx)); }
        controls = controls.child(self.filter_row(cx));
        if let Some(menu) = self.open_menu { controls = controls.child(self.menu_panel(menu, cx)); }
        controls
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

    fn filter_button(&self, id: &'static str, label_key: &'static str, value: String, enabled: bool) -> Stateful<Div> {
        let label = u(label_key);
        let mut base = div().id(id).role(Role::Button).aria_label(format!("{label}: {value}")).tab_index(if enabled { 0 } else { -1 })
            .flex().items_center().gap(px(6.)).h(px(30.)).px(px(10.)).rounded(px(8.)).border_1().border_color(line()).bg(rgb(0xffffff))
            .text_size(px(12.)).text_color(if enabled { ink() } else { faint() }).min_w(px(120.));
        if enabled { base = base.cursor_pointer().hover(|d| d.bg(rgb(0xf2f7ff))); }
        base.child(div().text_color(muted()).child(label)).child(div().flex_1().min_w_0().text_ellipsis().child(value)).child(div().text_size(px(10.)).text_color(faint()).child("⌄"))
    }

    fn filter_row(&mut self, cx: &mut Context<Self>) -> Div {
        let source_value = self.source_filter.map(|s| s.label().to_owned()).unwrap_or_else(|| u("config.usage.dashboard.all-agents"));
        let model_value = self.model_filter.clone().unwrap_or_else(|| u("config.usage.dashboard.all-models"));
        let project_value = if self.project_filter.is_some() { if self.project_label.is_empty() { self.project_filter.clone().unwrap_or_default() } else { self.project_label.clone() } } else { u("config.usage.dashboard.all-projects") };
        let project_enabled = !self.projects.is_empty() || self.project_filter.is_some();
        let source = self.filter_button("usage-source-select", "config.usage.filter.label", source_value, true)
            .on_click(cx.listener(|this, _, _, cx| { this.open_menu = if this.open_menu == Some(FilterMenu::Source) { None } else { Some(FilterMenu::Source) }; cx.notify(); }));
        let model = self.filter_button("usage-model-select", "config.usage.dashboard.model", model_value, true)
            .on_click(cx.listener(|this, _, _, cx| { this.open_menu = if this.open_menu == Some(FilterMenu::Model) { None } else { Some(FilterMenu::Model) }; cx.notify(); }));
        let mut project = self.filter_button("usage-project-select", "config.usage.dashboard.project", project_value, project_enabled);
        if project_enabled { project = project.on_click(cx.listener(|this, _, _, cx| { this.open_menu = if this.open_menu == Some(FilterMenu::Project) { None } else { Some(FilterMenu::Project) }; cx.notify(); })); }
        div().flex().flex_wrap().items_center().gap(px(6.)).child(source).child(model).child(project)
    }

    fn menu_option(&self, id: impl Into<gpui::ElementId>, text: String, selected: bool) -> Stateful<Div> {
        div().id(id).role(Role::Button).aria_label(text.clone()).tab_index(0).flex().items_center().gap(px(6.)).h(px(28.)).px(px(10.)).rounded(px(6.))
            .text_size(px(12.)).text_color(ink()).cursor_pointer().when(selected, |d| d.bg(rgb(0xe0ecfa)).font_weight(gpui::FontWeight::SEMIBOLD)).hover(|d| d.bg(rgb(0xe8f1fb)))
            .child(text)
    }

    fn menu_panel(&mut self, menu: FilterMenu, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut panel = card().id("usage-filter-menu").p(px(4.)).flex().flex_col().gap(px(1.)).max_h(px(260.)).overflow_y_scroll();
        match menu {
            FilterMenu::Source => {
                panel = panel.child(self.menu_option(("usage-source-opt", 0usize), u("config.usage.dashboard.all-agents"), self.source_filter.is_none()).on_click(cx.listener(|this, _, _, cx| this.set_source(None, cx))));
                for (i, source) in UsageSource::ALL.iter().enumerate() {
                    let source = *source;
                    panel = panel.child(self.menu_option(("usage-source-opt", i + 1), source.label().to_owned(), self.source_filter == Some(source)).on_click(cx.listener(move |this, _, _, cx| this.set_source(Some(source), cx))));
                }
            }
            FilterMenu::Model => {
                panel = panel.child(self.menu_option(("usage-model-opt", 0usize), u("config.usage.dashboard.all-models"), self.model_filter.is_none()).on_click(cx.listener(|this, _, _, cx| this.set_model(None, cx))));
                let models = self.models.clone();
                for (i, model) in models.iter().enumerate() {
                    let selected = self.model_filter.as_deref() == Some(model.as_str());
                    let model2 = model.clone();
                    panel = panel.child(self.menu_option(("usage-model-opt", i + 1), model.clone(), selected).on_click(cx.listener(move |this, _, _, cx| this.set_model(Some(model2.clone()), cx))));
                }
            }
            FilterMenu::Project => {
                panel = panel.child(self.menu_option(("usage-project-opt", 0usize), u("config.usage.dashboard.all-projects"), self.project_filter.is_none()).on_click(cx.listener(|this, _, _, cx| this.set_project(None, cx))));
                let projects = self.projects.clone();
                for (i, project) in projects.iter().enumerate() {
                    let selected = self.project_filter.as_deref() == Some(project.id.as_str());
                    let name = if project.name.is_empty() { project.id.clone() } else { project.name.clone() };
                    let id = project.id.clone();
                    panel = panel.child(self.menu_option(("usage-project-opt", i + 1), name.clone(), selected).on_click(cx.listener(move |this, _, _, cx| this.set_project(Some((id.clone(), name.clone())), cx))));
                }
            }
            FilterMenu::Auto => {
                for (i, ms) in AUTO_INTERVALS.iter().enumerate() {
                    let ms = *ms;
                    let label = if ms == 0 { u("config.usage.dashboard.off") } else { uf("config.usage.dashboard.minutes", &[("count", (ms / 60_000).to_string())]) };
                    let selected = self.auto_interval_ms == ms;
                    panel = panel.child(self.menu_option(("usage-auto-opt", i), label, selected).on_click(cx.listener(move |this, _, w, cx| this.set_interval(ms, w, cx))));
                }
            }
        }
        panel
    }
}

fn kpi_tile(value: String, label: Div, detail: String, value_px: f32) -> Div {
    card().p(px(14.)).min_h(px(98.)).flex().flex_col().justify_center().gap(px(4.))
        .child(div().text_size(px(value_px)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink()).text_ellipsis().child(value))
        .child(label)
        .child(div().text_size(px(11.)).text_color(muted()).line_height(px(15.)).child(detail))
}

fn active_day(row: &DailyRow) -> bool { total_with_cache(&row.totals) > 0 || row.totals.conversation_count > 0 }

impl Usage {
    fn kpi_grid(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let Some(summary) = self.summary.clone() else { return div(); };
        let details_ref = &summary.details;
        let totals = summary.totals.totals;
        let active_days = self.daily.as_ref().map(|d| d.rows.iter().filter(|r| active_day(r)).count()).unwrap_or(0);
        let active_hours: u64 = self.daily.as_ref().map(|d| d.rows.iter().map(|r| r.active_hours).sum()).unwrap_or(0);
        let value_px = if Self::content_width(w) < px(419.) { 19. } else { 23. };
        let mut tiles: Vec<Div> = Vec::new();
        let session_value = details_ref.as_ref().map(|d| full(d.session_count)).unwrap_or_else(|| "—".into());
        let session_detail = match details_ref.as_ref() {
            Some(d) if d.session_count > 0 => uf("config.usage.dashboard.session-percentiles", &[("median", compact(d.median)), ("p90", compact(d.p90))]),
            _ => u("config.usage.dashboard.no-session-detail"),
        };
        tiles.push(kpi_tile(session_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.sessions")), session_detail, value_px));
        let token_label = u(if self.include_cache { "config.usage.dashboard.with-cache" } else { "config.usage.dashboard.without-cache" });
        let token_button = div().id("usage-kpi-token").role(Role::Button).aria_label(token_label.clone()).aria_toggled(if self.include_cache { Toggled::True } else { Toggled::False }).tab_index(0)
            .flex().items_center().gap(px(4.)).cursor_pointer().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).hover(|d| d.text_color(accent()))
            .child(format!("{token_label} ⌄")).on_click(cx.listener(|this, _, _, cx| { this.include_cache = !this.include_cache; cx.notify(); }));
        let token_detail = uf("config.usage.dashboard.token-detail", &[
            ("input", compact(totals.input_tokens.saturating_add(totals.cache_creation_input_tokens))),
            ("output", compact(totals.output_tokens)), ("cache", compact(totals.cached_input_tokens)),
        ]);
        tiles.push(kpi_tile(compact(display_tokens(&totals, self.include_cache)), div().child(token_button), token_detail, value_px));
        let cost_value = if summary.totals.cost_cny.is_none() { u("config.usage.dashboard.unpriced") } else {
            let mut value = cost_amount(summary.totals.cost_cny.unwrap_or(0.0));
            if summary.totals.unpriced_models > 0 { value.push('+'); } value
        };
        let cost_detail = if summary.totals.unpriced_models > 0 {
            uf("config.usage.dashboard.unpriced-models", &[("count", summary.totals.unpriced_models.to_string())])
        } else { u("config.usage.dashboard.price-unit") };
        tiles.push(kpi_tile(cost_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.estimated-cost")), cost_detail, value_px));
        let rate = cache_rate(&totals);
        tiles.push(kpi_tile(compact(totals.cached_input_tokens), div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.cache-read")), rate.map(|r| uf("config.usage.dashboard.hit-rate", &[("rate", share_pct(r))])).unwrap_or_else(|| "—".into()), value_px));
        let use_details = details_ref.as_ref().is_some_and(|d| d.session_count > 0);
        let (active_value, active_label) = if use_details { (duration_text(details_ref.as_ref().unwrap().active_seconds), u("config.usage.dashboard.estimated-active")) } else { (uf("config.usage.dashboard.hours", &[("count", full(active_hours))]), u("config.usage.dashboard.recorded-hours")) };
        tiles.push(kpi_tile(active_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(active_label), uf("config.usage.kpi.active-days", &[("count", active_days.to_string())]), value_px));
        let (project_value, project_detail) = match details_ref.as_ref() {
            Some(d) => {
                let value = if self.project_filter.is_some() { if d.projects.iter().any(|p| self.project_filter.as_deref() == Some(p.id.as_str())) { "1".into() } else { "0".into() } } else { full(d.project_count) };
                let detail = if self.project_filter.is_none() { d.projects.first().map(|p| p.name.clone()).unwrap_or_else(|| u("config.usage.dashboard.project-directory")) } else { u("config.usage.dashboard.project-directory") };
                (value, detail)
            }
            None => ("—".into(), u("config.usage.dashboard.project-directory")),
        };
        tiles.push(kpi_tile(project_value, div().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(muted()).child(u("config.usage.dashboard.project")), project_detail, value_px));
        let cols = if Self::content_width(w) >= px(460.) { 3 } else { 2 };
        let mut grid = div().flex().flex_col().gap(px(10.)).w_full();
        let mut remaining = tiles.into_iter();
        loop {
            let chunk: Vec<Div> = remaining.by_ref().take(cols).collect();
            if chunk.is_empty() { break; }
            let mut row = div().flex().items_stretch().gap(px(10.)).w_full();
            let count = chunk.len();
            for tile in chunk { row = row.child(div().flex_1().min_w_0().child(tile)); }
            for _ in count..cols { row = row.child(div().flex_1()); }
            grid = grid.child(row);
        }
        grid
    }

    fn trend_metric_value(&self, row: &DailyRow) -> f64 {
        match self.trend_metric {
            TrendMetric::Token => display_tokens(&row.totals, self.include_cache) as f64,
            TrendMetric::Output => row.totals.output_tokens as f64,
            TrendMetric::Records => row.totals.conversation_count as f64,
            TrendMetric::Sessions => row.sessions as f64,
            TrendMetric::Cost => row.cost_cny.unwrap_or(0.0),
            TrendMetric::Active => row.active_seconds / 60.0,
        }
    }

    fn trend_card(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let rows: Vec<DailyRow> = self.daily.as_ref().map(|d| {
            let mut rows: Vec<DailyRow> = d.rows.clone();
            rows.sort_by(|a, b| a.day.cmp(&b.day));
            let start = rows.len().saturating_sub(90);
            rows[start..].to_vec()
        }).unwrap_or_default();
        let values: Vec<f64> = rows.iter().map(|r| self.trend_metric_value(r)).collect();
        let max = values.iter().copied().fold(0.0_f64, f64::max);
        let tooltips: Vec<String> = rows.iter().map(|row| {
            if self.trend_metric == TrendMetric::Token {
                let input = row.totals.input_tokens.saturating_add(row.totals.cache_creation_input_tokens);
                format!("{} · {} {} · {} {} · {} {} · {} {}", row.day,
                    u("config.usage.trend.input"), full(input), u("config.usage.trend.cache"), full(row.totals.cached_input_tokens),
                    u("config.usage.trend.output"), full(row.totals.output_tokens), u("config.usage.trend.total"), full(display_tokens(&row.totals, self.include_cache)))
            } else {
                let value = match self.trend_metric {
                    TrendMetric::Output => format!("{} {}", full(row.totals.output_tokens), u("config.usage.dashboard.token")),
                    TrendMetric::Records => full(row.totals.conversation_count),
                    TrendMetric::Sessions => full(row.sessions),
                    TrendMetric::Cost => cost_text(&row.totals, row.cost_cny, row.unpriced_models),
                    TrendMetric::Active => duration_text(row.active_seconds),
                    TrendMetric::Token => String::new(),
                };
                format!("{} · {}: {}", row.day, u(self.trend_metric.label()), value)
            }
        }).collect();
        let mut header = div().flex().items_center().flex_wrap().gap(px(6.)).justify_between().w_full()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.daily-trend")));
        let mut metrics = div().flex().flex_wrap().items_center().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(rgb(0xeef3f8));
        for (i, metric) in TrendMetric::ALL.iter().enumerate() {
            let metric = *metric;
            let active = self.trend_metric == metric;
            metrics = metrics.child(tab_button(("usage-trend-metric", i), u(metric.label()), active).on_click(cx.listener(move |this, _, _, cx| { this.trend_metric = metric; cx.notify(); })));
        }
        let meta_text = if rows.is_empty() { String::new() } else if self.trend_metric == TrendMetric::Cost { if max > 0.0 { cost_amount(max) } else { u("config.usage.dashboard.unpriced") } } else if self.trend_metric == TrendMetric::Active { duration_text(max * 60.0) } else { compact(max.round() as u64) };
        header = header.child(metrics).child(div().flex().items_center().gap(px(8.)).child(div().text_size(px(11.5)).text_color(muted()).child(meta_text)).child(button("usage-trend-expand", u("config.usage.trend.expand"), false, true).on_click(cx.listener(|this, _, _, cx| this.open_modal(cx)))));
        let mut chart = div().w_full();
        if rows.is_empty() {
            chart = chart.child(div().h(px(86.)).flex().items_center().justify_center().text_size(px(12.)).text_color(muted()).child(u("config.usage.trend.empty")));
        } else {
            let bar_h = 86.0_f32;
            let mut bars = div().h(px(bar_h)).flex().items_end().gap(px(2.)).w_full();
            for (i, row) in rows.iter().enumerate() {
                let value = values[i];
                let h = if max > 0.0 { ((value / max) * f64::from(bar_h)).max(if value > 0.0 { 2.0 } else { 1.0 }) as f32 } else { 1.0 };
                let mut col = div().id(("usage-trend-col", i)).role(Role::Button).tab_index(0).aria_label(tooltips[i].clone())
                    .flex_1().h(px(bar_h)).flex().flex_col().justify_end().min_w_0()
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if *hovered { this.trend_hover = Some(i); }
                        else if this.trend_hover == Some(i) { this.trend_hover = None; }
                        cx.notify();
                    }));
                let cost_state_now = cost_state(&row.totals, row.cost_cny, row.unpriced_models);
                if self.trend_metric == TrendMetric::Cost && cost_state_now == CostState::Unpriced {
                    col = col.child(div().h(px(16.)).flex().items_center().justify_center().text_size(px(10.)).text_color(muted()).child("?"));
                } else if self.trend_metric == TrendMetric::Cost && cost_state_now == CostState::Zero {
                    col = col.child(div().h(px(3.)).w_full().rounded(px(2.)).bg(chart_accent()));
                } else if self.trend_metric == TrendMetric::Token && self.include_cache {
                    let input = row.totals.input_tokens.saturating_add(row.totals.cache_creation_input_tokens) as f64;
                    let cache = row.totals.cached_input_tokens as f64;
                    let output = row.totals.output_tokens as f64;
                    let sum = input + cache + output;
                    let mut stack = div().w_full().h(px(h)).flex().flex_col().justify_end();
                    if sum > 0.0 {
                        let inner = |v: f64, color: gpui::Rgba| { div().w_full().min_h(px(0.)).h(px((h as f64 * v / sum).max(if v > 0.0 { 1.0 } else { 0.0 }) as f32)).bg(color) };
                        stack = stack.child(inner(input, accent())).child(inner(cache, chart_mix(55))).child(inner(output, chart_mix(82)));
                    } else { stack = stack.child(div().h(px(1.)).w_full().bg(chart_empty())); }
                    col = col.child(stack);
                } else {
                    col = col.child(div().w_full().h(px(h)).rounded(px(2.)).bg(if self.trend_metric == TrendMetric::Cost && cost_state_now == CostState::Partial { rgb(0xc17e21) } else { chart_accent() }));
                }
                bars = bars.child(col);
            }
            chart = chart.child(bars);
            let ticks: Vec<usize> = if rows.len() <= 7 { (0..rows.len()).collect() } else { vec![0, rows.len() / 4, rows.len() / 2, (rows.len() * 3) / 4, rows.len() - 1] };
            let mut axis = div().flex().justify_between().items_center().pt(px(3.)).text_size(px(10.)).text_color(muted());
            for idx in ticks { axis = axis.child(div().child(rows.get(idx).map(|r| r.day.get(5..).unwrap_or(&r.day).to_owned()).unwrap_or_default())); }
            chart = chart.child(axis);
            // Reserve the hint row even when empty: hovering must not change the
            // card height or shift the sections below it.
            let hint = self.trend_hover.and_then(|i| tooltips.get(i));
            chart = chart.child(
                div().h(px(17.)).w_full().overflow_hidden().whitespace_nowrap().text_ellipsis()
                    .text_size(px(11.)).text_color(muted())
                    .when_some(hint, |row, text| row.child(text.clone())),
            );
            if self.trend_metric == TrendMetric::Cost {
                let legend = div().flex().flex_wrap().items_center().gap(px(10.)).text_size(px(10.5)).text_color(muted())
                    .child(format!("? · {}", u("config.usage.dashboard.unpriced")))
                    .child(format!("▲ · {}", u("config.usage.cost.partial-legend")))
                    .child(format!("— · {}", u("config.usage.cost.zero")));
                chart = chart.child(legend);
            }
        }
        card().flex().flex_col().gap(px(8.)).child(header).child(chart)
    }

    fn rankings(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let include_cache = self.include_cache;
        let mut project_rows: Vec<(String, String, u64, Option<f64>, u64, Totals)> = Vec::new();
        if let Some(details) = self.summary.as_ref().and_then(|s| s.details.as_ref()) {
            for p in &details.projects {
                if let Some(selected) = self.project_filter.as_deref() && selected != p.id { continue; }
                project_rows.push((p.id.clone(), p.name.clone(), display_tokens(&p.totals, include_cache), p.cost_cny, p.unpriced_models, p.totals));
            }
        }
        project_rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        project_rows.truncate(5);
        let mut model_map: BTreeMap<String, (u64, Option<f64>, u64, Totals)> = BTreeMap::new();
        if let Some(breakdown) = &self.breakdown_scope {
            for m in &breakdown.models {
                let entry = model_map.entry(m.model.clone()).or_insert((0, None, 0, Totals::default()));
                entry.0 = entry.0.saturating_add(display_tokens(&m.totals, include_cache));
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

    fn heatmap_card(&mut self, _w: &Window, cx: &mut Context<Self>) -> Div {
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
            let mut grid = div().flex().flex_col().gap(px(2.)).w_full();
            for weekday in 0..7 {
                let mut row = div().flex().items_center().gap(px(2.)).w_full()
                    .child(div().w(px(22.)).flex_none().text_size(px(10.5)).text_color(muted()).child(weekday_label(weekday)));
                for hour in 0..24 {
                    let value = cells.get(weekday * 24 + hour).map(|c| if self.include_cache { c.total } else { c.without_cache }).unwrap_or(0);
                    let level = if value == 0 || max == 0 { 0 } else { ((4.0 * (value as f64 / max as f64).sqrt()).ceil() as u8).clamp(1, 4) };
                    let label = format!("{} {:02}:00 · {} · {}", weekday_label(weekday), hour, full(value), u("config.usage.heatmap.token-unit"));
                    row = row.child(div().id(("usage-heat-hour", weekday * 24 + hour)).aria_label(label).flex_1().min_w(px(5.)).h(px(12.)).rounded(px(2.)).bg(chart_heat_color(level)));
                }
                grid = grid.child(row);
            }
            body = body.child(grid);
            let hottest = cells.iter().enumerate().max_by_key(|(_, c)| if self.include_cache { c.total } else { c.without_cache }).filter(|(_, c)| (if self.include_cache { c.total } else { c.without_cache }) > 0).map(|(i, _)| i);
            let peak_text = hottest.map(|i| uf("config.usage.dashboard.busiest", &[("slot", format!("{} {:02}:00", weekday_label(i / 24), i % 24))])).unwrap_or_else(|| u("config.usage.trend.empty"));
            let mut legend = div().flex().items_center().gap(px(3.));
            legend = legend.child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.heatmap.less")));
            for level in 0..5u8 { legend = legend.child(div().size(px(10.)).rounded(px(2.)).bg(chart_heat_color(level))); }
            legend = legend.child(div().text_size(px(10.5)).text_color(muted()).child(u("config.usage.heatmap.more")));
            body = body.child(div().flex().items_center().justify_between().gap(px(8.)).child(div().text_size(px(11.)).text_color(muted()).child(peak_text)).child(legend));
        } else {
            match &self.heatmap {
                None => { body = body.child(div().text_size(px(12.)).text_color(muted()).child(u("config.usage.heatmap.empty"))); }
                Some(heat) => {
                    if heat.active_days == 0 { body = body.child(div().text_size(px(12.)).text_color(muted()).child(u("config.usage.heatmap.empty"))); }
                    let mut grid = div().id("usage-heat-yearly").flex().items_start().gap(px(2.)).overflow_x_scroll();
                    let mut labels = div().flex().flex_col().gap(px(2.)).mr(px(2.));
                    for weekday in 0..7 { labels = labels.child(div().h(px(8.)).text_size(px(9.)).text_color(muted()).child(weekday_label(weekday).chars().next().map(|c| c.to_string()).unwrap_or_default())); }
                    grid = grid.child(labels);
                    for week in &heat.weeks {
                        let mut col = div().flex().flex_col().gap(px(2.));
                        for cell in week {
                            let level = cell.as_ref().map(|c| c.level).unwrap_or(0);
                            let color = if cell.is_none() { chart_empty().alpha(0.35) } else { chart_heat_color(level) };
                            col = col.child(div().size(px(8.)).rounded(px(2.)).bg(color));
                        }
                        grid = grid.child(col);
                    }
                    body = body.child(grid);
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
            SessionSort::Token => compact(display_tokens(&row.totals, self.include_cache)),
            SessionSort::Cost => cost_text(&row.totals, row.cost_cny, row.unpriced_models),
            SessionSort::Active => duration_text(row.active_seconds),
        }
    }

    fn sessions_card(&mut self, _w: &Window, cx: &mut Context<Self>) -> Div {
        let needle = self.session_search.read(cx).query().trim().to_lowercase();
        let mut rows: Vec<DetailSession> = self.summary.as_ref().and_then(|s| s.details.as_ref()).map(|d| d.session_ranks.clone()).unwrap_or_default();
        if !needle.is_empty() {
            rows.retain(|r| [r.title.as_str(), r.id.as_str(), r.project_name.as_str()].into_iter().any(|v| v.to_lowercase().contains(&needle)) || r.models.iter().any(|m| m.to_lowercase().contains(&needle)));
        }
        let sort = self.session_sort;
        let include_cache = self.include_cache;
        rows.sort_by(|a, b| {
            let primary = match sort {
                SessionSort::Token => display_tokens(&b.totals, include_cache).cmp(&display_tokens(&a.totals, include_cache)),
                SessionSort::Cost => b.cost_cny.unwrap_or(-1.0).partial_cmp(&a.cost_cny.unwrap_or(-1.0)).unwrap_or(std::cmp::Ordering::Equal),
                SessionSort::Active => b.active_seconds.partial_cmp(&a.active_seconds).unwrap_or(std::cmp::Ordering::Equal),
            };
            primary.then_with(|| display_tokens(&b.totals, include_cache).cmp(&display_tokens(&a.totals, include_cache)))
        });
        let total = rows.len();
        let limit = if self.session_expanded { 100 } else { 8 };
        rows.truncate(limit);
        let mut head = div().flex().items_center().flex_wrap().justify_between().gap(px(6.)).w_full()
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.top-sessions")));
        let mut sorts = div().flex().items_center().gap(px(2.)).p(px(2.)).rounded(px(8.)).bg(rgb(0xeef3f8));
        for (i, sort) in SessionSort::ALL.iter().enumerate() {
            let sort = *sort;
            sorts = sorts.child(tab_button(("usage-session-sort", i), u(sort.label()), self.session_sort == sort).on_click(cx.listener(move |this, _, _, cx| this.set_session_sort(sort, cx))));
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
        card_ = card_.child(list);
        if total > 8 {
            let key = if self.session_expanded { "config.usage.dashboard.show-less" } else { "config.usage.dashboard.sessions-more" };
            card_ = card_.child(button("usage-session-more", u(key), false, true).on_click(cx.listener(|this, _, _, cx| { this.session_expanded = !this.session_expanded; cx.notify(); })));
        }
        card_
    }

    fn activity_card(&mut self, _w: &Window, cx: &mut Context<Self>, skills: bool) -> Div {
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
        for row in summary.top.iter().take(show) {
            let ratio = if max_calls > 0 { (row.calls as f32 / max_calls as f32).clamp(0.0, 1.0) } else { 0.0 };
            list = list.child(div().flex().items_center().gap(px(6.)).h(px(24.)).text_size(px(11.5))
                .child(div().flex_1().min_w_0().text_ellipsis().child(row.name.clone()))
                .child(div().w(px(58.)).h(px(6.)).rounded_full().bg(chart_empty()).child(div().h_full().rounded_full().bg(chart_accent()).w(gpui::relative(ratio))))
                .child(div().w(px(38.)).text_right().text_color(ink()).child(compact(row.calls)))
                .child(div().w(px(68.)).text_right().text_size(px(10.)).text_color(muted()).text_ellipsis().child(uf("config.usage.dashboard.session-count", &[("count", full(row.sessions))]))));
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
        let mut hrow = div().flex().items_center().h(px(30.)).border_b_1().border_color(line()).text_size(px(10.5)).text_color(muted()).min_w_0();
        for (i, (key, _right)) in header_keys.iter().enumerate() {
            let text = u(key);
            if i == 0 {
                hrow = hrow.child(div().id("usage-daily-sort").role(Role::Button).tab_index(0).w(px(92.)).flex().items_center().gap(px(3.)).cursor_pointer().on_click(cx.listener(|this, _, _, cx| { this.daily_desc = !this.daily_desc; cx.notify(); }))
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
                let empty = total_with_cache(&row.totals) == 0 && row.totals.conversation_count == 0;
                let rate = cache_rate(&row.totals);
                let cells = [
                    full(display_tokens(&row.totals, include_cache)),
                    full(row.totals.input_tokens.saturating_add(row.totals.cache_creation_input_tokens)),
                    full(row.totals.output_tokens),
                    full(row.totals.cached_input_tokens),
                    rate.map(share_pct).unwrap_or_else(|| "—".into()),
                    full(row.sessions),
                    if empty { "—".into() } else { cost_text(&row.totals, row.cost_cny, row.unpriced_models) },
                ];
                let mut line = div().flex().items_center().h(px(29.)).border_b_1().border_color(rgb(0xeef2f6)).text_size(px(11.)).text_color(if empty { faint() } else { ink() })
                    .child(div().w(px(92.)).text_size(px(11.)).text_color(muted()).child(row.day.clone()));
                for cell in cells { line = line.child(div().flex_1().text_right().text_ellipsis().child(if empty { "—".into() } else { cell })); }
                body = body.child(line);
            }
        }
        let table = div().w_full().min_w(px(if narrow { 720. } else { 0. })).flex().flex_col().child(hrow).child(body);
        card().flex().flex_col().gap(px(6.)).child(head).child(div().id("usage-daily-scroll").w_full().max_h(px(330.)).overflow_scroll().child(table))
    }
}
impl Usage {
    fn price_field(label_key: &'static str, field: Entity<input::TextInput>, width: f32) -> Div {
        div().flex().flex_col().gap(px(2.)).min_w_0()
            .child(div().text_size(px(10.5)).text_color(muted()).child(u(label_key)))
            .child(div().w(px(width)).h(px(28.)).rounded(px(6.)).border_1().border_color(line()).bg(rgb(0xffffff)).child(field))
    }

    fn open_price_form(&mut self, index: Option<usize>, model: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.pricing_open = true;
        self.price_editing = Some(index.unwrap_or(usize::MAX));
        let row = index.and_then(|i| self.prices.get(i).cloned());
        self.set_text(&self.price_model, model.as_deref().or(row.as_ref().map(|r| r.model.as_str())).unwrap_or(""), w, cx);
        self.set_text(&self.price_effective, row.as_ref().map(|r| r.effective_from.as_str()).unwrap_or(""), w, cx);
        self.set_text(&self.price_input, &row.as_ref().map(|r| r.input.to_string()).unwrap_or_default(), w, cx);
        self.set_text(&self.price_cached, &row.as_ref().map(|r| r.cached.to_string()).unwrap_or_default(), w, cx);
        self.set_text(&self.price_write, &row.as_ref().and_then(|r| r.cached_write).map(|v| v.to_string()).unwrap_or_default(), w, cx);
        self.set_text(&self.price_output, &row.as_ref().map(|r| r.output.to_string()).unwrap_or_default(), w, cx);
        cx.notify();
    }

    fn parse_rate(field: &Entity<input::TextInput>, cx: &Context<Self>, required: bool) -> Result<Option<f64>, ()> {
        let text = field.read(cx).query().trim().to_owned();
        if text.is_empty() { return if required { Err(()) } else { Ok(None) }; }
        let value = text.parse::<f64>().map_err(|_| ())?;
        if !value.is_finite() || !(0.0..=1_000_000.0).contains(&value) { return Err(()); }
        Ok(Some(value))
    }

    fn save_price_form(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.price_editing else { return; };
        let model = self.price_model.read(cx).query().trim().to_owned();
        let effective = self.price_effective.read(cx).query().trim().to_owned();
        let blank = [&self.price_input, &self.price_cached, &self.price_output].iter().all(|f| f.read(cx).query().trim().is_empty());
        if blank {
            if editing != usize::MAX {
                let mut next = self.prices.clone();
                if editing < next.len() { next.remove(editing); }
                self.commit_prices(next, cx);
            } else {
                self.price_editing = None;
                cx.notify();
            }
            return;
        }
        let input = match Self::parse_rate(&self.price_input, cx, true) { Ok(Some(v)) => v, _ => { self.message = Some(u("config.usage.dashboard.price-invalid")); cx.notify(); return; } };
        let cached = match Self::parse_rate(&self.price_cached, cx, true) { Ok(Some(v)) => v, _ => { self.message = Some(u("config.usage.dashboard.price-invalid")); cx.notify(); return; } };
        let output = match Self::parse_rate(&self.price_output, cx, true) { Ok(Some(v)) => v, _ => { self.message = Some(u("config.usage.dashboard.price-invalid")); cx.notify(); return; } };
        let write = match Self::parse_rate(&self.price_write, cx, false) { Ok(v) => v, Err(_) => { self.message = Some(u("config.usage.dashboard.price-invalid")); cx.notify(); return; } };
        let row = husage::PriceVersion { model, effective_from: effective, input, cached, cached_write: write, output };
        let mut next = self.prices.clone();
        if editing == usize::MAX { next.push(row); } else if editing < next.len() { next[editing] = row; } else { next.push(row); }
        self.commit_prices(next, cx);
    }

    fn commit_prices(&mut self, next: Vec<husage::PriceVersion>, cx: &mut Context<Self>) {
        let validated = match husage::validate_prices(&next) {
            Ok(validated) => validated,
            Err(error) => { self.message = Some(error.message().to_owned()); cx.notify(); return; }
        };
        let Some(store) = self.store.clone() else { return; };
        if let Err(error) = store.update(|data| { data.prices = validated.clone(); Ok(()) }) {
            self.message = Some(error.message().to_owned());
            cx.notify();
            return;
        }
        self.price_editing = None;
        self.reload_queries(cx);
        self.message = Some(u("config.usage.dashboard.price-saved"));
        cx.notify();
    }

    fn delete_price(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut next = self.prices.clone();
        if index < next.len() { next.remove(index); self.commit_prices(next, cx); }
    }

    fn pricing_card(&mut self, _w: &Window, cx: &mut Context<Self>) -> Div {
        let mut wrapper = card();
        let header = div().id("usage-pricing-toggle").role(Role::Button).tab_index(0).cursor_pointer()
            .flex().items_center().justify_between().gap(px(8.))
            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.dashboard.pricing")))
            .child(div().text_size(px(11.)).text_color(muted()).child(u("config.usage.dashboard.price-unit")))
            .on_click(cx.listener(|this, _, _, cx| { this.pricing_open = !this.pricing_open; cx.notify(); }));
        wrapper = wrapper.child(header);
        if !self.pricing_open { return wrapper; }
        let mut inner = div().flex().flex_col().gap(px(6.)).mt(px(8.)).w_full();
        let help_key = if self.models.is_empty() && self.prices.is_empty() { "config.usage.dashboard.price-no-models" } else { "config.usage.dashboard.price-help" };
        inner = inner.child(div().text_size(px(11.5)).text_color(muted()).child(u(help_key)));
        if !self.prices.is_empty() {
            let mut table = div().id("usage-price-table").flex().flex_col().gap(px(2.)).w_full().overflow_x_scroll();
            let hdr = div().flex().items_center().gap(px(6.)).h(px(24.)).text_size(px(10.5)).text_color(muted())
                .child(div().w(px(180.)).child(u("config.usage.dashboard.model")))
                .child(div().w(px(92.)).child(u("config.usage.dashboard.price-effective")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.input-no-cache")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.cache-read")))
                .child(div().w(px(76.)).text_right().child(u("config.usage.dashboard.price-cached-write")))
                .child(div().w(px(70.)).text_right().child(u("config.usage.table.output")))
                .child(div().w(px(160.)));
            table = table.child(hdr);
            for (i, row) in self.prices.clone().iter().enumerate() {
                let effective = if row.effective_from.is_empty() { u("config.usage.dashboard.price-always") } else { row.effective_from.clone() };
                let write = row.cached_write.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
                let line = div().flex().items_center().gap(px(6.)).min_h(px(28.)).border_t_1().border_color(rgb(0xeef2f6)).text_size(px(11.)).w_full()
                    .child(div().w(px(180.)).text_ellipsis().font_weight(gpui::FontWeight::SEMIBOLD).child(row.model.clone()))
                    .child(div().w(px(92.)).text_size(px(10.5)).text_color(muted()).child(effective))
                    .child(div().w(px(76.)).text_right().child(row.input.to_string()))
                    .child(div().w(px(76.)).text_right().child(row.cached.to_string()))
                    .child(div().w(px(76.)).text_right().child(write))
                    .child(div().w(px(70.)).text_right().child(row.output.to_string()))
                    .child(div().w(px(160.)).flex().gap(px(4.)).items_center()
                        .child(button(("usage-price-edit", i), tr("编辑").to_owned(), false, true).on_click(cx.listener(move |this, _, w, cx| this.open_price_form(Some(i), None, w, cx))))
                        .child(button(("usage-price-delete", i), tr("删除").to_owned(), false, true).on_click(cx.listener(move |this, _, _, cx| this.delete_price(i, cx)))))
                    .child(button(("usage-price-add", i), u("config.usage.dashboard.price-add-version"), false, true).on_click(cx.listener(move |this, _, w, cx| { let model = this.prices.get(i).map(|r| r.model.clone()); this.open_price_form(None, model, w, cx); })));
                table = table.child(line);
            }
            inner = inner.child(table);
        }
        inner = inner.child(div().text_size(px(11.)).text_color(muted()).child(u("config.usage.dashboard.price-cached-write-help")).child(" ").child(u("config.usage.dashboard.price-version-help")));
        if self.price_editing.is_some() {
            let mut form = div().flex().flex_wrap().items_end().gap(px(6.)).pt(px(4.));
            form = form.child(Self::price_field("config.usage.dashboard.model", self.price_model.clone(), 150.))
                .child(Self::price_field("config.usage.dashboard.price-effective", self.price_effective.clone(), 96.))
                .child(Self::price_field("config.usage.dashboard.input-no-cache", self.price_input.clone(), 64.))
                .child(Self::price_field("config.usage.dashboard.cache-read", self.price_cached.clone(), 64.))
                .child(Self::price_field("config.usage.dashboard.price-cached-write", self.price_write.clone(), 64.))
                .child(Self::price_field("config.usage.table.output", self.price_output.clone(), 64.))
                .child(button("usage-price-save", u("config.usage.dashboard.price-save"), true, true).on_click(cx.listener(|this, _, _, cx| this.save_price_form(cx))))
                .child(button("usage-price-cancel", tr("取消").to_owned(), false, true).on_click(cx.listener(|this, _, _, cx| { this.price_editing = None; cx.notify(); })));
            inner = inner.child(form);
        } else {
            inner = inner.child(button("usage-price-new", u("config.usage.dashboard.price-add-version"), false, true).on_click(cx.listener(|this, _, w, cx| this.open_price_form(None, None, w, cx))));
        }
        wrapper.child(inner)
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
            Err(error) => { self.message = Some(error.message()); cx.notify(); return; },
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
        let meta = match std::fs::metadata(&path) { Ok(meta) => meta, Err(error) => { self.message = Some(error.to_string()); cx.notify(); return; } };
        if meta.len() > 16 * 1024 * 1024 {
            self.import_preview = None; self.import_text = None;
            self.import_error = Some(u("config.usage.dashboard.import-invalid"));
            self.message = Some(u("config.usage.dashboard.import-invalid"));
            cx.notify(); return;
        }
        let bytes = match std::fs::read(&path) { Ok(bytes) => bytes, Err(error) => { self.message = Some(error.to_string()); cx.notify(); return; } };
        let text = match String::from_utf8(bytes) { Ok(text) => text, Err(_) => { self.import_preview = None; self.import_text = None; self.import_error = Some(u("config.usage.dashboard.import-invalid")); self.message = Some(u("config.usage.dashboard.import-invalid")); cx.notify(); return; } };
        let Some(store) = self.store.clone() else { return; };
        match husage::exchange::preview_import(&store, &text) {
            Ok(preview) => { self.import_text = Some(text); self.import_preview = Some(preview); self.import_error = None; }
            Err(error) => { self.import_preview = None; self.import_text = Some(text); self.import_error = Some(error.message()); }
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
                self.reload_queries(cx);
            }
            Err(error) => { self.import_error = Some(error.message()); self.message = Some(error.message()); }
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
        if let Some(error) = &self.import_error {
            body = body.child(div().text_size(px(11.5)).text_color(rgb(0xb42318)).child(error.clone()));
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

    fn modal_card(&mut self, _w: &Window, cx: &mut Context<Self>, granularity: ModalGranularity) -> Div {
        let mut head = div().flex().items_center().justify_between().flex_wrap().gap(px(6.))
            .child(div().text_size(px(16.)).font_weight(gpui::FontWeight::SEMIBOLD).child(u("config.usage.trend.modal-eyebrow")));
        let mut buttons = div().flex().items_center().gap(px(3.)).p(px(2.)).rounded(px(8.)).bg(rgb(0xeef3f8));
        for (i, (g, key)) in [(ModalGranularity::HalfHour, "config.usage.trend.granularity-30m"), (ModalGranularity::Day, "config.usage.trend.granularity-day"), (ModalGranularity::Month, "config.usage.trend.granularity-month")].into_iter().enumerate() {
            let g = g;
            buttons = buttons.child(tab_button(("usage-modal-gran", i), u(key), granularity == g).on_click(cx.listener(move |this, _, _, cx| { this.modal = Some(g); this.load_hourly_if_needed(cx); cx.notify(); })));
        }
        head = head.child(buttons).child(button("usage-modal-close", u("config.usage.trend.close"), false, true).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))));
        let rows: Vec<(String, u64, u64, u64, u64)> = match granularity {
            ModalGranularity::HalfHour => self.hourly.as_ref().map(|h| h.rows.iter().map(|r| {
                let total = if r.totals.billable_total_tokens != 0 { r.totals.billable_total_tokens } else { r.totals.total_tokens };
                (r.hour.get(11..16).unwrap_or(&r.hour).to_owned(), total, r.totals.input_tokens, 0, r.totals.output_tokens)
            }).collect()).unwrap_or_default(),
            ModalGranularity::Day => self.daily.as_ref().map(|d| d.rows.iter().rev().take(90).collect::<Vec<_>>().into_iter().rev().map(|r| {
                let total = total_with_cache(&r.totals);
                (r.day.get(5..).unwrap_or(&r.day).to_owned(), total, r.totals.input_tokens, r.totals.cached_input_tokens, r.totals.output_tokens)
            }).collect()).unwrap_or_default(),
            ModalGranularity::Month => {
                let mut months: std::collections::BTreeMap<String, (u64, u64, u64, u64)> = std::collections::BTreeMap::new();
                if let Some(daily) = &self.daily {
                    for r in &daily.rows {
                        let key = r.day.get(..7).unwrap_or(&r.day).to_owned();
                        let entry = months.entry(key).or_default();
                        entry.0 = entry.0.saturating_add(total_with_cache(&r.totals));
                        entry.1 = entry.1.saturating_add(r.totals.input_tokens);
                        entry.2 = entry.2.saturating_add(r.totals.cached_input_tokens);
                        entry.3 = entry.3.saturating_add(r.totals.output_tokens);
                    }
                }
                months.into_iter().map(|(m, (t, i, c, o))| (m, t, i, c, o)).collect()
            }
        };
        let max = rows.iter().map(|r| r.1).max().unwrap_or(0);
        let mut body = div().flex().flex_col().gap(px(8.)).w_full();
        if rows.is_empty() { body = body.child(div().text_size(px(12.)).text_color(muted()).child(u(if granularity == ModalGranularity::HalfHour { "config.usage.trend.empty-hourly" } else { "config.usage.trend.empty" }))); }
        else {
            let mut bars = div().h(px(86.)).flex().items_end().gap(px(2.)).w_full();
            for (_, total, ..) in &rows {
                let h = if max > 0 { ((*total as f64 / max as f64) * 86.0).max(if *total > 0 { 2.0 } else { 1.0 }) as f32 } else { 1.0 };
                bars = bars.child(div().flex_1().min_w_0().h(px(h)).rounded(px(2.)).bg(if *total > 0 { chart_accent() } else { chart_empty() }));
            }
            body = body.child(bars);
            let mut axis = div().flex().justify_between().text_size(px(10.)).text_color(muted());
            for idx in [0usize, rows.len() / 2, rows.len().saturating_sub(1)] { if let Some((label, ..)) = rows.get(idx) { axis = axis.child(div().child(label.clone())); } }
            body = body.child(axis);
        }
        let totals = self.summary.as_ref().map(|s| s.totals.totals).unwrap_or_default();
        let active_days = self.daily.as_ref().map(|d| d.rows.iter().filter(|r| active_day(r)).count()).unwrap_or(0);
        let total_display = display_tokens(&totals, self.include_cache);
        let stats = div().flex().flex_wrap().gap(px(14.)).text_size(px(11.5)).text_color(muted())
            .child(div().child(format!("{}: {}", u("config.usage.dashboard.total-with-cache"), compact(total_display))))
            .child(div().child(format!("{}: {}", u("config.usage.trend.stat-conversations"), full(totals.conversation_count))))
            .child(div().child(format!("{}: {}", u("config.usage.trend.stat-active-days"), active_days.to_string())));
        card().flex().flex_col().gap(px(8.)).child(head).child(div().text_size(px(11.5)).text_color(muted()).child(u("config.usage.trend.modal-desc"))).child(stats).child(body)
    }

    fn load_hourly_if_needed(&mut self, _cx: &mut Context<Self>) {
        if self.hourly.is_some() { return; }
        let Some(day) = self.modal_day() else { return; };
        if let Some(store) = self.store.clone() && let Ok(data) = store.load() && let Ok(spec) = self.make_spec() {
            self.hourly_day = Some(day.clone());
            self.hourly = query::hourly(&data, &spec, &day).ok();
        }
    }
}