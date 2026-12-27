//! Query layer for the usage page. All bucket aggregation is in local calendar
//! days derived from UTC half-hour buckets; a project filter switches to the
//! detail index because the ledger has no project dimension.
use super::details::{ActivityRow, DetailStatus, SessionBucket};
use super::pricing::PriceTable;
use super::store::UsageData;
use super::time::{self, DayRange, Period, RangeError, TimeZone};
use super::types::{Bucket, Source, Totals};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Debug)]
pub struct QuerySpec {
    pub period: Period,
    pub from: Option<String>,
    pub to: Option<String>,
    pub tz: TimeZone,
    /// Empty means all sources.
    pub sources: Vec<Source>,
    pub model: Option<String>,
    pub project: Option<String>,
    pub now: i64,
}

impl QuerySpec {
    pub fn all(tz: TimeZone, now: i64) -> Self {
        Self { period: Period::Last7, from: None, to: None, tz, sources: Vec::new(), model: None, project: None, now }
    }
    pub fn range(&self) -> Result<DayRange, RangeError> {
        time::resolve_period(self.period, self.from.as_deref(), self.to.as_deref(), self.tz, self.now)
    }
    pub fn includes(&self, source: Source) -> bool {
        self.sources.is_empty() || self.sources.contains(&source)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PricedTotals {
    pub totals: Totals,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RollingWindowInfo {
    pub billable_total_tokens: u64,
    pub conversation_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rolling {
    pub last_7d: RollingWindowInfo,
    pub last_30d: RollingWindowInfo,
    pub avg_per_active_day: u64,
    pub active_days: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SummaryPayload {
    pub from: String,
    pub to: String,
    pub totals: PricedTotals,
    pub details: Option<DetailsSummary>,
    pub rolling: Rolling,
    pub price_version: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DetailProject {
    pub id: String,
    pub name: String,
    pub models: Vec<String>,
    pub first: i64,
    pub last: i64,
    pub totals: Totals,
    pub active_seconds: f64,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DetailSession {
    pub id: String,
    pub source: Source,
    pub title: String,
    pub project_name: String,
    pub models: Vec<String>,
    pub first: i64,
    pub last: i64,
    pub totals: Totals,
    pub active_seconds: f64,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSort { Token, Cost, Active }

struct Rank<'a> {
    id: &'a str,
    source: Source,
    totals: &'a Totals,
    cost: Option<f64>,
    active: f64,
}

impl Rank<'_> {
    fn compare(&self, other: &Self, sort: SessionSort, include_cache: bool) -> std::cmp::Ordering {
        let primary = match sort {
            SessionSort::Token => std::cmp::Ordering::Equal,
            SessionSort::Cost => other.cost.unwrap_or(-1.).total_cmp(&self.cost.unwrap_or(-1.)),
            SessionSort::Active => other.active.total_cmp(&self.active),
        };
        primary
            .then_with(|| other.totals.display_total(include_cache).cmp(&self.totals.display_total(include_cache)))
            .then_with(|| self.id.cmp(other.id))
            .then_with(|| self.source.cmp(&other.source))
    }
}

impl DetailSession {
    fn rank(&self) -> Rank<'_> {
        Rank { id: &self.id, source: self.source, totals: &self.totals, cost: self.cost_cny, active: self.active_seconds }
    }

    pub fn compare(&self, other: &Self, sort: SessionSort, include_cache: bool) -> std::cmp::Ordering {
        self.rank().compare(&other.rank(), sort, include_cache)
    }
}

impl SessionSort {
    pub const ALL: [Self; 3] = [Self::Token, Self::Cost, Self::Active];
}

#[derive(Clone, Debug, Default)]
pub struct ActivityItem {
    pub name: String,
    pub calls: u64,
    pub sessions: u64,
    pub last: i64,
    pub category: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ActivityCategory {
    pub name: String,
    pub calls: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ActivityWeek {
    pub start: String,
    pub calls: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default)]
pub struct ActivitySummary {
    pub calls: u64,
    pub sessions: u64,
    pub count: u64,
    pub top: Vec<ActivityItem>,
    pub categories: Vec<ActivityCategory>,
    pub weeks: Vec<ActivityWeek>,
}

#[derive(Clone, Debug, Default)]
pub struct DetailsSummary {
    pub status: DetailStatus,
    pub projects: Vec<DetailProject>,
    pub project_count: u64,
    pub session_count: u64,
    pub session_ranks: Vec<DetailSession>,
    pub median: u64,
    pub p90: u64,
    pub active_seconds: f64,
    pub skills: ActivitySummary,
    pub tools: ActivitySummary,
}

#[derive(Clone, Debug, Default)]
pub struct DailyRow {
    /// Local YYYY-MM-DD, YYYY-MM or YYYY-MM-DDTHH:00 for the requested series.
    pub day: String,
    pub totals: Totals,
    pub active_hours: u64,
    pub sessions: u64,
    pub active_seconds: f64,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeekdayHour {
    pub total: u64,
    pub without_cache: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DailyPayload {
    pub from: String,
    pub to: String,
    pub rows: Vec<DailyRow>,
    /// The full selection, even when the chart only displays its last 90 days.
    pub months: Vec<DailyRow>,
    pub weekday_hours: Vec<WeekdayHour>,
}

#[derive(Clone, Debug, Default)]
pub struct HourlyPayload {
    pub day: String,
    pub rows: Vec<DailyRow>,
}

#[derive(Clone, Debug, Default)]
pub struct BreakdownModel {
    pub source: Source,
    pub model: String,
    pub totals: Totals,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
    pub pricing: &'static str,
    pub share_pct: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BreakdownSource {
    pub source: Source,
    pub label: String,
    pub totals: Totals,
    pub share_pct: f64,
    pub model_count: u64,
    pub conversation_count: u64,
    pub models: Vec<BreakdownModel>,
}

#[derive(Clone, Debug, Default)]
pub struct BreakdownPayload {
    pub from: String,
    pub to: String,
    pub totals: PricedTotals,
    pub sources: Vec<BreakdownSource>,
    pub models: Vec<BreakdownModel>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeatCellModel {
    pub model: String,
    pub source: Source,
    pub total_tokens: u64,
    pub share_pct: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeatCell {
    pub day: String,
    pub value: u64,
    pub level: u8,
    pub total_tokens: u64,
    pub conversation_count: u64,
    pub models: Vec<HeatCellModel>,
    pub more_models: u64,
}

#[derive(Clone, Debug, Default)]
pub struct HeatmapPayload {
    pub from: String,
    pub to: String,
    pub active_days: u64,
    pub max: u64,
    /// Weeks of seven cells; future days are None.
    pub weeks: Vec<Vec<Option<HeatCell>>>,
}

struct ScopeRow<'a> {
    hour_start: i64,
    source: Source,
    model: &'a str,
    totals: &'a Totals,
}

fn scoped_ledger<'a>(data: &'a UsageData, spec: &QuerySpec, range: &DayRange) -> impl Iterator<Item = &'a Bucket> {
    data.buckets.iter().filter(move |row| {
        spec.includes(row.source) && range.contains_epoch(row.hour_start)
            && spec.model.as_deref().is_none_or(|model| row.model == model)
    })
}

fn scoped_sessions<'a>(data: &'a UsageData, spec: &QuerySpec, range: &DayRange) -> impl Iterator<Item = &'a SessionBucket> {
    data.details.sessions.iter().filter(move |row| {
        spec.includes(row.source) && range.contains_epoch(row.hour_start)
            && spec.model.as_deref().is_none_or(|model| row.model == model)
            && spec.project.as_deref().is_none_or(|project| row.project == project)
    })
}

/// Ledger rows for the selected filters. A project filter uses the detail index,
/// exactly like the original session-bucket query method.
fn scoped_rows<'a>(data: &'a UsageData, spec: &'a QuerySpec, range: &'a DayRange) -> impl Iterator<Item = ScopeRow<'a>> {
    let by_project = spec.project.is_some();
    let ledger = scoped_ledger(data, spec, range).take(if by_project { 0 } else { usize::MAX });
    let sessions = scoped_sessions(data, spec, range).take(if by_project { usize::MAX } else { 0 });
    ledger.map(|row| ScopeRow {
        hour_start: row.hour_start, source: row.source, model: &row.model, totals: &row.totals,
    }).chain(sessions.map(|row| ScopeRow {
        hour_start: row.hour_start, source: row.source, model: &row.model, totals: &row.totals,
    }))
}

// A half-hour often occurs in many sources, models, sessions and activities.
// Cache only within one query. Compare the exact epoch before reusing a slot
// so unusual offsets, repeated DST hours and non-aligned input stay distinct.
struct Calendar {
    tz: TimeZone,
    slots: Vec<Option<(i64, i64, u16)>>,
}

impl Calendar {
    fn new(tz: TimeZone) -> Self { Self { tz, slots: Vec::new() } }

    fn parts(&mut self, epoch: i64) -> Option<(i64, u16)> {
        const SLOTS: usize = 32 * 48;
        if self.slots.is_empty() { self.slots.resize(SLOTS, None); }
        let slot = &mut self.slots[(epoch.div_euclid(1800) as usize) % SLOTS];
        if let Some((key, day, hour)) = *slot && key == epoch { return Some((day, hour)); }
        let (y, m, d, hour, ..) = time::zoned_parts(epoch, self.tz);
        let day = time::days_from_civil(y, m, d)?;
        *slot = Some((epoch, day, hour));
        Some((day, hour))
    }
}

// Local-day conversion matters only for dated prices. Keep the cost of
// unpriced models and legacy all-time prices independent of calendar math.
fn cost_at(prices: &PriceTable, model: &str, totals: &Totals, epoch: i64, tz: TimeZone) -> Option<f64> {
    if prices.is_empty() { return None; }
    let day = (prices.versioned && prices.has(model)).then(|| time::zoned_day(epoch, tz));
    prices.model_cost(model, totals, day.as_deref())
}

#[derive(Default)]
struct Accumulator<'a> {
    totals: Totals,
    cost: Option<f64>,
    unpriced: BTreeSet<&'a str>,
}

impl<'a> Accumulator<'a> {
    fn add(&mut self, row: &ScopeRow<'a>, cost: Option<f64>) {
        self.totals.add(row.totals);
        if row.totals.total_tokens == 0 && row.totals.billable_total_tokens == 0 { return; }
        match cost {
            Some(cost) => self.cost = Some(self.cost.unwrap_or(0.0) + cost),
            None => { self.unpriced.insert(row.model); }
        }
    }

    fn finish(self) -> PricedTotals {
        PricedTotals { totals: self.totals, cost_cny: self.cost, unpriced_models: self.unpriced.len() as u64 }
    }
}

pub fn summary(data: &UsageData, spec: &QuerySpec) -> Result<SummaryPayload, RangeError> {
    let range = spec.range()?;
    let prices = PriceTable::new(&data.prices);
    let mut sum = Accumulator::default();
    for row in scoped_rows(data, spec, &range) {
        sum.add(&row, cost_at(&prices, row.model, row.totals, row.hour_start, spec.tz));
    }
    let totals = sum.finish();
    let mut calendar = Calendar::new(spec.tz);
    let details = details_summary(data, spec, &range, &prices, &mut calendar);
    let last7 = time::rolling_days(7, spec.tz, spec.now);
    let last30 = time::rolling_days(30, spec.tz, spec.now);
    let mut t7 = Totals::default();
    let mut t30 = Totals::default();
    let mut active_days = BTreeSet::new();
    for row in scoped_rows(data, spec, &last30) {
        t30.add(row.totals);
        if last7.contains_epoch(row.hour_start) { t7.add(row.totals); }
        if row.totals.active() { active_days.insert(calendar.parts(row.hour_start).map_or(0, |p| p.0)); }
    }
    let active_days = active_days.len() as u64;
    let billable30 = if t30.billable_total_tokens != 0 { t30.billable_total_tokens } else { t30.total_tokens };
    Ok(SummaryPayload {
        from: range.from,
        to: range.to,
        totals,
        details,
        rolling: Rolling {
            last_7d: RollingWindowInfo { billable_total_tokens: if t7.billable_total_tokens != 0 { t7.billable_total_tokens } else { t7.total_tokens }, conversation_count: t7.conversation_count },
            last_30d: RollingWindowInfo { billable_total_tokens: billable30, conversation_count: t30.conversation_count },
            avg_per_active_day: if active_days > 0 { (billable30 as f64 / active_days as f64).round() as u64 } else { 0 },
            active_days,
        },
        price_version: prices.version.clone(),
    })
}

// Keep borrowed identities only until the final row is materialized. A model
// can have a price for some days of a month and no price for the others.
#[derive(Default)]
struct TrendBucket<'a> {
    row: DailyRow,
    hour_mask: u32,
    sessions: BTreeSet<(Source, &'a str)>,
    unpriced: BTreeSet<&'a str>,
}

impl<'a> TrendBucket<'a> {
    fn new(day: String) -> Self {
        Self { row: DailyRow { day, ..DailyRow::default() }, ..Self::default() }
    }

    fn add_usage(&mut self, hour: u16, model: &'a str, totals: &Totals, prices: &PriceTable) {
        self.row.totals.add(totals);
        if totals.active() {
            self.hour_mask |= 1u32 << hour;
            self.row.active_hours = u64::from(self.hour_mask.count_ones());
        }
        if totals.total_tokens == 0 && totals.billable_total_tokens == 0 { return; }
        // Both daily and hourly keys start with the local effective date.
        match prices.model_cost(model, totals, self.row.day.get(..10)) {
            Some(cost) => *self.row.cost_cny.get_or_insert(0.0) += cost,
            None => { self.unpriced.insert(model); }
        }
    }

    fn merge_day(&mut self, day: &Self) {
        self.row.totals.add(&day.row.totals);
        self.row.active_hours += day.row.active_hours;
        self.row.active_seconds += day.row.active_seconds;
        if let Some(cost) = day.row.cost_cny {
            *self.row.cost_cny.get_or_insert(0.0) += cost;
        }
        self.sessions.extend(day.sessions.iter().copied());
        self.unpriced.extend(day.unpriced.iter().copied());
    }

    fn finish(mut self) -> DailyRow {
        self.row.sessions = self.sessions.len() as u64;
        self.row.unpriced_models = self.unpriced.len() as u64;
        self.row
    }
}

enum TrendStep { Day, Hour }

/// Scan the selected ledger and session index at most once each. With a
/// project selected, the session index owns both the usage and the details.
fn trend_buckets<'a>(
    data: &'a UsageData, spec: &QuerySpec, range: &DayRange, step: TrendStep,
) -> Result<(Vec<TrendBucket<'a>>, Vec<WeekdayHour>), RangeError> {
    let prices = PriceTable::new(&data.prices);
    let first = time::parse_day(&range.from).ok_or(RangeError::Invalid)?;
    let mut slots: Vec<TrendBucket<'a>> = match step {
        TrendStep::Day => (0..range.day_count()).map(|n| TrendBucket::new(time::day_key(first + n))).collect(),
        TrendStep::Hour => (0..24).map(|h| TrendBucket::new(format!("{}T{h:02}:00", range.from))).collect(),
    };
    let mut heat = match step {
        TrendStep::Day => vec![WeekdayHour::default(); 7 * 24],
        TrendStep::Hour => Vec::new(),
    };
    let mut calendar = Calendar::new(spec.tz);
    let mut collect = |epoch: i64, model: &'a str, totals: &Totals, detail: Option<&'a SessionBucket>| {
        let Some((local_day, hour)) = calendar.parts(epoch) else { return; };
        if hour >= 24 || local_day < first { return; }
        let index = match step {
            TrendStep::Day => (local_day - first) as usize,
            TrendStep::Hour if local_day == first => usize::from(hour),
            TrendStep::Hour => return,
        };
        let Some(slot) = slots.get_mut(index) else { return; };
        if let Some(row) = detail {
            slot.sessions.insert((row.source, row.session.as_str()));
            slot.row.active_seconds += row.active_seconds;
            if spec.project.is_none() { return; }
        }
        slot.add_usage(hour, model, totals, &prices);
        if matches!(step, TrendStep::Day) && totals.active() {
            let weekday = (local_day + 3).rem_euclid(7) as usize;
            let cell = &mut heat[weekday * 24 + usize::from(hour)];
            cell.total = cell.total.saturating_add(totals.display_total(true));
            cell.without_cache = cell.without_cache.saturating_add(totals.display_total(false));
        }
    };
    if spec.project.is_none() {
        for row in scoped_ledger(data, spec, range) {
            collect(row.hour_start, &row.model, &row.totals, None);
        }
    }
    for row in scoped_sessions(data, spec, range) {
        collect(row.hour_start, &row.model, &row.totals, Some(row));
    }
    Ok((slots, heat))
}

pub fn daily(data: &UsageData, spec: &QuerySpec) -> Result<DailyPayload, RangeError> {
    let range = spec.range()?;
    let (days, weekday_hours) = trend_buckets(data, spec, &range, TrendStep::Day)?;
    let mut rows = Vec::with_capacity(days.len());
    let mut months = Vec::new();
    let mut month = TrendBucket::default();
    for day in days {
        // Merge the underlying identity sets before reducing them to counts.
        // A session spanning midnight counts once in the monthly view.
        let key = &day.row.day[..7];
        if month.row.day != key {
            if !month.row.day.is_empty() { months.push(month.finish()); }
            month = TrendBucket::new(key.to_owned());
        }
        month.merge_day(&day);
        rows.push(day.finish());
    }
    if !month.row.day.is_empty() { months.push(month.finish()); }
    Ok(DailyPayload { from: range.from, to: range.to, rows, months, weekday_hours })
}

pub fn hourly(data: &UsageData, spec: &QuerySpec, day: &str) -> Result<HourlyPayload, RangeError> {
    let selected = spec.range()?;
    let (start, end) = time::local_day_bounds(day, spec.tz).ok_or(RangeError::Invalid)?;
    if day < selected.from.as_str() || day > selected.to.as_str() { return Err(RangeError::Invalid); }
    let range = DayRange { from: day.to_owned(), to: day.to_owned(), start_epoch: start, end_epoch: end };
    // Fixed wall-clock axis. A repeated DST hour is merged, a skipped one stays empty.
    let (hours, _) = trend_buckets(data, spec, &range, TrendStep::Hour)?;
    Ok(HourlyPayload { day: day.to_owned(), rows: hours.into_iter().map(TrendBucket::finish).collect() })
}

pub fn breakdown(data: &UsageData, spec: &QuerySpec) -> Result<BreakdownPayload, RangeError> {
    let range = spec.range()?;
    let prices = PriceTable::new(&data.prices);
    let mut grouped: BTreeMap<(Source, &str), Accumulator> = BTreeMap::new();
    let mut sum = Accumulator::default();
    for row in scoped_rows(data, spec, &range) {
        let cost = cost_at(&prices, row.model, row.totals, row.hour_start, spec.tz);
        sum.add(&row, cost);
        grouped.entry((row.source, row.model)).or_default().add(&row, cost);
    }
    let totals = sum.finish();
    let total_billable = if totals.totals.billable_total_tokens != 0 { totals.totals.billable_total_tokens } else { totals.totals.total_tokens };
    let mut flat_models: Vec<BreakdownModel> = grouped.iter().map(|((source, model), acc)| {
        let billable = if acc.totals.billable_total_tokens != 0 { acc.totals.billable_total_tokens } else { acc.totals.total_tokens };
        BreakdownModel {
            source: *source, model: (*model).to_owned(), totals: acc.totals, cost_cny: acc.cost,
            unpriced_models: acc.unpriced.len() as u64,
            pricing: if prices.has(model) { "manual" } else { "none" },
            share_pct: if total_billable > 0 { ((billable as f64 / total_billable as f64) * 10000.0).round() / 100.0 } else { 0.0 },
        }
    }).collect();
    flat_models.sort_by(|a, b| b.totals.billable_total_tokens.cmp(&a.totals.billable_total_tokens).then_with(|| a.model.cmp(&b.model)));
    let mut by_source: BTreeMap<Source, Vec<BreakdownModel>> = BTreeMap::new();
    for model in &flat_models { by_source.entry(model.source).or_default().push(model.clone()); }
    let mut sources: Vec<BreakdownSource> = by_source.into_iter().map(|(source, models)| {
        let mut t = Totals::default();
        for model in &models { t.add(&model.totals); }
        let billable = if t.billable_total_tokens != 0 { t.billable_total_tokens } else { t.total_tokens };
        BreakdownSource {
            source, label: source.label().to_owned(), totals: t,
            share_pct: if total_billable > 0 { ((billable as f64 / total_billable as f64) * 10000.0).round() / 100.0 } else { 0.0 },
            model_count: models.len() as u64, conversation_count: t.conversation_count, models,
        }
    }).collect();
    sources.sort_by(|a, b| b.totals.billable_total_tokens.cmp(&a.totals.billable_total_tokens).then_with(|| a.source.cmp(&b.source)));
    Ok(BreakdownPayload { from: range.from, to: range.to, totals, sources, models: flat_models })
}

fn heatmap_level(value: u64, max: u64) -> u8 {
    if value == 0 || max == 0 { return 0; }
    // Avoid rounding a value just over a boundary down to the previous band.
    let scaled = u128::from(value) * 4;
    scaled.div_ceil(u128::from(max)).min(4) as u8
}

pub fn heatmap(data: &UsageData, spec: &QuerySpec, weeks: usize) -> Result<HeatmapPayload, RangeError> {
    let weeks = weeks.clamp(1, 53);
    let today = time::today(spec.tz, spec.now);
    let week_index = time::weekday_index(spec.now, spec.tz) as i64;
    let current_week_start = time::add_days(&today, -week_index);
    let from = time::add_days(&current_week_start, -((weeks as i64 - 1) * 7));
    let to = time::add_days(&current_week_start, 6);
    let last_observed = if to < today { to.clone() } else { today.clone() };
    let start = time::day_start_epoch(&from, spec.tz).ok_or(RangeError::Invalid)?;
    let end = time::day_start_epoch(&time::add_days(&last_observed, 1), spec.tz).ok_or(RangeError::Invalid)?;
    let range = DayRange { from: from.clone(), to: last_observed, start_epoch: start, end_epoch: end };
    let rows = scoped_rows(data, spec, &range);
    #[derive(Default)]
    struct DayAgg<'a> {
        billable: u64,
        total: u64,
        conversations: u64,
        models: BTreeMap<(Source, &'a str), u64>,
    }
    let first = time::parse_day(&from).ok_or(RangeError::Invalid)?;
    // Ledger rows are ordered by half-hour. A single exact match avoids
    // allocating a month of slots even for a one-day filtered heatmap.
    let mut last_epoch = None;
    let mut day = 0;
    let mut days: BTreeMap<i64, DayAgg<'_>> = BTreeMap::new();
    for row in rows {
        if last_epoch != Some(row.hour_start) {
            day = time::zoned_day_index(row.hour_start, spec.tz);
            last_epoch = Some(row.hour_start);
        }
        let agg = days.entry(day).or_default();
        agg.billable = agg.billable.saturating_add(row.totals.billable_total_tokens);
        agg.total = agg.total.saturating_add(row.totals.total_tokens);
        agg.conversations = agg.conversations.saturating_add(row.totals.conversation_count);
        let count = agg.models.entry((row.source, row.model)).or_default();
        *count = count.saturating_add(row.totals.total_tokens);
    }
    let max = days.values().map(|d| d.billable).max().unwrap_or(0);
    let mut active_days = 0;
    let mut grid = Vec::with_capacity(weeks);
    for week in 0..weeks {
        let mut cells = Vec::with_capacity(7);
        for index in 0..7 {
            let date = first + (week * 7 + index) as i64;
            let day = time::day_key(date);
            if day > today { cells.push(None); continue; }
            let DayAgg { billable, total, conversations, models } = days.remove(&date).unwrap_or_default();
            let mut cell = HeatCell {
                day, value: billable, level: heatmap_level(billable, max),
                total_tokens: total, conversation_count: conversations, ..Default::default()
            };
            if billable > 0 {
                active_days += 1;
                let denominator = if total > 0 { total } else { billable };
                let mut ranked: Vec<_> = models.into_iter().collect();
                // The old stable sort inherited source order from the map.
                ranked.sort_unstable_by_key(|&((source, model), tokens)| (std::cmp::Reverse(tokens), model, source));
                cell.more_models = ranked.len().saturating_sub(8) as u64;
                cell.models = ranked.into_iter().take(8).map(|((source, model), tokens)| HeatCellModel {
                    model: model.to_owned(), source, total_tokens: tokens,
                    share_pct: ((tokens as f64 / denominator as f64) * 100.0).round() as u64,
                }).collect();
            }
            cells.push(Some(cell));
        }
        grid.push(cells);
    }
    Ok(HeatmapPayload { from, to, active_days, max, weeks: grid })
}

fn tool_category(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("mcp.") || lower.starts_with("mcp_") { return "mcp"; }
    match lower.as_str() {
        "bash" | "shell" | "exec_command" | "shell_command" | "local_shell_call" => "shell",
        "read" | "read_file" | "view" => "read",
        "edit" | "apply_patch" | "multi_edit" | "multiedit" => "edit",
        "write" | "write_file" => "write",
        "grep" | "rg" | "search" => "grep",
        "glob" | "find" | "list_files" => "glob",
        "task" | "spawn_agent" | "subagent" => "task",
        _ => "other",
    }
}

#[derive(Default)]
struct ActivityTotals<'a> {
    calls: u64,
    sessions: HashSet<(Source, &'a str)>,
    last: i64,
    category: Option<&'static str>,
}

#[derive(Default)]
struct Activities<'a> {
    calls: u64,
    sessions: HashSet<(Source, &'a str)>,
    names: BTreeMap<&'a str, ActivityTotals<'a>>,
    categories: BTreeMap<&'static str, u64>,
    weeks: BTreeMap<i64, BTreeMap<&'static str, u64>>,
}

impl<'a> Activities<'a> {
    fn add(&mut self, row: &'a ActivityRow, calendar: &mut Calendar) {
        let session = (row.source, row.session.as_str());
        self.calls = self.calls.saturating_add(row.calls);
        self.sessions.insert(session);
        let item = self.names.entry(&row.name).or_insert_with(|| ActivityTotals {
            category: (row.kind == "tool").then(|| tool_category(&row.name)),
            ..Default::default()
        });
        item.calls = item.calls.saturating_add(row.calls);
        item.sessions.insert(session);
        item.last = item.last.max(row.last_at);
        if let Some(category) = item.category {
            let total = self.categories.entry(category).or_default();
            *total = total.saturating_add(row.calls);
            let day = calendar.parts(row.hour_start).map_or(0, |p| p.0);
            let start = day - (day + 3).rem_euclid(7);
            let weekly = self.weeks.entry(start).or_default().entry(category).or_default();
            *weekly = weekly.saturating_add(row.calls);
        }
    }

