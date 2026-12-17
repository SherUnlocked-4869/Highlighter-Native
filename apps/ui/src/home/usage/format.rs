//! Pure number / date / cost formatting for the local AI usage page.
//!
//! Ported from the read-only reference `shared/usage-format.js` (fixed commit
//! 620455b6) plus the small UI-side helpers that lived in `config/routes/usage.js`
//! (`usageCompact`, `usageCost`, `usageDuration`, `usageRelativeTime`).
//! Deliberately **std only**: no gpui, host, locale or serde dependency, so the
//! module can be unit-tested on its own and called from `usage.rs` without cycles.
//!
//! Locale copy for the five cost states is intentionally left to the caller:
//! `cost_state_kind` returns the state, `format_cost_amount` formats the number.
//! `duration_text`, `relative_time` and `day_label` default to Simplified Chinese
//! and have `_lang` variants for English / Traditional Chinese.

use std::collections::BTreeMap;

/// The three interface languages the settings window supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageLang {
    #[default]
    ZhCn,
    EnUs,
    ZhTw,
}

impl UsageLang {
    /// Mirrors `usageIntlLocale()`: only `zh-TW` and `en-US` are special, everything
    /// else (including an unknown tag) is Simplified Chinese. The few aliases are
    /// convenient when the caller only has a locale prefix.
    pub fn from_code(code: &str) -> Self {
        match code {
            "zh-TW" | "zh_TW" | "zh-Hant" => UsageLang::ZhTw,
            "en-US" | "en_US" | "en" => UsageLang::EnUs,
            _ => UsageLang::ZhCn,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            UsageLang::ZhCn => "zh-CN",
            UsageLang::EnUs => "en-US",
            UsageLang::ZhTw => "zh-TW",
        }
    }
}

/// English compact scales, in the same order as `EN_SCALES` in usage-format.js.
const EN_SCALES: [(u64, &str); 4] = [
    (1_000_000_000_000, "T"),
    (1_000_000_000, "B"),
    (1_000_000, "M"),
    (1_000, "K"),
];

fn round_one_decimal(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn group_digits(digits: &str) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_owned();
    }
    let mut out = String::with_capacity(len + len / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Compact token count with the original English units: 1.5K, 195.2M, 2B, 1.2T.
/// Always K/M/B/T (the reference page calls `formatCompactToken(value, "en-US")`
/// even in Chinese), at most one decimal, trailing `.0` trimmed, and promotion
/// when rounding crosses a unit boundary (999 950 -> "1M", 999 950 000 -> "1B").
///
/// `u64` input means the JS `Math.round(value)` fallback below 1 000 is just the
/// integer itself; zero renders as "0".
pub fn compact_tokens(value: u64) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    let number = value as f64;
    let mut chosen = None;
    for (index, (scale, _)) in EN_SCALES.iter().enumerate() {
        if value >= *scale {
            chosen = Some(index);
            break;
        }
    }
    let Some(mut index) = chosen else {
        return value.to_string();
    };
    let mut scaled = round_one_decimal(number / EN_SCALES[index].0 as f64);
    // 999.95K rounds to 1000K: promote to the next unit and re-round.
    while index > 0 {
        let parent = EN_SCALES[index - 1].0 / EN_SCALES[index].0;
        if scaled < parent as f64 {
            break;
        }
        index -= 1;
        scaled = round_one_decimal(number / EN_SCALES[index].0 as f64);
    }
    let mut text = format!("{scaled:.1}");
    if let Some(stripped) = text.strip_suffix(".0") {
        text = stripped.to_owned();
    }
    format!("{text}{}", EN_SCALES[index].1)
}

/// Full integer with comma grouping for tooltips / aria labels ("1,234,567").
pub fn full_tokens(value: u64) -> String {
    group_digits(&value.to_string())
}

/// Percentage for token shares: clamped to 0..=100, at most one decimal, trailing
/// `.0` removed ("50%", "77.1%"). NaN and non-finite input become "0%".
pub fn share_pct(value: f64) -> String {
    share_pct_digits(value, 1)
}

