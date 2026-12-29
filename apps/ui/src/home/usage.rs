//! Local AI CLI usage page. State, data loading and controls live here; the
//! pure formatting helpers are in format.rs.
use super::*;
use highlighter_host::settings;
use highlighter_host::usage as husage;
use husage::query::{self, BreakdownPayload, DailyPayload, DetailProject, HeatmapPayload, HourlyPayload, SessionSort, SummaryPayload};
use husage::{Period, QuerySpec, RangeError, SourceState, SourceStatus, TimeZone, Totals};
use husage::Source as UsageSource;
use std::time::{Duration, Instant};

mod format;
mod jobs;
mod queries;
mod view;

const RANGE_INVALID: &str = "config.usage.range.invalid";
const RANGE_ORDER: &str = "config.usage.range.order";
const RANGE_FUTURE: &str = "config.usage.range.future";
const RANGE_SPAN: &str = "config.usage.range.span";

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrendMetric { Token, Output, Records, Sessions, Cost, Active }

impl TrendMetric {
    const ALL: [Self; 6] = [Self::Token, Self::Output, Self::Records, Self::Sessions, Self::Cost, Self::Active];
    fn label(self) -> &'static str {
        match self {
            Self::Token => "config.usage.dashboard.token",
            Self::Output => "config.usage.dashboard.output",
            Self::Records => "config.usage.dashboard.records",
            Self::Sessions => "config.usage.dashboard.sessions",
            Self::Cost => "config.usage.dashboard.cost",
            Self::Active => "config.usage.dashboard.active",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeatView { Hourly, Yearly }

fn session_label(sort: SessionSort) -> &'static str {
    match sort {
        SessionSort::Token => "config.usage.dashboard.token",
        SessionSort::Cost => "config.usage.dashboard.cost",
        SessionSort::Active => "config.usage.dashboard.active",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewState { Loading, Disabled, LoadError, Ok, Empty, Absent, Unreadable, Error, Scanning }

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModalGranularity { Hour, Day, Month }

#[derive(Clone, Copy, Default)]
struct PriceErrors {
    model: bool,
    effective: bool,
    input: bool,
    cached: bool,
    write: bool,
    output: bool,
    duplicate: bool,
    limit: bool,
}

impl PriceErrors {
    fn any(self) -> bool {
        self.model || self.effective || self.input || self.cached || self.write
            || self.output || self.duplicate || self.limit
    }
    fn clear(&mut self) { *self = Self::default(); }
}

#[derive(Clone, Copy)]
struct TrendGuide {
    from: (f32, f32),
    to: (f32, f32),
    at: Instant,
}

struct TrendDetail {
    granularity: ModalGranularity,
    day: String,
    // Offset from the latest day, in pages of at most 90 days.
    page: usize,
    hours: Option<HourlyPayload>,
    return_focus: FocusHandle,
}

const TREND_PAGE_DAYS: usize = 90;
const AUTO_INTERVALS: [u64; 4] = [60_000, 300_000, 900_000, 0];

pub(super) struct Usage {
    store: Option<husage::Store>,
    enabled: bool,
    loaded: bool,
    load_error: Option<String>,
    visible: bool,
    scanning: bool,
    scan_progress: Option<husage::ScanProgress>,
    scan_generation: u64,
    scan_task: Option<gpui::Task<()>>,
    auto_task: Option<gpui::Task<()>>,
    auto_generation: u64,
    auto_interval_ms: u64,
    last_auto_request: Option<Instant>,
    message: Option<String>,
    period: Period,
    period_before_custom: Period,
    custom_from: Entity<input::TextInput>,
    custom_to: Entity<input::TextInput>,
    custom_range: Option<(String, String)>,
    custom_error: Option<&'static str>,
    source_filter: Option<UsageSource>,
    model_filter: Option<String>,
    project_filter: Option<String>,
    project_label: String,
    filters: filter_popup::Picker,
    include_cache: bool,
    trend_metric: TrendMetric,
    trend_hover: Option<usize>,
    guide: std::cell::Cell<Option<TrendGuide>>,
    trend_cursor: Option<usize>,
    trend_focus: FocusHandle,
    heat_focus: FocusHandle,
    heat_cursor: Option<usize>,
    heat_hover: Option<usize>,
    heat_scroll: gpui::ScrollHandle,
    heat_drag: Option<f32>,
    expand_focus: FocusHandle,
    dialog_focus: FocusHandle,
    close_focus: FocusHandle,
    heat_view: HeatView,
    daily_desc: bool,
    daily_scroll: gpui::ScrollHandle,
    daily_drag: Option<f32>,
    daily_bar_hover: bool,
    session_sort: SessionSort,
    session_search: Entity<input::TextInput>,
    session_expanded: bool,
    skills_expanded: bool,
    tools_expanded: bool,
    summary: Option<SummaryPayload>,
    daily: Option<DailyPayload>,
    breakdown_scope: Option<BreakdownPayload>,
    heatmap: Option<HeatmapPayload>,
    modal: Option<TrendDetail>,
    trail: motion::Trail,
    waiting: motion::Waiting,
    sorted: motion::Pulse,
    sessions_changed: motion::Pulse,
    price_receipt: motion::Receipt,
    price_save_error: Option<String>,
    folded_sources: motion::Fold,
    folded_prices: motion::Fold,
    queries: queries::Queue,
    jobs: jobs::Jobs,
    snapshot_error: Option<String>,
    hourly_generation: u64,
    sources: Vec<SourceStatus>,
    last_scan_at: Option<i64>,
    db_size_bytes: u64,
    models: Vec<String>,
    projects: Vec<DetailProject>,
    sources_open: bool,
    pricing_open: bool,
    scroll: gpui::ScrollHandle,
    hit: Option<search::Highlight>,
    prices: Vec<husage::PriceVersion>,
    snapshots: Vec<husage::exchange::SnapshotMeta>,
    import_text: Option<String>,
    import_preview: Option<husage::exchange::ImportPreview>,
    import_error: Option<String>,
    price_editing: Option<usize>,
    price_origin: Option<husage::PriceVersion>,
    price_removal: Option<husage::PriceVersion>,
    price_cancel_focus: FocusHandle,
    price_delete_return: Option<usize>,
    price_errors: PriceErrors,
    price_model: Entity<input::TextInput>,
    price_effective: Entity<input::TextInput>,
    price_input: Entity<input::TextInput>,
    price_cached: Entity<input::TextInput>,
    price_write: Entity<input::TextInput>,
    price_output: Entity<input::TextInput>,
}

impl Usage {
    pub(super) fn save_receipt(&self) -> Option<&motion::Receipt> {
        self.pricing_open.then_some(&self.price_receipt)
    }

    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_dashboard(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.loaded = true;
        self.summary = Some(Default::default());
        self.pricing_open = true;
        self.prices = vec![husage::PriceVersion {
            model: "synthetic-long-model-".repeat(10),
            input: 1.5, output: 3., ..Default::default()
        }];
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let custom_from = input::field(cx, w, "开始日期", "YYYY-MM-DD", 10, String::new());
        custom_from.update(cx, |field, _| field.compact = true);
        let custom_to = input::field(cx, w, "结束日期", "YYYY-MM-DD", 10, String::new());
        custom_to.update(cx, |field, _| field.compact = true);
        let session_search = input::field(cx, w, "搜索标题、项目、模型或编号", "搜索标题、项目、模型或编号", 160, String::new());
        session_search.update(cx, |field, _| field.compact = true);
        cx.observe(&session_search, |_, _, cx| cx.notify()).detach();
        let price_model = input::field(cx, w, "模型", "模型", 256, String::new());
        let price_effective = input::field(cx, w, "生效日期", "YYYY-MM-DD", 10, String::new());
        let price_input = input::field(cx, w, "输入（非缓存）", "0", 16, String::new());
        let price_cached = input::field(cx, w, "缓存读取", "0", 16, String::new());
        let price_write = input::field(cx, w, "缓存写入", "可选", 16, String::new());
        let price_output = input::field(cx, w, "输出", "0", 16, String::new());
        for field in [&price_model, &price_effective, &price_input, &price_cached, &price_write, &price_output] {
            field.update(cx, |field, _| field.compact = true);
            cx.observe(field, |this: &mut Self, _, cx| {
                if this.price_errors.any() {
                    this.price_errors.clear();
                    this.price_save_error = None;
                    cx.notify();
                }
            }).detach();
        }
        // A date navigation button or an empty chart can disappear on refresh.
        // Keep the keyboard inside the dialog in that case.
        cx.on_focus_lost(w, |this, w, cx| {
            if this.visible && this.modal.is_some() {
                w.focus(&this.close_focus, cx);
            }
        }).detach();
        Self {
            store: None, enabled: false, loaded: false, load_error: None, visible: false, scanning: false,
            scan_progress: None, scan_generation: 0, scan_task: None, auto_task: None, auto_generation: 0,
            auto_interval_ms: 60_000, last_auto_request: None, message: None,
            period: Period::Last7, period_before_custom: Period::Last7,
            custom_from, custom_to, custom_range: None, custom_error: None,
            source_filter: None, model_filter: None, project_filter: None, project_label: String::new(),
            filters: filter_popup::Picker::new(w, cx), include_cache: true, trend_metric: TrendMetric::Token,
            trend_cursor: None,
            guide: Default::default(),
            trend_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            heat_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            heat_cursor: None, heat_hover: None, heat_scroll: gpui::ScrollHandle::new(), heat_drag: None,
            expand_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            dialog_focus: cx.focus_handle(),
            close_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            trend_hover: None, heat_view: HeatView::Hourly, daily_desc: true,
            daily_scroll: gpui::ScrollHandle::new(), daily_drag: None, daily_bar_hover: false,
            session_sort: SessionSort::Token,
            session_search, session_expanded: false, skills_expanded: false, tools_expanded: false,
            summary: None, daily: None, breakdown_scope: None, heatmap: None,
            waiting: Default::default(), sorted: Default::default(),
            sessions_changed: Default::default(), price_receipt: Default::default(),
            price_save_error: None,
            jobs: Default::default(),
            folded_sources: Default::default(), folded_prices: Default::default(),
            modal: None, trail: Default::default(), queries: Default::default(), snapshot_error: None, hourly_generation: 0, sources: Vec::new(), last_scan_at: None, db_size_bytes: 0,
            models: Vec::new(), projects: Vec::new(), sources_open: false, pricing_open: false,
            scroll: gpui::ScrollHandle::new(), hit: None, prices: Vec::new(), snapshots: Vec::new(), import_text: None,
            import_preview: None, import_error: None, price_editing: None,
            price_origin: None, price_removal: None, price_errors: PriceErrors::default(),
            price_cancel_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            price_delete_return: None,
            price_model, price_effective, price_input, price_cached, price_write, price_output,
        }
    }

    pub(super) fn enabled(&self) -> bool { self.enabled }
    pub(super) fn scroll_handle(&self) -> gpui::ScrollHandle { self.scroll.clone() }

    /// Ctrl+K only navigates and reveals an existing control. It never enables
    /// collection, clears data or changes a filter.
    pub(super) fn focus_hit(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.filters.close();
        self.dismiss_detail();
        self.hit = None;
        if matches!(name, "用量" | "用量统计") {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            w.refresh();
            return;
        }
        // Revealing an unavailable section must never opt in.
        let name = match (self.enabled, name) {
            (false, "刷新" | "覆盖状态" | "清除数据") => name,
            (false, _) => "开启统计",
            (true, "开启统计") => "数据来源与统计设置",
            _ => name,
        };
        if matches!(name, "模型单价") {
            self.pricing_open = true;
        }
        if matches!(name, "数据来源与统计设置" | "覆盖状态" | "开启统计" | "清除数据") {
            self.sources_open = true;
        }
        self.hit = Some(search::Highlight::new(name, Some(&self.scroll), cx));
        cx.notify();
        w.refresh();
    }

    fn tz() -> TimeZone { TimeZone::Local }
    fn now() -> i64 { husage::time::now_epoch() }

    fn make_spec(&self) -> Result<QuerySpec, RangeError> {
        let now = Self::now();
        let (from, to) = match self.period {
            Period::Custom => {
                let Some((from, to)) = self.custom_range.clone() else { return Err(RangeError::Invalid); };
                (Some(from), Some(to))
            }
            _ => (None, None),
        };
        let spec = QuerySpec {
            period: self.period, from, to, tz: Self::tz(), now,
            sources: self.source_filter.into_iter().collect(),
            model: self.model_filter.clone(), project: self.project_filter.clone(),
        };
        spec.range()?;
        Ok(spec)
    }

    fn fill_custom_inputs(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.custom_range.clone() {
            input::sync_text(&self.custom_from, &from, w, cx);
            input::sync_text(&self.custom_to, &to, w, cx);
        }
    }

    fn default_custom_range() -> (String, String) {
        let now = Self::now();
        let today = husage::time::today(Self::tz(), now);
        (husage::time::add_days(&today, -29), today)
    }

    fn change_filter(&mut self, cx: &mut Context<Self>) {
        // Leave controls available, but never label old totals with new filters.
        self.loaded = false;
        self.hit = None;
        self.reload_queries(cx);
    }

    fn state(&self) -> ViewState {
        if !self.enabled { return ViewState::Disabled; }
        if !self.loaded { return ViewState::Loading; }
        if self.load_error.is_some() { return ViewState::LoadError; }
        let Some(summary) = &self.summary else { return ViewState::Loading; };
        let billable = summary.totals.totals.billable_total_tokens;
        let states: Vec<SourceState> = self.sources.iter().map(|s| s.state).collect();
        if self.scanning && billable == 0 { return ViewState::Scanning; }
        if !states.is_empty() && states.iter().all(|s| *s == SourceState::Absent) { return ViewState::Absent; }
        if states.iter().any(|s| *s == SourceState::Error) && billable == 0 { return ViewState::Error; }
        if !states.is_empty() && states.iter().all(|s| *s == SourceState::Unreadable) { return ViewState::Unreadable; }
        if billable == 0 { return ViewState::Empty; }
        ViewState::Ok
    }

    pub(super) fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let store = husage::Store::default_store().ok();
        let enabled = settings::enabled(settings::USAGE);
        let root_changed = store.as_ref().map(|s| s.dir()) != self.store.as_ref().map(|s| s.dir());
        if self.visible && enabled == self.enabled && !root_changed && self.load_error.is_none() { return; }
        if root_changed || enabled != self.enabled {
            self.jobs.invalidate();
            self.stop_auto();
            self.scan_generation = self.scan_generation.wrapping_add(1);
            self.scan_task = None;
            self.scanning = false;
            self.scan_progress = None;
            self.last_auto_request = None;
            self.message = None;
            self.price_save_error = None;
            self.price_errors.clear();
            self.price_editing = None;
            self.price_origin = None;
            self.import_text = None;
            self.import_preview = None;
            self.import_error = None;
            self.forget_page();
        }
        if root_changed {
            self.model_filter = None;
            self.project_filter = None;
            self.project_label.clear();
        }
        self.store = store;
        self.enabled = enabled;
        self.visible = true;
        self.reload_queries(cx);
        if self.enabled {
            let auto_due = self.last_auto_request.is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
            if auto_due && !self.scanning { self.request_scan(w, cx); }
            self.schedule_auto(w, cx);
        }
        cx.notify();
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.price_removal = None;
        self.jobs.leave();
        self.forget_page();
        self.heat_drag = None;
        self.heat_hover = None;
        self.daily_drag = None;
        self.daily_bar_hover = false;
        self.price_receipt.clear();
        self.waiting = Default::default();
        self.trail.clear();
        self.stop_auto();
        self.filters.close();
        self.hit = None;
        cx.notify();
    }

    fn stop_auto(&mut self) {
        self.auto_generation = self.auto_generation.wrapping_add(1);
        self.auto_task = None;
    }

    fn schedule_auto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_auto();
        if !self.enabled || !self.visible || self.auto_interval_ms == 0 { return; }
        let generation = self.auto_generation;
        let timer = cx.background_executor().timer(Duration::from_millis(self.auto_interval_ms));
        self.auto_task = Some(cx.spawn_in(w, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.auto_generation != generation || !this.visible { return; }
                this.auto_tick(w, cx);
            });
        }));
    }

    fn auto_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.scanning { self.schedule_auto(w, cx); return; }
        let due = w.is_window_active() && self.last_auto_request.is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
        if due { self.request_scan(w, cx); } else { self.schedule_auto(w, cx); }
    }

    fn request_scan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.scanning || self.jobs.active() == Some(jobs::Operation::Clear) || !self.enabled || !self.visible { return; }
        let Some(store) = self.store.clone() else {
            self.message = Some(husage::StoreError::Io.message().to_owned());
            cx.notify();
            return;
        };
        self.scanning = true;
        self.last_auto_request = Some(Instant::now());
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let generation = self.scan_generation;
        self.message = None;
        self.scan_progress = Some(husage::ScanProgress { source: None, done: 0, total: 0 });
        let (progress_tx, progress_rx) = async_channel::unbounded::<husage::ScanProgress>();
        let scan_future = cx.background_spawn(async move {
            let env = husage::ScanEnv::from_process();
            let now = husage::time::now_epoch();
            let mut last_report = Instant::now() - Duration::from_secs(1);
            let mut progress = |p: husage::ScanProgress| {
                let now = Instant::now();
                if now.duration_since(last_report) >= Duration::from_millis(250) || p.done == p.total {
                    if progress_tx.try_send(p).is_ok() { last_report = now; }
                }
            };
            husage::scan_all(&store, &env, now, &mut progress)
        });
        cx.spawn_in(w, async move |this, cx| {
            while let Ok(progress) = progress_rx.recv().await {
                let _ = this.update_in(cx, |this, _w, cx| {
                    if this.scanning && this.scan_generation == generation {
                        this.scan_progress = Some(progress);
                        cx.notify();
                    }
                });
            }
        }).detach();
        self.scan_task = Some(cx.spawn_in(w, async move |this, cx| {
            let result = scan_future.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.scan_generation != generation { return; }
                this.scanning = false;
                this.scan_progress = None;
                match result {
                    Ok(reports) => {
                        let error = reports.iter().find_map(|r| r.error.clone());
                        if let Some(error) = error { this.message = Some(error); }
                    }
                    Err(error) => { this.message = Some(error.message().to_owned()); }
                }
                this.queries.invalidate_cache();
                this.reload_queries(cx);
                if this.visible { this.schedule_auto(w, cx); }
                cx.notify();
            });
        }));
        self.schedule_auto(w, cx);
        cx.notify();
    }

    fn enable(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !settings::set(settings::USAGE, true) {
            self.message = Some("无法保存用量统计授权".to_owned());
            cx.notify();
            return;
        }
        self.enabled = true;
        self.loaded = false;
        self.last_auto_request = None;
        self.reload_queries(cx);
        self.request_scan(w, cx);
        self.schedule_auto(w, cx);
        cx.notify();
    }

    fn select_period(&mut self, period: Period, w: &mut Window, cx: &mut Context<Self>) {
        if self.period == period { return; }
        if period == Period::Custom {
            self.period_before_custom = self.period;
            if self.custom_range.is_none() { self.custom_range = Some(Self::default_custom_range()); }
            self.custom_error = None;
            self.period = Period::Custom;
            self.fill_custom_inputs(w, cx);
        } else {
            self.period = period;
            self.custom_error = None;
        }
        self.filters.close();
        self.change_filter(cx);
        cx.notify();
    }

    fn apply_custom(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let from = self.custom_from.read(cx).query().trim().to_owned();
        let to = self.custom_to.read(cx).query().trim().to_owned();
        let now = Self::now();
        match husage::time::resolve_period(Period::Custom, Some(&from), Some(&to), Self::tz(), now) {
            Ok(range) => {
                self.custom_range = Some((range.from, range.to));
                self.period = Period::Custom;
                self.custom_error = None;
                self.message = Some("已切换到自定义区间".to_owned());
                self.change_filter(cx);
            }
            Err(error) => {
                let (key, message) = match error {
                    RangeError::Invalid => (RANGE_INVALID, "请选择有效的开始与结束日期"),
                    RangeError::Order => (RANGE_ORDER, "开始日期不能晚于结束日期"),
                    RangeError::Future => (RANGE_FUTURE, "不能选择未来日期"),
                    RangeError::Span => (RANGE_SPAN, "区间跨度不能超过 800 天"),
                };
                self.custom_error = Some(key);
                self.message = Some(message.to_owned());
                self.period = Period::Last7;
                self.custom_range = None;
                self.change_filter(cx);
            }
        }
        cx.notify();
    }

    fn cancel_custom(&mut self, cx: &mut Context<Self>) {
        self.custom_range = None;
        self.custom_error = None;
        self.period = self.period_before_custom;
        self.change_filter(cx);
        cx.notify();
    }

    fn set_source(&mut self, source: Option<UsageSource>, cx: &mut Context<Self>) {
        self.source_filter = source;
        self.filters.close();
        self.change_filter(cx);
        cx.notify();
    }

    fn set_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        self.model_filter = model;
        self.filters.close();
        self.change_filter(cx);
        cx.notify();
    }

    fn set_project(&mut self, project: Option<(String, String)>, cx: &mut Context<Self>) {
        if let Some((id, name)) = project {
            self.project_filter = Some(id);
            self.project_label = name;
        } else {
            self.project_filter = None;
            self.project_label.clear();
        }
        self.filters.close();
        self.change_filter(cx);
        cx.notify();
    }

    fn set_interval(&mut self, ms: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.auto_interval_ms = ms;
        self.filters.close();
        self.schedule_auto(w, cx);
        cx.notify();
    }

    fn set_heat_view(&mut self, view: HeatView, cx: &mut Context<Self>) {
        if self.heat_view == view { return; }
        self.heat_view = view;
        self.heat_cursor = None;
        self.heat_drag = None;
        self.reload_queries(cx);
        if view != HeatView::Yearly { self.heatmap = None; }
        cx.notify();
    }

    fn set_session_sort(&mut self, sort: SessionSort, cx: &mut Context<Self>) {
        if self.session_sort == sort { return; }
        self.session_sort = sort;
        self.sessions_changed.start(cx);
        cx.notify();
    }
}

impl Render for Usage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state();
        let show_wait = self.waiting.visible(state == ViewState::Loading, cx);
        if state == ViewState::Disabled { return self.consent_page(w, cx); }
        if state == ViewState::Loading { return self.loading_page(w, cx, show_wait); }
        if state == ViewState::LoadError {
            let error = self.load_error_page(cx);
            return if let Some(hit) = &self.hit && hit.label() != "清除数据" {
                self.hit_wrap(&[hit.label()], error)
            } else { error };
        }
        div().child(self.dashboard_page(w, cx))
    }
}