    fn finish(self) -> ActivitySummary {
        let mut names: Vec<_> = self.names.iter().collect();
        names.sort_unstable_by_key(|(name, item)| (std::cmp::Reverse(item.calls), **name));
        let top = names.into_iter().take(64).map(|(name, item)| ActivityItem {
            name: (*name).to_owned(), calls: item.calls, sessions: item.sessions.len() as u64,
            last: item.last, category: item.category.map(str::to_owned),
        }).collect();
        let mut categories: Vec<_> = self.categories.into_iter().map(|(name, calls)| {
            ActivityCategory { name: name.to_owned(), calls }
        }).collect();
        categories.sort_unstable_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));
        let skip = self.weeks.len().saturating_sub(104);
        let weeks = self.weeks.into_iter().skip(skip).map(|(start, calls)| ActivityWeek {
            start: time::day_key(start),
            calls: calls.into_iter().map(|(name, n)| (name.to_owned(), n)).collect(),
        }).collect();
        ActivitySummary {
            calls: self.calls, sessions: self.sessions.len() as u64, count: self.names.len() as u64,
            top, categories, weeks,
        }
    }
}

fn details_summary(data: &UsageData, spec: &QuerySpec, range: &DayRange, prices: &PriceTable, calendar: &mut Calendar) -> Option<DetailsSummary> {
    let mut relevant = Vec::new();
    for source in Source::ALL {
        if spec.includes(source) && data.details.status.contains_key(&source) { relevant.push(source); }
    }
    if relevant.is_empty() { return None; }
    let status = if relevant.iter().any(|s| data.details.status.get(s) == Some(&DetailStatus::Pending)) {
        DetailStatus::Pending
    } else if relevant.iter().any(|s| data.details.status.get(s) == Some(&DetailStatus::Partial)) {
        DetailStatus::Partial
    } else { DetailStatus::Ready };
    // Map keys, titles, and model names borrow from the immutable ledger.
    // Only the visible ranks need owned strings.
    #[derive(Default)]
    struct Group<'a> {
        title: &'a str,
        project: &'a str,
        models: BTreeSet<&'a str>,
        first: i64,
        last: i64,
        active_seconds: f64,
        sum: Accumulator<'a>,
    }
    impl<'a> Group<'a> {
        fn rank(&self, (source, id): (Source, &'a str)) -> Rank<'_> {
            Rank { id, source, totals: &self.sum.totals, cost: self.sum.cost, active: self.active_seconds }
        }

        fn add(&mut self, row: &'a SessionBucket, cost: Option<f64>) {
            self.models.insert(row.model.as_str());
            if self.first == 0 || row.first_at < self.first { self.first = row.first_at; }
            self.last = self.last.max(row.last_at);
            self.active_seconds += row.active_seconds;
            if row.title.len() > self.title.len() { self.title = &row.title; }
            if self.project.is_empty() { self.project = &row.project_name; }
            self.sum.add(&ScopeRow {
                hour_start: row.hour_start, source: row.source, model: &row.model, totals: &row.totals,
            }, cost);
        }
        fn models(&self) -> Vec<String> {
            self.models.iter().take(12).map(|name| (*name).to_owned()).collect()
        }
    }
    let mut project_map: BTreeMap<&str, Group> = BTreeMap::new();
    let mut session_map: BTreeMap<(Source, &str), Group> = BTreeMap::new();
    for row in &data.details.sessions {
        if !spec.includes(row.source) || !range.contains_epoch(row.hour_start)
            || spec.model.as_deref().is_some_and(|m| row.model != m) { continue; }
        let cost = cost_at(prices, &row.model, &row.totals, row.hour_start, spec.tz);
        // Projects ignore the project filter so the dropdown keeps every option.
        if !row.project.is_empty() {
            project_map.entry(&row.project).or_default().add(row, cost);
        }
        if spec.project.as_deref().is_none_or(|p| row.project == p) {
            session_map.entry((row.source, &row.session)).or_default().add(row, cost);
        }
    }
    let project_count = project_map.len() as u64;
    let mut project_ranks: Vec<_> = project_map.into_iter().collect();
    project_ranks.sort_by(|(_, a), (_, b)| b.sum.totals.total_tokens.cmp(&a.sum.totals.total_tokens)
        .then_with(|| a.project.cmp(b.project)));
    let projects = project_ranks.into_iter().take(250).map(|(id, agg)| DetailProject {
        id: id.to_owned(), name: agg.project.to_owned(), models: agg.models(), first: agg.first,
        last: agg.last, totals: agg.sum.totals, active_seconds: agg.active_seconds, cost_cny: agg.sum.cost,
        unpriced_models: agg.sum.unpriced.len() as u64,
    }).collect();
    let session_count = session_map.len() as u64;
    type Candidate<'a> = (&'a (Source, &'a str), &'a Group<'a>);
    let mut all_sessions: Vec<Candidate<'_>> = session_map.iter().collect();
    let mut amounts: Vec<u64> = all_sessions.iter().map(|(_, s)| s.sum.totals.total_tokens).collect();
    amounts.sort_unstable();
    let percentile = |p: f64| -> u64 {
        if amounts.is_empty() { return 0; }
        let index = ((amounts.len() as f64 * p).ceil() as usize).saturating_sub(1).min(amounts.len() - 1);
        amounts[index]
    };
    let median = percentile(0.5);
    let p90 = percentile(0.9);
    let active_seconds = all_sessions.iter().map(|(_,s)| s.active_seconds).sum();
    // The dashboard switches sort and cache inclusion without reloading.
    // Keep the union of each top 100, including uncached cost/activity ties.
    // Partition a single borrowed vector instead of sorting six full copies.
    const LIMIT: usize = 100;
    let mut seen = BTreeSet::new();
    let mut session_ranks = Vec::new();
    'orders: for include_cache in [true, false] {
        for sort in SessionSort::ALL {
            let compare = |a: &Candidate<'_>, b: &Candidate<'_>| {
                a.1.rank(*a.0).compare(&b.1.rank(*b.0), sort, include_cache)
            };
            let best = if all_sessions.len() > LIMIT {
                all_sessions.select_nth_unstable_by(LIMIT, compare).0
            } else {
                &mut all_sessions[..]
            };
            best.sort_unstable_by(compare);
            for &(&(source, id), agg) in best.iter() {
                if seen.insert((source, id)) {
                    session_ranks.push(DetailSession {
                        id: id.to_owned(), source, title: agg.title.to_owned(), project_name: agg.project.to_owned(),
                        models: agg.models(), first: agg.first, last: agg.last, totals: agg.sum.totals,
                        active_seconds: agg.active_seconds, cost_cny: agg.sum.cost,
                        unpriced_models: agg.sum.unpriced.len() as u64,
                    });
                }
            }
            if seen.len() == session_map.len() { break 'orders; }
        }
    }
    // Activities: scope by range/source/project. For a model filter, include a
    // tool call when its own model matches or its session has a token bucket for
    // that model in the range (mirrors the original EXISTS clause).
    // With a model filter, the set of qualifying session IDs is exactly
    // the session ranking input above, before its top-100 truncation.
    let mut skills = Activities::default();
    let mut tools = Activities::default();
    for row in &data.details.activities {
        if !spec.includes(row.source) || !range.contains_epoch(row.hour_start) { continue; }
        if spec.project.as_deref().is_some_and(|project| row.project != project) { continue; }
        if let Some(model) = spec.model.as_deref()
            && row.model != model && !session_map.contains_key(&(row.source, row.session.as_str()))
        {
            continue;
        }
        match row.kind.as_str() {
            "tool" => tools.add(row, calendar),
            "skill" => skills.add(row, calendar),
            _ => {}
        }
    }
    Some(DetailsSummary {
        status, projects, project_count, session_count, session_ranks, median, p90, active_seconds,
        skills: skills.finish(), tools: tools.finish(),
    })
}

#[cfg(test)]
mod tests;