/// `formatSharePct(value, digits)` for 0/1/2 decimal places. A precision outside
/// 0..=2 falls back to one decimal, exactly like the reference helper.
pub fn share_pct_digits(value: f64, digits: u8) -> String {
    if !value.is_finite() {
        return "0%".to_owned();
    }
    let precision = if digits <= 2 { digits as usize } else { 1 };
    let clamped = value.clamp(0.0, 100.0);
    let mut text = format!("{clamped:.precision$}");
    if precision > 0 {
        if let Some(dot) = text.find('.') {
            // The reference only strips `.0+` at the end (so 50.0 -> 50, but
            // 12.30 at precision 2 stays 12.30).
            if text[dot + 1..].bytes().all(|byte| byte == b'0') {
                text.truncate(dot);
            }
        }
    }
    text.push('%');
    text
}

/// Prompt tokens for a day: uncached input + cache read + cache write.
/// Argument order matches the reference `promptTokens` sum and is used by every
/// cache helper below: `(input_tokens, cached_input_tokens, cache_creation_input_tokens)`.
pub fn prompt_tokens(
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_creation_input_tokens: u64,
) -> u64 {
    input_tokens
        .saturating_add(cached_input_tokens)
        .saturating_add(cache_creation_input_tokens)
}

/// Cache hit percentage (0..=100): cache read / prompt tokens * 100. A cache
/// write counts as a miss. Returns None when there were no prompt tokens at all
/// (the table shows a dash rather than a fabricated 0%).
///
/// Note this returns a percentage; host `Totals::cache_hit_rate` returns the 0..1
/// fraction. Pass tokens as `(input_tokens, cached_input_tokens, cache_creation_input_tokens)`.
pub fn cache_hit_pct(
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_creation_input_tokens: u64,
) -> Option<f64> {
    let prompt = prompt_tokens(
        input_tokens,
        cached_input_tokens,
        cache_creation_input_tokens,
    );
    if prompt == 0 {
        None
    } else {
        Some(cached_input_tokens as f64 / prompt as f64 * 100.0)
    }
}

/// The five cost states of a day/row (original `costState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostStateKind {
    /// No tokens and no conversations: no activity at all.
    None,
    /// Activity exists but no price is known for it.
    Unpriced,
    /// A known subtotal plus at least one unpriced model.
    Partial,
    /// Every model is priced and the total really is zero.
    Zero,
    /// A known non-zero total.
    Priced,
}

impl CostStateKind {
    /// Stable machine names matching the reference (`"none"`, `"unpriced"`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            CostStateKind::None => "none",
            CostStateKind::Unpriced => "unpriced",
            CostStateKind::Partial => "partial",
            CostStateKind::Zero => "zero",
            CostStateKind::Priced => "priced",
        }
    }
}

/// Classify a row for the chart legend and bar rendering.
///
/// `tokens` is the resolved activity token count the original derives as
/// `billable_total_tokens || total_tokens`; `conversations` is `conversation_count`.
/// A non-finite `cost_cny` is treated as missing (original `Number.isFinite`).
/// The order mirrors `costState`: no activity -> unpriced -> partial -> zero -> priced.
pub fn cost_state_kind(
    cost_cny: Option<f64>,
    unpriced_models: u64,
    tokens: u64,
    conversations: u64,
) -> CostStateKind {
    if tokens == 0 && conversations == 0 {
        return CostStateKind::None;
    }
    let Some(cost) = cost_cny.filter(|value| value.is_finite()) else {
        return CostStateKind::Unpriced;
    };
    if unpriced_models > 0 {
        return CostStateKind::Partial;
    }
    if cost == 0.0 {
        CostStateKind::Zero
    } else {
        CostStateKind::Priced
    }
}

/// The original `usageCost(row)` amount: `¥` + the locale number with at least two
/// fraction digits; when `0 < cost < 1` up to six fraction digits are kept (extra
/// trailing zeros above two are trimmed). Thousands are comma-grouped. Non-finite
/// input is defensive: the state helper above classifies it as unpriced so the
/// amount is never shown for it.
pub fn format_cost_amount(cost: f64) -> String {
    if !cost.is_finite() {
        return "¥0.00".to_owned();
    }
    let max_frac = if cost > 0.0 && cost < 1.0 { 6 } else { 2 };
    let negative = cost < 0.0;
    let abs = cost.abs();
    let factor = 10f64.powi(max_frac as i32);
    let scaled = (abs * factor).round();
    if !scaled.is_finite() {
        return format!("¥{cost}");
    }
    let raw = format!("{scaled:.0}");
    let width = max_frac + 1;
    let digits = if raw.len() < width {
        format!("{}{}", "0".repeat(width - raw.len()), raw)
    } else {
        raw
    };
    let split = digits.len() - max_frac;
    let (integer, frac) = digits.split_at(split);
    let mut frac = frac.to_owned();
    while frac.len() > 2 && frac.ends_with('0') {
        frac.pop();
    }
    let integer = group_digits(integer);
    if negative {
        format!("¥-{integer}.{frac}")
    } else {
        format!("¥{integer}.{frac}")
    }
}

/// Original `usageCost(row)` including the trailing `+` marker it appends when
/// some models in the row are unpriced. Use together with `cost_state_kind`.
pub fn format_cost_amount_marked(cost: f64, unpriced_models: u64) -> String {
    let mut text = format_cost_amount(cost);
    if unpriced_models > 0 {
        text.push('+');
    }
    text
}

/// Floor a duration to whole minutes and split into (hours, minutes).
/// Negative / non-finite seconds behave like zero instead of producing a
/// negative duration (the JS helper normalised non-finite only).
pub fn duration_parts(seconds: f64) -> (u64, u64) {
    let secs = if seconds.is_finite() && seconds > 0.0 {
        seconds
    } else {
        0.0
    };
    let total_minutes = (secs / 60.0).floor();
    let minutes = if total_minutes >= u64::MAX as f64 {
        u64::MAX
    } else {
        total_minutes as u64
    };
    (minutes / 60, minutes % 60)
}

/// "X 小时 Y 分" (Simplified Chinese default of `usageDuration`).
pub fn duration_text(seconds: f64) -> String {
    duration_text_lang(seconds, UsageLang::ZhCn)
}

/// Localized duration template: zh-CN "{h} 小时 {m} 分", en-US "{h} h {m} min",
/// zh-TW "{h} 小時 {m} 分" (the three `config.usage.dashboard.duration` values).
pub fn duration_text_lang(seconds: f64, lang: UsageLang) -> String {
    let (hours, minutes) = duration_parts(seconds);
    match lang {
        UsageLang::ZhCn => format!("{hours} 小时 {minutes} 分"),
        UsageLang::EnUs => format!("{hours} h {minutes} min"),
        UsageLang::ZhTw => format!("{hours} 小時 {minutes} 分"),
    }
}

/// Round the elapsed time between two Unix-second timestamps the way the
/// reference `usageRelativeTime` does and pick the localized phrase.
/// Future timestamps (and anything under a minute) read as "just now".
///
/// Simplified Chinese default; callers with a language use `relative_time_lang`.
pub fn relative_time(now: i64, then: i64) -> String {
    relative_time_lang(now, then, UsageLang::ZhCn)
}

/// Localized relative time; arguments are Unix timestamps in **seconds**
/// (the host usage layer stores `last_scan_at` in epoch seconds).
pub fn relative_time_lang(now: i64, then: i64, lang: UsageLang) -> String {
    let seconds = now as i128 - then as i128;
    let now_text = match lang {
        UsageLang::ZhCn => "刚刚",
        UsageLang::EnUs => "just now",
        UsageLang::ZhTw => "剛剛",
    };
    if seconds < 60 {
        return now_text.to_owned();
    }
    // Math.round for non-negative integers: floor((value + 0.5)) .
    let minutes = (seconds + 30) / 60;
    if minutes < 60 {
        return match lang {
            UsageLang::ZhCn => format!("{minutes} 分钟前"),
            UsageLang::EnUs => format!("{minutes} min ago"),
            UsageLang::ZhTw => format!("{minutes} 分鐘前"),
        };
    }
    let hours = (minutes + 30) / 60;
    if hours < 24 {
        return match lang {
            UsageLang::ZhCn => format!("{hours} 小时前"),
            UsageLang::EnUs => format!("{hours} h ago"),
            UsageLang::ZhTw => format!("{hours} 小時前"),
        };
    }
    let days = (hours + 12) / 24;
    if days == 1 {
        return match lang {
            UsageLang::ZhCn => "昨天".to_owned(),
            UsageLang::EnUs => "yesterday".to_owned(),
            UsageLang::ZhTw => "昨天".to_owned(),
        };
    }
    match lang {
        UsageLang::ZhCn => format!("{days} 天前"),
        UsageLang::EnUs => format!("{days} d ago"),
        UsageLang::ZhTw => format!("{days} 天前"),
    }
}

/// `toDayKey`: trim a `YYYY-MM-DD` day key. Format check only, like the
/// reference (calendar validity is enforced by `day_label`).
pub fn to_day_key(value: &str) -> Option<&str> {
    check_day_key(value)
}

const MONTH_NAMES_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Localized long date for tooltips: zh-CN/zh-TW "2026年10月21日", en-US
/// "October 21, 2026". A malformed / invalid day key is returned unchanged.
pub fn day_label(day: &str) -> String {
    day_label_lang(day, UsageLang::ZhCn)
}

/// Localized long date; see `day_label`.
pub fn day_label_lang(day: &str, lang: UsageLang) -> String {
    let Some(key) = check_day_key(day) else {
        return day.to_owned();
    };
    let year: i64 = key[0..4].parse().unwrap_or(0);
    let month: i64 = key[5..7].parse().unwrap_or(0);
    let day_of_month: i64 = key[8..10].parse().unwrap_or(0);
    if !(1..=12).contains(&month) || day_of_month < 1 || day_of_month > days_in_month(year, month) {
        return day.to_owned();
    }
    match lang {
        UsageLang::ZhCn | UsageLang::ZhTw => format!("{year}年{month}月{day_of_month}日"),
        UsageLang::EnUs => format!(
            "{} {day_of_month}, {year}",
            MONTH_NAMES_EN[(month - 1) as usize]
        ),
    }
}

/// A validated trimmed day key. Internal helper; also backs `to_day_key`.
fn check_day_key(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 10 {
        return None;
    }
    for (index, byte) in bytes.iter().enumerate() {
        let ok = if index == 4 || index == 7 {
            *byte == b'-'
        } else {
            byte.is_ascii_digit()
        };
        if !ok {
            return None;
        }
    }
    Some(trimmed)
}

/// Quarter-band heatmap level from the server (`usage-query.js` heatmapLevel):
/// 0 = no activity, 1 = <=25% of max, 2 = <=50%, 3 = <=75%, 4 = >75%. Uses
/// integer comparisons so the boundaries are exact.
pub fn heatmap_level(value: u64, max: u64) -> u8 {
    if value == 0 || max == 0 {
        return 0;
    }
    let value = value as u128;
    let max = max as u128;
    if value * 4 <= max {
        1
    } else if value * 2 <= max {
        2
    } else if value * 4 <= max * 3 {
        3
    } else {
        4
    }
}

/// Client-side hourly-grid bucket (`config/routes/usage.js:1313`):
/// `value > 0 ? max(1, min(4, ceil(4 * sqrt(value / max)))) : 0`.
/// This is intentionally different from the quarter-band `heatmap_level`.
pub fn hourly_heatmap_level(value: u64, max: u64) -> u8 {
    if value == 0 || max == 0 {
        return 0;
    }
    let ratio = value as f64 / max as f64;
    let level = (4.0 * ratio.sqrt()).ceil();
    if level < 1.0 {
        1
    } else if level > 4.0 {
        4
    } else {
        level as u8
    }
}

/// Clamp a payload-supplied heatmap level to the five buckets (`normalizeHeatmapLevel`):
/// finite input is rounded then clamped to 0..=4; anything else is 0.
pub fn normalize_heatmap_level(level: f64) -> u8 {
    if !level.is_finite() {
        return 0;
    }
    let rounded = level.round();
    if rounded <= 0.0 {
        0
    } else if rounded >= 4.0 {
        4
    } else {
        rounded as u8
    }
}

/// One daily row input for `month_buckets`; map the host `DailyRow.totals` into
/// this plain struct. `billable_total_tokens` is the original `row.billable_total_tokens`
/// (the month bucket helper does not fall back to total_tokens, unlike summarize).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MonthRow<'a> {
    pub day: &'a str,
    pub billable_total_tokens: u64,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub conversation_count: u64,
}

/// One local-month bucket returned by `month_buckets` (mirrors
/// `bucketRowsByMonth` field names in snake_case).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MonthBucket {
    pub month: String,
    pub input: u64,
    pub cache: u64,
    pub output: u64,
    pub tokens: u64,
    pub conversations: u64,
    pub active_days: u64,
}

/// Aggregate daily rows into local-month buckets sorted by month (`YYYY-MM`).
/// Invalid day keys are skipped. `input` is raw `input_tokens` (cache creation is
/// not added here, deferring to the reference `bucketRowsByMonth`). `active_days`
/// counts rows with billable tokens or conversations. Empty input -> empty Vec.
pub fn month_buckets<'a>(rows: impl IntoIterator<Item = MonthRow<'a>>) -> Vec<MonthBucket> {
    let mut buckets: BTreeMap<String, MonthBucket> = BTreeMap::new();
    for row in rows {
        let Some(day) = check_day_key(row.day) else {
            continue;
        };
        let month = day[..7].to_owned();
        let entry = buckets.entry(month.clone()).or_insert_with(|| MonthBucket {
            month,
            ..MonthBucket::default()
        });
        entry.input = entry.input.saturating_add(row.input_tokens);
        entry.cache = entry.cache.saturating_add(row.cached_input_tokens);
        entry.output = entry.output.saturating_add(row.output_tokens);
        entry.tokens = entry.tokens.saturating_add(row.billable_total_tokens);
        entry.conversations = entry.conversations.saturating_add(row.conversation_count);
        if row.billable_total_tokens > 0 || row.conversation_count > 0 {
            entry.active_days = entry.active_days.saturating_add(1);
        }
    }
    buckets.into_values().collect()
}

/// One row for `summarize_trend_rows`. `billable_tokens` is the value the
/// reference reads as `row.billable_total_tokens ?? row.tokens`; pass the
/// resolved count (host: `totals.billable()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrendRow<'a> {
    pub day: &'a str,
    pub billable_tokens: u64,
    pub conversation_count: u64,
}

/// Totals for the trend detail modal (`summarizeTrendRows`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrendSummary {
    pub tokens: u64,
    pub conversations: u64,
    pub active_days: u64,
    /// `YYYY-MM-DD` of the first day with the strict maximum, or "" when none.
    pub peak_day: String,
    pub peak_value: u64,
    pub avg_per_active_day: u64,
    pub day_count: usize,
}

/// Aggregate daily rows for the trend detail modal. Rows are sorted by day key;
/// active days are days with billable tokens or conversations; the peak is the
/// first day with the strictly highest billable count (ties keep the earlier day);
/// the average is rounded to the nearest integer token count.
pub fn summarize_trend_rows<'a>(rows: impl IntoIterator<Item = TrendRow<'a>>) -> TrendSummary {
    let mut list: Vec<TrendRow<'a>> = rows.into_iter().collect();
    list.sort_by(|left, right| left.day.cmp(right.day));
    let mut summary = TrendSummary {
        day_count: list.len(),
        ..TrendSummary::default()
    };
    for row in &list {
        summary.tokens = summary.tokens.saturating_add(row.billable_tokens);
        summary.conversations = summary.conversations.saturating_add(row.conversation_count);
        if row.billable_tokens > 0 || row.conversation_count > 0 {
            summary.active_days += 1;
        }
        if row.billable_tokens > summary.peak_value {
            summary.peak_value = row.billable_tokens;
            summary.peak_day = check_day_key(row.day).unwrap_or("").to_owned();
        }
    }
    if summary.active_days > 0 {
        let tokens = summary.tokens as u128;
        let active = summary.active_days as u128;
        summary.avg_per_active_day = ((tokens + active / 2) / active) as u64;
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_tokens_uses_english_units_with_one_trimmed_decimal() {
        assert_eq!(compact_tokens(0), "0");
        assert_eq!(compact_tokens(1), "1");
        assert_eq!(compact_tokens(999), "999");
        assert_eq!(compact_tokens(1_000), "1K");
        assert_eq!(compact_tokens(1_500), "1.5K");
        assert_eq!(compact_tokens(195_000), "195K");
        assert_eq!(compact_tokens(195_200), "195.2K");
        assert_eq!(compact_tokens(195_200_000), "195.2M");
        assert_eq!(compact_tokens(1_500_000_000), "1.5B");
        assert_eq!(compact_tokens(2_000_000_000), "2B");
        assert_eq!(compact_tokens(1_234_567_890_123), "1.2T");
    }

    #[test]
    fn compact_tokens_promotes_across_unit_boundaries() {
        assert_eq!(compact_tokens(999_949), "999.9K");
        assert_eq!(compact_tokens(999_950), "1M");
        assert_eq!(compact_tokens(999_999), "1M");
        assert_eq!(compact_tokens(999_950_000), "1B");
        assert_eq!(compact_tokens(1_000_000_000_000_000), "1000T");
        assert!(compact_tokens(u64::MAX).ends_with('T'));
    }

    #[test]
    fn full_tokens_groups_every_digit() {
        assert_eq!(full_tokens(0), "0");
        assert_eq!(full_tokens(999), "999");
        assert_eq!(full_tokens(1_000), "1,000");
        assert_eq!(full_tokens(1_234), "1,234");
        assert_eq!(full_tokens(18_422_310), "18,422,310");
        assert_eq!(full_tokens(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn share_pct_clamps_and_trims_only_an_all_zero_fraction() {
        assert_eq!(share_pct(0.0), "0%");
        assert_eq!(share_pct(50.0), "50%");
        assert_eq!(share_pct(77.08), "77.1%");
        assert_eq!(share_pct(16.29), "16.3%");
        assert_eq!(share_pct(0.54), "0.5%");
        assert_eq!(share_pct(100.0), "100%");
        assert_eq!(share_pct(100.4), "100%");
        assert_eq!(share_pct(-3.0), "0%");
        assert_eq!(share_pct(f64::NAN), "0%");
        assert_eq!(share_pct(f64::INFINITY), "0%");
        assert_eq!(share_pct_digits(12.345, 2), "12.35%");
        assert_eq!(share_pct_digits(12.345, 9), "12.3%");
        assert_eq!(share_pct_digits(50.0, 0), "50%");
        assert_eq!(share_pct_digits(12.3, 2), "12.30%");
    }

    #[test]
    fn cache_hit_rate_is_the_cached_share_of_every_prompt_token() {
        assert_eq!(prompt_tokens(100, 300, 0), 400);
        assert_eq!(prompt_tokens(100, 100, 200), 400);
        assert_eq!(prompt_tokens(0, 0, 0), 0);
        assert_eq!(cache_hit_pct(100, 300, 0), Some(75.0));
        assert_eq!(cache_hit_pct(0, 300, 0), Some(100.0));
        assert_eq!(cache_hit_pct(300, 0, 0), Some(0.0));
        assert_eq!(cache_hit_pct(100, 100, 200), Some(25.0));
        assert_eq!(cache_hit_pct(0, 0, 0), None);
    }

    #[test]
    fn cost_state_separates_the_five_kinds() {
        assert_eq!(cost_state_kind(None, 0, 0, 0), CostStateKind::None);
        assert_eq!(cost_state_kind(Some(0.0), 0, 0, 0), CostStateKind::None);
        assert_eq!(cost_state_kind(None, 2, 1_000, 0), CostStateKind::Unpriced);
        assert_eq!(
            cost_state_kind(Some(f64::NAN), 0, 1_000, 0),
            CostStateKind::Unpriced
        );
        assert_eq!(
            cost_state_kind(Some(0.4), 1, 1_000, 0),
            CostStateKind::Partial
        );
        assert_eq!(cost_state_kind(Some(0.0), 0, 1_000, 0), CostStateKind::Zero);
        assert_eq!(
            cost_state_kind(Some(2.25), 0, 1_000, 0),
            CostStateKind::Priced
        );
        assert_eq!(cost_state_kind(None, 0, 0, 1), CostStateKind::Unpriced);
        assert_eq!(CostStateKind::Partial.as_str(), "partial");
    }

    #[test]
    fn format_cost_amount_keeps_two_or_six_fraction_digits() {
        assert_eq!(format_cost_amount(1.5), "¥1.50");
        assert_eq!(format_cost_amount(0.4), "¥0.40");
        assert_eq!(format_cost_amount(0.1234), "¥0.1234");
        assert_eq!(format_cost_amount(0.123456), "¥0.123456");
        assert_eq!(format_cost_amount(0.1234567), "¥0.123457");
        assert_eq!(format_cost_amount(0.000001), "¥0.000001");
        assert_eq!(format_cost_amount(0.0), "¥0.00");
        assert_eq!(format_cost_amount(12.0), "¥12.00");
        assert_eq!(format_cost_amount(1234.5), "¥1,234.50");
        assert_eq!(format_cost_amount(0.9999999), "¥1.00");
        assert_eq!(format_cost_amount(-1.5), "¥-1.50");
        assert_eq!(format_cost_amount(f64::NAN), "¥0.00");
        assert_eq!(format_cost_amount_marked(0.4, 1), "¥0.40+");
        assert_eq!(format_cost_amount_marked(1.5, 0), "¥1.50");
    }

    #[test]
    fn duration_text_floors_minutes_and_localizes() {
        assert_eq!(duration_parts(0.0), (0, 0));
        assert_eq!(duration_parts(59.0), (0, 0));
        assert_eq!(duration_parts(60.0), (0, 1));
        assert_eq!(duration_parts(3661.0), (1, 1));
        assert_eq!(duration_parts(-15.0), (0, 0));
        assert_eq!(duration_parts(f64::NAN), (0, 0));
        assert_eq!(duration_text(3661.0), "1 小时 1 分");
        assert_eq!(duration_text(3600.0), "1 小时 0 分");
        assert_eq!(duration_text_lang(3661.0, UsageLang::EnUs), "1 h 1 min");
        assert_eq!(duration_text_lang(3661.0, UsageLang::ZhTw), "1 小時 1 分");
    }

    #[test]
    fn relative_time_rounds_with_the_same_steps_as_the_reference() {
        let now = 1_700_000_000_i64;
        assert_eq!(relative_time(now, now), "刚刚");
        assert_eq!(relative_time(now, now - 59), "刚刚");
        assert_eq!(relative_time(now, now - 60), "1 分钟前");
        assert_eq!(relative_time(now, now - 59 * 60), "59 分钟前");
        assert_eq!(relative_time(now, now - 60 * 60), "1 小时前");
        assert_eq!(relative_time(now, now - 24 * 3600), "昨天");
        assert_eq!(relative_time(now, now - 2 * 24 * 3600), "2 天前");
        assert_eq!(relative_time(now, now + 100), "刚刚");
        assert_eq!(
            relative_time_lang(now, now - 5 * 60, UsageLang::EnUs),
            "5 min ago"
        );
        assert_eq!(
            relative_time_lang(now, now - 5 * 3600, UsageLang::EnUs),
            "5 h ago"
        );
        assert_eq!(
            relative_time_lang(now, now - 3 * 24 * 3600, UsageLang::EnUs),
            "3 d ago"
        );
        assert_eq!(
            relative_time_lang(now, now - 5 * 60, UsageLang::ZhTw),
            "5 分鐘前"
        );
        assert_eq!(
            relative_time_lang(now, now - 5 * 3600, UsageLang::ZhTw),
            "5 小時前"
        );
        assert_eq!(
            relative_time_lang(now, now - 2 * 24 * 3600, UsageLang::ZhTw),
            "2 天前"
        );
    }

    #[test]
    fn to_day_key_and_day_label_validate_and_localize() {
        assert_eq!(to_day_key("2026-10-21"), Some("2026-10-21"));
        assert_eq!(to_day_key("  2026-10-21  "), Some("2026-10-21"));
        assert_eq!(to_day_key("2026-1-1"), None);
        assert_eq!(to_day_key("not-a-day"), None);
        assert_eq!(day_label("2026-10-21"), "2026年10月21日");
        assert_eq!(day_label("2026-01-05"), "2026年1月5日");
        assert_eq!(
            day_label_lang("2026-10-21", UsageLang::EnUs),
            "October 21, 2026"
        );
        assert_eq!(
            day_label_lang("2026-01-05", UsageLang::EnUs),
            "January 5, 2026"
        );
        assert_eq!(
            day_label_lang("2026-10-21", UsageLang::ZhTw),
            "2026年10月21日"
        );
        assert_eq!(day_label("not-a-day"), "not-a-day");
        assert_eq!(day_label(""), "");
    }

    #[test]
    fn heatmap_levels_use_quarter_bands_and_hourly_uses_sqrt() {
        assert_eq!(heatmap_level(0, 100), 0);
        assert_eq!(heatmap_level(25, 100), 1);
        assert_eq!(heatmap_level(26, 100), 2);
        assert_eq!(heatmap_level(50, 100), 2);
        assert_eq!(heatmap_level(51, 100), 3);
        assert_eq!(heatmap_level(75, 100), 3);
        assert_eq!(heatmap_level(76, 100), 4);
        assert_eq!(heatmap_level(100, 100), 4);
        assert_eq!(heatmap_level(1, 0), 0);
        assert_eq!(heatmap_level(1, 3), 2);
        assert_eq!(hourly_heatmap_level(0, 100), 0);
        assert_eq!(hourly_heatmap_level(1, 100), 1);
        assert_eq!(hourly_heatmap_level(25, 100), 2);
        assert_eq!(hourly_heatmap_level(100, 100), 4);
        assert_eq!(hourly_heatmap_level(1, 1), 4);
        assert_eq!(hourly_heatmap_level(1, 0), 0);
        assert_eq!(normalize_heatmap_level(0.0), 0);
        assert_eq!(normalize_heatmap_level(5.0), 4);
        assert_eq!(normalize_heatmap_level(-1.0), 0);
        assert_eq!(normalize_heatmap_level(2.6), 3);
        assert_eq!(normalize_heatmap_level(f64::NAN), 0);
    }

    #[test]
    fn month_buckets_aggregate_by_local_month() {
        let rows = [
            MonthRow {
                day: "2026-01-31",
                billable_total_tokens: 100,
                input_tokens: 40,
                cached_input_tokens: 50,
                output_tokens: 10,
                conversation_count: 2,
            },
            MonthRow {
                day: "2026-02-01",
                billable_total_tokens: 200,
                input_tokens: 60,
                cached_input_tokens: 120,
                output_tokens: 20,
                conversation_count: 3,
            },
            MonthRow {
                day: "2026-02-20",
                billable_total_tokens: 0,
                input_tokens: 0,
                cached_input_tokens: 0,
                output_tokens: 0,
                conversation_count: 0,
            },
            MonthRow {
                day: "2026-02-21",
                billable_total_tokens: 50,
                input_tokens: 25,
                cached_input_tokens: 20,
                output_tokens: 5,
                conversation_count: 1,
            },
            MonthRow {
                day: "not-a-day",
                billable_total_tokens: 999,
                ..MonthRow::default()
            },
        ];
        let buckets = month_buckets(rows);
        assert_eq!(buckets.len(), 2);
        assert_eq!(
            buckets[0],
            MonthBucket {
                month: "2026-01".into(),
                input: 40,
                cache: 50,
                output: 10,
                tokens: 100,
                conversations: 2,
                active_days: 1
            }
        );
        assert_eq!(
            buckets[1],
            MonthBucket {
                month: "2026-02".into(),
                input: 85,
                cache: 140,
                output: 25,
                tokens: 250,
                conversations: 4,
                active_days: 2
            }
        );
        assert!(month_buckets(std::iter::empty::<MonthRow<'static>>()).is_empty());
    }

    #[test]
    fn summarize_trend_rows_finds_peak_and_active_day_average() {
        let rows = [
            TrendRow {
                day: "2026-03-02",
                billable_tokens: 100,
                conversation_count: 1,
            },
            TrendRow {
                day: "2026-03-01",
                billable_tokens: 300,
                conversation_count: 4,
            },
            TrendRow {
                day: "2026-03-03",
                billable_tokens: 0,
                conversation_count: 0,
            },
            TrendRow {
                day: "2026-03-04",
                billable_tokens: 200,
                conversation_count: 2,
            },
        ];
        let stats = summarize_trend_rows(rows);
        assert_eq!(stats.tokens, 600);
        assert_eq!(stats.conversations, 7);
        assert_eq!(stats.active_days, 3);
        assert_eq!(stats.peak_day, "2026-03-01");
        assert_eq!(stats.peak_value, 300);
        assert_eq!(stats.avg_per_active_day, 200);
        assert_eq!(stats.day_count, 4);
        let empty = summarize_trend_rows(Vec::<TrendRow>::new());
        assert_eq!(empty, TrendSummary::default());
    }

    #[test]
    fn usage_lang_code_round_trips() {
        assert_eq!(UsageLang::from_code("zh-CN"), UsageLang::ZhCn);
        assert_eq!(UsageLang::from_code("en-US"), UsageLang::EnUs);
        assert_eq!(UsageLang::from_code("zh-TW"), UsageLang::ZhTw);
        assert_eq!(UsageLang::from_code("nonsense"), UsageLang::ZhCn);
        assert_eq!(UsageLang::EnUs.code(), "en-US");
    }
}
