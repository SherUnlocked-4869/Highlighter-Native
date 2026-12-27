//! Usage report exchange: usage-daily-aggregate v1 JSON/CSV export, strict
//! import validation, content-derived snapshot identities, and the imported
//! aggregate snapshot store (snapshots.json beside usage.json).
//!
//! The report is aggregate-only: no prompts, paths, titles or tool arguments.
//! Snapshot ids follow the original identity byte-for-byte for ASCII report
//! values (hand-built JSON with the original key order and JS number text);
//! see snapshot_id_for_parts.

use super::pricing::{CostState, PriceTable, cost_state};
use super::query::{self, QuerySpec};
use super::store::{Store, StoreError, UsageData};
use super::time::{self, Period, RangeError, TimeZone};
use super::types::{Source, Totals};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub const REPORT_SCHEMA_VERSION: u32 = 1;
pub const REPORT_KIND: &str = "usage-daily-aggregate";
pub const PRICE_SCHEMA_VERSION: u32 = 2;
pub const PRICE_CURRENCY: &str = "CNY";
pub const PRICE_UNIT: &str = "CNY per 1M tokens";
pub const UNKNOWN_PRICE_MARKER: &str = "unknown";
pub const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REPORT_DAYS: usize = 4000;
pub const MAX_RANGE_DAYS: usize = 800;
pub const MAX_SNAPSHOTS: usize = 240;
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

const DEDUPE_MODE: &str = "bucket-identity";
const DEDUPE_TEXT: &str = "Each (source, model, UTC hour) bucket is stored once as an absolute snapshot: a rescan replaces that bucket, and a duplicated or rotated log line cannot create a second bucket. Buckets are then folded into one local calendar day in the report timezone. Exports that cover the same days are not additive with each other.";
const TOKEN_SEMANTICS_TEXT: &str = "input = uncached prompt tokens; cacheRead = prompt tokens served from cache; cacheWrite = prompt tokens written to cache (charged at the optional cache-write rate, else the input rate); output = completion tokens; total = billable_total_tokens (falls back to total_tokens).";
const UNKNOWN_PRICE_TEXT: &str = "Unknown: usage was recorded for a model with no effective price on that day. It is not zero cost.";
const NOTE_AGGREGATE_ONLY: &str = "Aggregated daily totals only: no prompts, tool arguments, project paths or session titles are included.";
const NOTE_IDEMPOTENT: &str = "Import is idempotent by snapshotId; snapshots with overlapping sources and date ranges are refused rather than merged.";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportError {
    TooLarge,
    InvalidJson,
    NotObject,
    UnsupportedSchemaVersion,
    WrongKind,
    BadSnapshotId,
    MissingSource,
    MissingPeriod,
    PeriodOrder,
    PeriodTooLong,
    NoDailyRows,
    TooManyDailyRows,
    InvalidDailyRow,
    DayOutsidePeriod,
    DuplicateDay,
    IdentityMismatch,
    InvalidRange(RangeError),
    HashFailed,
}

impl ReportError {
    pub fn message(&self) -> String {
        match self {
            ReportError::TooLarge => "导入的报告超过 8 MiB 上限。".to_owned(),
            ReportError::InvalidJson => "报告不是有效的 JSON。".to_owned(),
            ReportError::NotObject => "报告必须是 JSON 对象。".to_owned(),
            ReportError::UnsupportedSchemaVersion => "不支持的报告 schemaVersion（仅支持 1）。".to_owned(),
            ReportError::WrongKind => "报告 kind 不是 usage-daily-aggregate。".to_owned(),
            ReportError::BadSnapshotId => "报告缺少有效的 snapshotId（应为 sha256: 加 16–64 位小写十六进制）。".to_owned(),
            ReportError::MissingSource => "报告没有可识别的用量来源。".to_owned(),
            ReportError::MissingPeriod => "报告缺少有效的日期区间。".to_owned(),
            ReportError::PeriodOrder => "报告区间开始日期晚于结束日期。".to_owned(),
            ReportError::PeriodTooLong => "报告区间超过 800 天。".to_owned(),
            ReportError::NoDailyRows => "报告没有每日汇总行。".to_owned(),
            ReportError::TooManyDailyRows => "报告每日汇总行超过 4000 条。".to_owned(),
            ReportError::InvalidDailyRow => "报告包含无效的每日汇总行。".to_owned(),
            ReportError::DayOutsidePeriod => "报告的每日汇总行日期无效或超出报告区间。".to_owned(),
            ReportError::DuplicateDay => "报告包含重复日期的每日汇总行。".to_owned(),
            ReportError::IdentityMismatch => "报告 snapshotId 与内容不一致（文件被修改或身份损坏）。".to_owned(),
            ReportError::InvalidRange(e) => match e {
                RangeError::Invalid => "查询区间无效。".to_owned(),
                RangeError::Order => "查询区间开始日期晚于结束日期。".to_owned(),
                RangeError::Future => "自定义查询区间不能晚于今天。".to_owned(),
                RangeError::Span => "查询区间超过 800 天。".to_owned(),
            },
            ReportError::HashFailed => "无法计算报告的快照身份。".to_owned(),
        }
    }
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message()) }
}
impl std::error::Error for ReportError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExchangeError {
    Report(ReportError),
    Store(StoreError),
    CorruptSnapshots,
    Overlap,
    TooManySnapshots,
}

impl ExchangeError {
    pub fn message(&self) -> String {
        match self {
            ExchangeError::Report(error) => error.message(),
            ExchangeError::Store(error) => error.message().to_owned(),
            ExchangeError::CorruptSnapshots => "已导入快照文件损坏，无法读取。".to_owned(),
            ExchangeError::Overlap => "该聚合快照的日期区间与已导入快照重叠，已拒绝合并。".to_owned(),
            ExchangeError::TooManySnapshots => "最多可导入 240 个聚合快照。".to_owned(),
        }
    }
}
impl std::fmt::Display for ExchangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message()) }
}
impl std::error::Error for ExchangeError {}
impl From<ReportError> for ExchangeError {
    fn from(value: ReportError) -> Self { ExchangeError::Report(value) }
}
impl From<StoreError> for ExchangeError {
    fn from(value: StoreError) -> Self { ExchangeError::Store(value) }
}

// ---------------------------------------------------------------------------
// Report document (original buildUsageReport shape)
// ---------------------------------------------------------------------------

fn serialize_number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.is_finite() && *value >= 0.0 && value.fract() == 0.0 && *value <= u64::MAX as f64 {
        serializer.serialize_u64(*value as u64)
    } else {
        serializer.serialize_f64(*value)
    }
}

fn serialize_opt_number<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(number) => serialize_number(number, serializer),
        None => serializer.serialize_none(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportApp {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportPeriod {
    pub period: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFilters {
    pub model: Option<String>,
    pub project: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportDedupe {
    pub mode: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportTokenSemantics {
    pub input: String,
    pub cache_read: String,
    pub cache_write: String,
    pub output: String,
    pub total: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportUnknownPrice {
    pub marker: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportUnpricedModels {
    pub count: usize,
    pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportPriceRow {
    pub model: String,
    #[serde(serialize_with = "serialize_number")]
    pub input: f64,
    #[serde(serialize_with = "serialize_number")]
    pub cached: f64,
    #[serde(serialize_with = "serialize_opt_number")]
    pub cached_write: Option<f64>,
    #[serde(serialize_with = "serialize_number")]
    pub output: f64,
    pub effective_from: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportPricing {
    pub schema_version: u32,
    pub mode: String,
    pub currency: String,
    pub unit: String,
    pub version: Option<String>,
    pub effective_dates: bool,
    pub cache_write_rate: String,
    pub table: Vec<ReportPriceRow>,
}

impl Default for ReportPricing {
    fn default() -> Self {
        Self {
            schema_version: PRICE_SCHEMA_VERSION,
            mode: "none".to_owned(),
            currency: PRICE_CURRENCY.to_owned(),
            unit: PRICE_UNIT.to_owned(),
            version: None,
            effective_dates: false,
            cache_write_rate: "input".to_owned(),
            table: Vec::new(),
        }
    }
}

/// One normalized daily row. Field order and names mirror the original JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportDay {
    pub day: String,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub total: u64,
    #[serde(serialize_with = "serialize_opt_number")]
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
    pub price_state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportTotals {
    pub days: usize,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub total: u64,
    #[serde(serialize_with = "serialize_opt_number")]
    pub cost_cny: Option<f64>,
    pub unpriced_model_days: u64,
    pub unpriced_days: u64,
    pub partial_days: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema_version: u32,
    pub kind: String,
    pub generated_at: Option<String>,
    pub app: ReportApp,
    pub time_zone: String,
    pub period: ReportPeriod,
    pub sources: Vec<String>,
    pub source_labels: BTreeMap<String, String>,
    pub filters: ReportFilters,
    pub dedupe: ReportDedupe,
    pub token_semantics: ReportTokenSemantics,
    pub pricing: ReportPricing,
    pub unknown_price: ReportUnknownPrice,
    pub daily: Vec<ReportDay>,
    pub totals: ReportTotals,
    pub unpriced_models: ReportUnpricedModels,
    pub notes: Vec<String>,
    pub snapshot_id: String,
}

fn dedupe_default() -> ReportDedupe {
    ReportDedupe { mode: DEDUPE_MODE.to_owned(), text: DEDUPE_TEXT.to_owned() }
}

fn token_semantics_default() -> ReportTokenSemantics {
    ReportTokenSemantics {
        input: "uncached prompt tokens".to_owned(),
        cache_read: "prompt tokens read from cache".to_owned(),
        cache_write: "prompt tokens written to cache".to_owned(),
        output: "completion tokens".to_owned(),
        total: "billable_total_tokens (fallback total_tokens)".to_owned(),
        text: TOKEN_SEMANTICS_TEXT.to_owned(),
    }
}

fn unknown_price_default() -> ReportUnknownPrice {
    ReportUnknownPrice { marker: UNKNOWN_PRICE_MARKER.to_owned(), text: UNKNOWN_PRICE_TEXT.to_owned() }
}

fn default_notes() -> Vec<String> {
    vec![NOTE_AGGREGATE_ONLY.to_owned(), NOTE_IDEMPOTENT.to_owned()]
}

// ---------------------------------------------------------------------------
// Numeric helpers and JS-compatible number text
// ---------------------------------------------------------------------------

fn normalize_cost(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite() && *number >= 0.0).map(|number| if number == 0.0 { 0.0 } else { number })
}

/// ECMAScript Number::toString(10) formatting for finite numbers. Used both by
/// the snapshot identity (JSON.stringify compatibility) and CSV cost cells.
pub fn js_number_string(value: f64) -> String {
    if value.is_nan() || value.is_infinite() {
        return "null".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let negative = value < 0.0;
    let abs = value.abs();
    let scientific = format!("{abs:e}");
    let Some((mantissa, exponent_text)) = scientific.split_once('e') else {
        return if negative { format!("-{abs}") } else { abs.to_string() };
    };
    let Ok(exponent) = exponent_text.parse::<i32>() else {
        return if negative { format!("-{abs}") } else { abs.to_string() };
    };
    let mut digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let k = digits.len() as i32;
    let n = exponent + 1;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        if exponent >= 0 { out.push('+'); }
        out.push_str(&exponent.to_string());
    }
    out
}

fn price_state_for(totals: &Totals, cost: Option<f64>, unpriced_models: u64) -> String {
    match cost_state(totals, cost, unpriced_models) {
        CostState::None => "none",
        CostState::Unpriced => "unpriced",
        CostState::Partial => "partial",
        CostState::Zero => "zero",
        CostState::Priced => "priced",
    }.to_owned()
}

fn sum_rows(rows: &[ReportDay]) -> ReportTotals {
    let mut totals = ReportTotals { days: rows.len(), ..ReportTotals::default() };
    for row in rows {
        totals.input = totals.input.saturating_add(row.input);
        totals.cache_read = totals.cache_read.saturating_add(row.cache_read);
        totals.cache_write = totals.cache_write.saturating_add(row.cache_write);
        totals.output = totals.output.saturating_add(row.output);
        totals.total = totals.total.saturating_add(row.total);
        if let Some(cost) = row.cost_cny {
            totals.cost_cny = Some(totals.cost_cny.unwrap_or(0.0) + cost);
        }
        totals.unpriced_model_days = totals.unpriced_model_days.saturating_add(row.unpriced_models);
        match row.price_state.as_str() {
            "unpriced" => totals.unpriced_days = totals.unpriced_days.saturating_add(1),
            "partial" => totals.partial_days = totals.partial_days.saturating_add(1),
            _ => {}
        }
    }
    totals
}

fn is_day_key(value: &str) -> bool {
    value.is_ascii() && value.len() == 10 && time::parse_day(value).is_some()
}

fn period_label(period: Period) -> &'static str {
    match period {
        Period::Today => "day",
        Period::Last7 => "week",
        Period::Last30 => "month",
        Period::Last90 => "quarter",
        Period::All => "total",
        Period::Custom => "custom",
    }
}

fn time_zone_label(tz: TimeZone) -> String {
    match tz {
        TimeZone::Utc => "UTC".to_owned(),
        TimeZone::Local => "Local".to_owned(),
        TimeZone::Fixed(minutes) => {
            let sign = if minutes < 0 { '-' } else { '+' };
            let abs = minutes.abs();
            format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
        }
    }
}

fn normalize_time_zone(value: Option<&Value>) -> String {
    match value.and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() && text.trim() == text => text.to_owned(),
        _ => "UTC".to_owned(),
    }
}

fn format_iso_ms(epoch_ms: i64) -> String {
    let days = epoch_ms.div_euclid(86_400_000);
    let ms_of_day = epoch_ms.rem_euclid(86_400_000);
    let (year, month, day) = time::civil_from_days(days);
    let seconds = ms_of_day / 1000;
    let millis = ms_of_day % 1000;
    let hour = seconds / 3600;
    let minute = (seconds % 3600) / 60;
    let second = seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn format_now_iso(now_epoch_seconds: i64) -> String {
    format_iso_ms(now_epoch_seconds.saturating_mul(1000))
}

/// Parses the ISO-8601 subset the app emits (plus numeric offsets) to UTC
/// milliseconds. Returns None for unparsable strings, matching Date.parse
/// failure in the original parser.
fn parse_generated_at_ms(input: &str) -> Option<i64> {
    let text = input.trim();
    if text.is_empty() || !text.is_ascii() {
        return None;
    }
    if text.len() == 10 {
        let day = time::parse_day(text)?;
        return Some(day * 86_400_000);
    }
    let bytes = text.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let days = time::parse_day(&text[0..10])?;
    let hour: i64 = text[11..13].parse().ok()?;
    let minute: i64 = text[14..16].parse().ok()?;
    let second: i64 = text[17..19].parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }
    let mut pos = 19usize;
    let mut millis = 0i64;
    if pos < bytes.len() && bytes[pos] == b'.' {
        pos += 1;
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == start {
            return None;
        }
        let fraction = &bytes[start..pos];
        for index in 0..3 {
            let digit = fraction.get(index).map_or(0, |b| i64::from(*b - b'0'));
            millis = millis * 10 + digit;
        }
    }
    let mut offset_minutes = 0i64;
    if pos < bytes.len() {
        match bytes[pos] {
            b'Z' | b'z' => {
                pos += 1;
                if pos != bytes.len() {
                    return None;
                }
            }
            b'+' | b'-' => {
                let sign = if bytes[pos] == b'-' { -1 } else { 1 };
                pos += 1;
                let rest = &text[pos..];
                let (hour_text, minute_text) = if rest.len() == 5 && rest.as_bytes()[2] == b':' {
                    (&rest[0..2], &rest[3..5])
                } else if rest.len() == 4 {
                    (&rest[0..2], &rest[2..4])
                } else if rest.len() == 2 {
                    (&rest[0..2], "00")
                } else {
                    return None;
                };
                let off_hour: i64 = hour_text.parse().ok()?;
                let off_minute: i64 = minute_text.parse().ok()?;
                if off_hour > 23 || off_minute > 59 {
                    return None;
                }
                offset_minutes = sign * (off_hour * 60 + off_minute);
            }
            _ => return None,
        }
    }
    Some(days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1000 + millis - offset_minutes * 60_000)
}

fn normalize_generated_at(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    parse_generated_at_ms(text).map(format_iso_ms)
}

// ---------------------------------------------------------------------------
// JS Value coercion (mirrors Number(), count() and costValue())
// ---------------------------------------------------------------------------

fn parse_js_number_str(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    if trimmed == "Infinity" || trimmed == "+Infinity" {
        return Some(f64::INFINITY);
    }
    if trimmed == "-Infinity" {
        return Some(f64::NEG_INFINITY);
    }
    let (sign, digits) = if let Some(rest) = trimmed.strip_prefix('-') {
        (-1.0, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (1.0, rest)
    } else {
        (1.0, trimmed)
    };
    if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16).ok().map(|value| sign * value as f64);
    }
    if let Some(binary) = digits.strip_prefix("0b").or_else(|| digits.strip_prefix("0B")) {
        return u64::from_str_radix(binary, 2).ok().map(|value| sign * value as f64);
    }
    if let Some(octal) = digits.strip_prefix("0o").or_else(|| digits.strip_prefix("0O")) {
        return u64::from_str_radix(octal, 8).ok().map(|value| sign * value as f64);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) {
        return None;
    }
    digits.parse::<f64>().ok().map(|value| sign * value)
}

fn value_to_js_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => parse_js_number_str(text),
        Value::Bool(true) => Some(1.0),
        Value::Bool(false) => Some(0.0),
        Value::Null => Some(0.0),
        _ => None,
    }
}

fn count_json(value: Option<&Value>) -> u64 {
    let number = value.and_then(value_to_js_number);
    match number {
        Some(number) if number.is_finite() && number > 0.0 => {
            let truncated = number.trunc();
            if truncated >= u64::MAX as f64 { u64::MAX } else { truncated as u64 }
        }
        _ => 0,
    }
}

fn cost_json(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    if value.is_null() {
        return None;
    }
    let number = value_to_js_number(value)?;
    if number.is_finite() && number >= 0.0 {
        Some(if number == 0.0 { 0.0 } else { number })
    } else {
        None
    }
}

fn field_primary_alias<'a>(object: &'a serde_json::Map<String, Value>, primary: &str, alias: &str) -> Option<&'a Value> {
    match object.get(primary) {
        Some(value) if !value.is_null() => Some(value),
        _ => object.get(alias),
    }
}

// ---------------------------------------------------------------------------
// Snapshot identity (SHA-256 over original JSON.stringify identity text)
// ---------------------------------------------------------------------------

fn sha256_hex(bytes: &[u8]) -> Result<String, ReportError> {
    let mut hash = crate::sha256::Sha256::new().map_err(|_| ReportError::HashFailed)?;
    hash.update(bytes).map_err(|_| ReportError::HashFailed)?;
    let digest = hash.finish().map_err(|_| ReportError::HashFailed)?;
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

fn push_json_string(out: &mut String, value: &str) {
    match serde_json::to_string(value) {
        Ok(text) => out.push_str(&text),
        Err(_) => out.push_str("\"\""),
    }
}

fn push_js_number(out: &mut String, value: f64) {
    out.push_str(&js_number_string(value));
}

fn push_js_u64(out: &mut String, value: u64) {
    push_js_number(out, value as f64);
}

/// Builds the original snapshot identity JSON text. It mirrors the fields and
/// order of the original snapshotIdFor identity object and JSON.stringify
/// number/null text:
/// {"schemaVersion":1,"kind":...,"timeZone":...,"sources":[...],"from":...,"to":...,"daily":[[day,input,cacheRead,cacheWrite,output,total,costCny,unpricedModels],...]}
pub fn snapshot_identity_json(
    schema_version: u32,
    kind: &str,
    time_zone: &str,
    sources: &[String],
    from: &str,
    to: &str,
    daily: &[ReportDay],
) -> String {
    let mut out = String::new();
    out.push_str("{\"schemaVersion\":");
    push_js_number(&mut out, schema_version as f64);
    out.push_str(",\"kind\":");
    push_json_string(&mut out, kind);
    out.push_str(",\"timeZone\":");
    push_json_string(&mut out, time_zone);
    out.push_str(",\"sources\":[");
    for (index, source) in sources.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_json_string(&mut out, source);
    }
    out.push_str("],\"from\":");
    push_json_string(&mut out, from);
    out.push_str(",\"to\":");
    push_json_string(&mut out, to);
    out.push_str(",\"daily\":[");
    for (index, row) in daily.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        push_json_string(&mut out, &row.day);
        out.push(',');
        push_js_u64(&mut out, row.input);
        out.push(',');
        push_js_u64(&mut out, row.cache_read);
        out.push(',');
        push_js_u64(&mut out, row.cache_write);
        out.push(',');
        push_js_u64(&mut out, row.output);
        out.push(',');
        push_js_u64(&mut out, row.total);
        out.push(',');
        match row.cost_cny {
            Some(cost) => push_js_number(&mut out, cost),
            None => out.push_str("null"),
        }
        out.push(',');
        push_js_u64(&mut out, row.unpriced_models);
        out.push(']');
    }
    out.push_str("]}");
    out
}

/// Computes SHA-256 of snapshot_identity_json(...) and returns sha256:<hex>.
pub fn snapshot_id_for_parts(
    schema_version: u32,
    kind: &str,
    time_zone: &str,
    sources: &[String],
    from: &str,
    to: &str,
    daily: &[ReportDay],
) -> Result<String, ReportError> {
    let text = snapshot_identity_json(schema_version, kind, time_zone, sources, from, to, daily);
    let digest = sha256_hex(text.as_bytes())?;
    Ok(format!("sha256:{digest}"))
}

fn is_report_id(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    (16..=64).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ---------------------------------------------------------------------------
// Build report
// ---------------------------------------------------------------------------

/// Builds the original usage-daily-aggregate v1 document from the host query
/// layer. now is epoch seconds and is used for generatedAt.
pub fn build_report(data: &UsageData, spec: &QuerySpec, app_version: &str, now: i64) -> Result<Report, ReportError> {
    let daily = query::daily(data, spec).map_err(ReportError::InvalidRange)?;
    let breakdown = query::breakdown(data, spec).map_err(ReportError::InvalidRange)?;

    let mut rows: Vec<ReportDay> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for row in &daily.rows {
        if !is_day_key(&row.day) || !seen.insert(row.day.clone()) {
            continue;
        }
        let total = if row.totals.billable_total_tokens != 0 { row.totals.billable_total_tokens } else { row.totals.total_tokens };
        let cost_cny = normalize_cost(row.cost_cny);
        let unpriced_models = row.unpriced_models;
        let price_state = price_state_for(&row.totals, cost_cny, unpriced_models);
        rows.push(ReportDay {
            day: row.day.clone(),
            input: row.totals.input_tokens,
            cache_read: row.totals.cached_input_tokens,
            cache_write: row.totals.cache_creation_input_tokens,
            output: row.totals.output_tokens,
            total,
            cost_cny,
            unpriced_models,
            price_state,
        });
    }
    rows.sort_by(|left, right| left.day.cmp(&right.day));

    let from = if is_day_key(&daily.from) { daily.from } else { rows.first().map_or_else(String::new, |row| row.day.clone()) };
    let to = if is_day_key(&daily.to) { daily.to } else { rows.last().map_or_else(String::new, |row| row.day.clone()) };

    let sources: Vec<String> = if spec.sources.is_empty() {
        Source::ALL.iter().map(|source| source.as_str().to_owned()).collect()
    } else {
        spec.sources.iter().map(|source| source.as_str().to_owned()).collect()
    };
    let mut source_labels = BTreeMap::new();
    for source in &sources {
        let label = Source::parse(source).map_or(source.as_str(), |parsed| parsed.label()).to_owned();
        source_labels.insert(source.clone(), label);
    }

    let price_table = PriceTable::new(&data.prices);
    let price_rows: Vec<ReportPriceRow> = price_table.rows().iter().map(|row| ReportPriceRow {
        model: row.model.clone(),
        input: row.input,
        cached: row.cached,
        cached_write: row.cached_write,
        output: row.output,
        effective_from: if row.effective_from.is_empty() { None } else { Some(row.effective_from.clone()) },
    }).collect();
    let pricing = ReportPricing {
        schema_version: PRICE_SCHEMA_VERSION,
        mode: if price_rows.is_empty() { "none".to_owned() } else { "manual".to_owned() },
        currency: PRICE_CURRENCY.to_owned(),
        unit: PRICE_UNIT.to_owned(),
        version: if price_rows.is_empty() { None } else { price_table.version },
        effective_dates: price_rows.iter().any(|row| row.effective_from.is_some()),
        cache_write_rate: if price_rows.iter().any(|row| row.cached_write.is_some()) { "explicit".to_owned() } else { "input".to_owned() },
        table: price_rows,
    };

    let mut unpriced_names: Vec<String> = breakdown.models.iter().filter(|model| model.pricing == "none").map(|model| model.model.clone()).collect();
    unpriced_names.sort();
    let unpriced_models = ReportUnpricedModels { count: unpriced_names.len(), names: unpriced_names };

    let model = spec.model.as_ref().filter(|value| !value.is_empty()).cloned();
    let project = spec.project.as_ref().filter(|value| !value.is_empty()).map(|_| "filtered".to_owned());

    let totals = sum_rows(&rows);
    let mut report = Report {
        schema_version: REPORT_SCHEMA_VERSION,
        kind: REPORT_KIND.to_owned(),
        generated_at: Some(format_now_iso(now)),
        app: ReportApp { name: "Highlighter".to_owned(), version: app_version.to_owned() },
        time_zone: time_zone_label(spec.tz),
        period: ReportPeriod { period: period_label(spec.period).to_owned(), from, to },
        sources,
        source_labels,
        filters: ReportFilters { model, project },
        dedupe: dedupe_default(),
        token_semantics: token_semantics_default(),
        pricing,
        unknown_price: unknown_price_default(),
        daily: rows,
        totals,
        unpriced_models,
        notes: default_notes(),
        snapshot_id: String::new(),
    };
    report.snapshot_id = snapshot_id_for_parts(
        report.schema_version,
        &report.kind,
        &report.time_zone,
        &report.sources,
        &report.period.from,
        &report.period.to,
        &report.daily,
    )?;
    Ok(report)
}

// ---------------------------------------------------------------------------
// JSON / CSV serialization
// ---------------------------------------------------------------------------

fn csv_field(value: &str) -> String {
    if value.bytes().any(|byte| matches!(byte, b',' | b'"' | b'\r' | b'\n')) {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for ch in value.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        value.to_owned()
    }
}

fn csv_row(fields: &[String]) -> String {
    fields.iter().map(|field| csv_field(field)).collect::<Vec<_>>().join(",")
}

fn formula_safe(value: &str) -> String {
    match value.chars().next() {
        Some('=') | Some('+') | Some('-') | Some('@') | Some('\t') | Some('\r') => format!("'{value}"),
        _ => value.to_owned(),
    }
}

const CSV_HEADER: &str = "day,inputTokens,cacheReadTokens,cacheWriteTokens,outputTokens,totalTokens,costCny,priceState,unpricedModels,priceVersion";

impl Report {
    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    /// JSON.stringify(report, null, 2) + newline equivalent. Integral numeric
    /// fields serialize as integers (JS text); non-integral floats use
    /// serde_json's shortest form (identical for ordinary costs; extreme
    /// exponent forms may differ textually but parse to the same f64).
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }

    /// Original RFC4180 CSV: 20 metadata rows, blank row, 10-column table,
    /// CRLF throughout including the final trailing CRLF.
    pub fn to_csv(&self) -> String {
        let meta: [(&str, String); 20] = [
            ("schemaVersion", self.schema_version.to_string()),
            ("kind", self.kind.clone()),
            ("snapshotId", self.snapshot_id.clone()),
            ("generatedAt", self.generated_at.clone().unwrap_or_default()),
            ("timeZone", self.time_zone.clone()),
            ("period", format!("{} {}..{}", self.period.period, self.period.from, self.period.to)),
            ("from", self.period.from.clone()),
            ("to", self.period.to.clone()),
            ("sources", self.sources.join(";")),
            ("modelFilter", formula_safe(self.filters.model.as_deref().unwrap_or(""))),
            ("projectFilter", self.filters.project.clone().unwrap_or_default()),
            ("dedupe", self.dedupe.text.clone()),
            ("tokenSemantics", self.token_semantics.text.clone()),
            ("priceMode", self.pricing.mode.clone()),
            ("priceCurrency", self.pricing.currency.clone()),
            ("priceUnit", self.pricing.unit.clone()),
            ("priceVersion", self.pricing.version.clone().unwrap_or_default()),
            ("cacheWriteRate", self.pricing.cache_write_rate.clone()),
            ("unknownPrice", self.unknown_price.marker.clone()),
            ("notes", self.notes.join(" ")),
        ];
        let mut lines: Vec<String> = Vec::with_capacity(meta.len() + 2 + self.daily.len());
        for (key, value) in meta {
            lines.push(csv_row(&[key.to_owned(), value]));
        }
        lines.push(String::new());
        lines.push(CSV_HEADER.to_owned());
        let version = self.pricing.version.clone().unwrap_or_default();
        for row in &self.daily {
            let cost_cell = match row.cost_cny {
                Some(cost) => js_number_string(cost),
                None => {
                    if row.price_state == "none" {
                        String::new()
                    } else {
                        self.unknown_price.marker.clone()
                    }
                }
            };
            lines.push(csv_row(&[
                row.day.clone(),
                row.input.to_string(),
                row.cache_read.to_string(),
                row.cache_write.to_string(),
                row.output.to_string(),
                row.total.to_string(),
                cost_cell,
                row.price_state.clone(),
                row.unpriced_models.to_string(),
                version.clone(),
            ]));
        }
        lines.join("\r\n") + "\r\n"
    }

    pub fn file_name(&self, ext: &str) -> String {
        let format = if ext == "json" { "json" } else { "csv" };
        let from = if self.period.from.is_empty() { "report" } else { self.period.from.as_str() };
        let to = if self.period.to.is_empty() { from } else { self.period.to.as_str() };
        let raw_stamp = self.pricing.version.as_deref().unwrap_or("no-price");
        let stamp: String = raw_stamp.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-').collect();
        format!("Highlighter-usage-{from}_{to}-{stamp}.{format}")
    }
}

// ---------------------------------------------------------------------------
// Parse / validate import
// ---------------------------------------------------------------------------

fn truncate_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

/// Strict import validation in the original order. Returns a report rebuilt
/// from whitelisted fields only; extras such as arbitrary objects are dropped.
pub fn parse_report(text: &str) -> Result<Report, ReportError> {
    if text.encode_utf16().count() > MAX_REPORT_BYTES {
        return Err(ReportError::TooLarge);
    }
    let root: Value = serde_json::from_str(text).map_err(|_| ReportError::InvalidJson)?;
    let Some(object) = root.as_object() else {
        return Err(ReportError::NotObject);
    };

    // 1. schemaVersion
    let schema_version = match object.get("schemaVersion") {
        Some(Value::Number(number)) if number.as_f64() == Some(REPORT_SCHEMA_VERSION as f64) => REPORT_SCHEMA_VERSION,
        _ => return Err(ReportError::UnsupportedSchemaVersion),
    };
    // 2. kind
    if object.get("kind").and_then(Value::as_str) != Some(REPORT_KIND) {
        return Err(ReportError::WrongKind);
    }
    // 3. snapshotId format
    let claimed_id = match object.get("snapshotId").and_then(Value::as_str) {
        Some(value) if is_report_id(value) => value.to_owned(),
        _ => return Err(ReportError::BadSnapshotId),
    };
    // 4. timeZone
    let time_zone = normalize_time_zone(object.get("timeZone"));
    // 5. sources (supported only, first-occurrence order, deduplicated)
    let mut sources: Vec<String> = Vec::new();
    if let Some(Value::Array(items)) = object.get("sources") {
        for item in items {
            if let Some(source) = item.as_str() {
                if Source::parse(source).is_some() && !sources.iter().any(|existing| existing == source) {
                    sources.push(source.to_owned());
                }
            }
        }
    }
    if sources.is_empty() {
        return Err(ReportError::MissingSource);
    }
    // 6/7. inclusive period from/to and span
    let period_object = object.get("period").and_then(Value::as_object);
    let pick_day = |primary: &str, top: &str| -> String {
        if let Some(value) = period_object.and_then(|period| period.get(primary)).and_then(Value::as_str) {
            if is_day_key(value) {
                return value.to_owned();
            }
        }
        if let Some(value) = object.get(top).and_then(Value::as_str) {
            if is_day_key(value) {
                return value.to_owned();
            }
        }
        String::new()
    };
    let from = pick_day("from", "from");
    let to = pick_day("to", "to");
    if from.is_empty() || to.is_empty() {
        return Err(ReportError::MissingPeriod);
    }
    if from > to {
        return Err(ReportError::PeriodOrder);
    }
    let from_index = time::parse_day(&from).ok_or(ReportError::MissingPeriod)?;
    let to_index = time::parse_day(&to).ok_or(ReportError::MissingPeriod)?;
    let span_days = to_index - from_index + 1;
    if span_days > MAX_RANGE_DAYS as i64 {
        return Err(ReportError::PeriodTooLong);
    }
    // 8. daily rows
    let raw_daily: &[Value] = match object.get("daily") {
        Some(Value::Array(items)) => items.as_slice(),
        _ => &[],
    };
    if raw_daily.is_empty() {
        return Err(ReportError::NoDailyRows);
    }
    if raw_daily.len() > MAX_REPORT_DAYS {
        return Err(ReportError::TooManyDailyRows);
    }
    let mut rows: Vec<ReportDay> = Vec::with_capacity(raw_daily.len());
    let mut seen: HashSet<String> = HashSet::new();
    for item in raw_daily {
        let Some(entry) = item.as_object() else {
            // JS typeof [] is object, so an array row passes the "is object"
            // check and fails later on its missing day; preserve that order.
            return Err(if item.is_array() { ReportError::DayOutsidePeriod } else { ReportError::InvalidDailyRow });
        };
        let Some(day) = entry.get("day").and_then(Value::as_str) else {
            return Err(ReportError::DayOutsidePeriod);
        };
        if !is_day_key(day) || day < from.as_str() || day > to.as_str() {
            return Err(ReportError::DayOutsidePeriod);
        }
        if !seen.insert(day.to_owned()) {
            return Err(ReportError::DuplicateDay);
        }
        let input = count_json(field_primary_alias(entry, "input", "inputTokens"));
        let cache_read = count_json(field_primary_alias(entry, "cacheRead", "cacheReadTokens"));
        let cache_write = count_json(field_primary_alias(entry, "cacheWrite", "cacheWriteTokens"));
        let output = count_json(field_primary_alias(entry, "output", "outputTokens"));
        let total = count_json(field_primary_alias(entry, "total", "totalTokens"));
        let cost_cny = cost_json(entry.get("costCny"));
        let unpriced_models = count_json(entry.get("unpricedModels"));
        // Aggregate-only snapshots have no separate conversation count.
        let totals = Totals { total_tokens: total, ..Default::default() };
        let price_state = price_state_for(&totals, cost_cny, unpriced_models);
        rows.push(ReportDay {
            day: day.to_owned(),
            input,
            cache_read,
            cache_write,
            output,
            total,
            cost_cny,
            unpriced_models,
            price_state,
        });
    }
    rows.sort_by(|left, right| left.day.cmp(&right.day));

    // 9. recompute identity from normalized candidate and compare
    let computed = snapshot_id_for_parts(schema_version, REPORT_KIND, &time_zone, &sources, &from, &to, &rows)?;
    if computed != claimed_id {
        return Err(ReportError::IdentityMismatch);
    }

    // 10. rebuild whitelisted payload
    let pricing_object = object.get("pricing").and_then(Value::as_object);
    let version = pricing_object.and_then(|pricing| pricing.get("version")).and_then(Value::as_str).map(|value| truncate_chars(value, 64));
    let unit = pricing_object.and_then(|pricing| pricing.get("unit")).and_then(Value::as_str).map_or_else(|| PRICE_UNIT.to_owned(), |value| truncate_chars(value, 64));
    let currency = pricing_object.and_then(|pricing| pricing.get("currency")).and_then(Value::as_str).map_or_else(|| PRICE_CURRENCY.to_owned(), |value| truncate_chars(value, 16));
    let mode = if pricing_object.and_then(|pricing| pricing.get("mode")).and_then(Value::as_str) == Some("manual") { "manual" } else { "none" }.to_owned();
    let pricing = ReportPricing {
        schema_version: PRICE_SCHEMA_VERSION,
        mode,
        currency,
        unit,
        version,
        effective_dates: false,
        cache_write_rate: "input".to_owned(),
        table: Vec::new(),
    };

    let generated_at = normalize_generated_at(object.get("generatedAt"));
    let period_name = period_object.and_then(|period| period.get("period")).and_then(Value::as_str).map_or_else(|| "custom".to_owned(), |value| value.to_owned());
    let mut source_labels = BTreeMap::new();
    for source in &sources {
        let label = Source::parse(source).map_or(source.as_str(), |parsed| parsed.label()).to_owned();
        source_labels.insert(source.clone(), label);
    }
    let totals = sum_rows(&rows);

    Ok(Report {
        schema_version,
        kind: REPORT_KIND.to_owned(),
        generated_at,
        app: ReportApp { name: "Highlighter".to_owned(), version: String::new() },
        time_zone,
        period: ReportPeriod { period: period_name, from, to },
        sources,
        source_labels,
        filters: ReportFilters::default(),
        dedupe: dedupe_default(),
        token_semantics: token_semantics_default(),
        pricing,
        unknown_price: unknown_price_default(),
        daily: rows,
        totals,
        unpriced_models: ReportUnpricedModels::default(),
        notes: default_notes(),
        snapshot_id: claimed_id,
    })
}

// ---------------------------------------------------------------------------
// Imported snapshots (Vec<StoredSnapshot> in snapshots.json)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPricing {
    pub version: Option<String>,
    pub unit: String,
    pub currency: String,
    pub mode: String,
}

impl From<&ReportPricing> for SnapshotPricing {
    fn from(pricing: &ReportPricing) -> Self {
        Self {
            version: pricing.version.clone(),
            unit: pricing.unit.clone(),
            currency: pricing.currency.clone(),
            mode: pricing.mode.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSnapshot {
    pub schema_version: u32,
    pub id: String,
    pub sources: Vec<String>,
    pub from: String,
    pub to: String,
    pub days: usize,
    pub time_zone: String,
    pub generated_at: Option<String>,
    pub imported_at: String,
    pub pricing: SnapshotPricing,
    pub totals: ReportTotals,
    pub daily: Vec<ReportDay>,
}

impl StoredSnapshot {
    fn from_report(report: &Report, imported_at: &str) -> Self {
        Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            id: report.snapshot_id.clone(),
            sources: report.sources.clone(),
            from: report.period.from.clone(),
            to: report.period.to.clone(),
            days: report.daily.len(),
            time_zone: report.time_zone.clone(),
            generated_at: report.generated_at.clone(),
            imported_at: imported_at.to_owned(),
            pricing: SnapshotPricing::from(&report.pricing),
            totals: report.totals.clone(),
            daily: report.daily.clone(),
        }
    }

    pub fn meta(&self) -> SnapshotMeta {
        SnapshotMeta {
            id: self.id.clone(),
            sources: self.sources.clone(),
            from: self.from.clone(),
            to: self.to.clone(),
            days: self.days,
            total_tokens: self.totals.total,
            cost_cny: self.totals.cost_cny,
            unpriced_models: self.totals.unpriced_model_days,
            price_version: self.pricing.version.clone(),
            imported_at: self.imported_at.clone(),
            generated_at: self.generated_at.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    pub id: String,
    pub sources: Vec<String>,
    pub from: String,
    pub to: String,
    pub days: usize,
    pub total_tokens: u64,
    pub cost_cny: Option<f64>,
    pub unpriced_models: u64,
    pub price_version: Option<String>,
    pub imported_at: String,
    pub generated_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateEntry {
    pub id: String,
    pub kind: String,
    pub from: String,
    pub to: String,
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub schema_version: u32,
    pub snapshot_id: String,
    pub sources: Vec<String>,
    pub from: String,
    pub to: String,
    pub days: usize,
    pub total_rows: usize,
    pub totals: ReportTotals,
    pub duplicates: Vec<DuplicateEntry>,
    pub duplicate: bool,
    pub mergeable: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCommit {
    pub imported: bool,
    pub duplicate: bool,
    pub reason: Option<String>,
    pub snapshot: Option<SnapshotMeta>,
    pub total_rows: usize,
    pub duplicates: Vec<DuplicateEntry>,
}

fn ranges_overlap(left_from: &str, left_to: &str, right_from: &str, right_to: &str) -> bool {
    is_day_key(left_from)
        && is_day_key(left_to)
        && is_day_key(right_from)
        && is_day_key(right_to)
        && left_from <= right_to
        && right_from <= left_to
}

fn plan_import(report: &Report, existing: &[StoredSnapshot]) -> ImportPreview {
    let mut duplicates: Vec<DuplicateEntry> = Vec::new();
    let mut overlap = false;
    let from = report.period.from.clone();
    let to = report.period.to.clone();
    for snapshot in existing {
        if snapshot.id == report.snapshot_id {
            duplicates.push(DuplicateEntry {
                id: snapshot.id.clone(),
                kind: "identical".to_owned(),
                from: snapshot.from.clone(),
                to: snapshot.to.clone(),
                sources: snapshot.sources.clone(),
            });
            continue;
        }
        if ranges_overlap(&snapshot.from, &snapshot.to, &from, &to) {
            overlap = true;
            duplicates.push(DuplicateEntry {
                id: snapshot.id.clone(),
                kind: "overlap".to_owned(),
                from: snapshot.from.clone(),
                to: snapshot.to.clone(),
                sources: snapshot.sources.clone(),
            });
        }
    }
    let identical = duplicates.iter().any(|entry| entry.kind == "identical");
    let mergeable = !identical && !overlap;
    ImportPreview {
        schema_version: report.schema_version,
        snapshot_id: report.snapshot_id.clone(),
        sources: report.sources.clone(),
        from,
        to,
        days: report.daily.len(),
        total_rows: report.daily.len(),
        totals: report.totals.clone(),
        duplicates,
        duplicate: identical,
        mergeable,
        reason: if identical {
            Some("duplicate".to_owned())
        } else if overlap {
            Some("range-overlap".to_owned())
        } else {
            None
        },
    }
}

/// Reads all stored snapshots from snapshots.json, ignores entries with an
/// invalid id, and returns them newest-importedAt first (original readAll).
fn read_snapshots(store: &Store) -> Result<Vec<StoredSnapshot>, ExchangeError> {
    decode_snapshots(store.snapshots_raw()?)
}

fn decode_snapshots(raw: Option<Vec<u8>>) -> Result<Vec<StoredSnapshot>, ExchangeError> {
    let Some(bytes) = raw else {
        return Ok(Vec::new());
    };
    let mut list: Vec<StoredSnapshot> = serde_json::from_slice(&bytes).map_err(|_| ExchangeError::CorruptSnapshots)?;
    list.retain(|snapshot| is_report_id(&snapshot.id));
    list.sort_by(|left, right| right.imported_at.cmp(&left.imported_at));
    Ok(list)
}

/// Validates a report, then compares it against the current snapshots.json.
/// Nothing is written.
pub fn preview_import(store: &Store, text: &str) -> Result<ImportPreview, ExchangeError> {
    let report = parse_report(text).map_err(ExchangeError::Report)?;
    let existing = read_snapshots(store)?;
    Ok(plan_import(&report, &existing))
}

/// Revalidate the report off-lock and serialize the duplicate check and
/// final write with other imports and clears.
///
/// Order mirrors the original: identical id short-circuits as an idempotent
/// duplicate (even if the range also overlaps); then any date-range overlap
/// with a different id is refused; then the 240 snapshot ceiling is enforced.
pub fn commit_import(store: &Store, text: &str, now: i64) -> Result<ImportCommit, ExchangeError> {
    let report = parse_report(text).map_err(ExchangeError::Report)?;
    store.update_snapshots(|raw| {
        let mut existing = decode_snapshots(raw)?;
        let result = merge_snapshot(&mut existing, &report, now)?;
        let bytes = if result.imported {
            Some(serde_json::to_vec(&existing).map_err(|_| StoreError::Io)?)
        } else { None };
        Ok((result, bytes))
    })
}

fn merge_snapshot(existing: &mut Vec<StoredSnapshot>, report: &Report, now: i64) -> Result<ImportCommit, ExchangeError> {
    let preview = plan_import(report, existing);
    if preview.duplicate {
        let snapshot = existing.iter().find(|item| item.id == report.snapshot_id).map(StoredSnapshot::meta);
        return Ok(ImportCommit {
            imported: false,
            duplicate: true,
            reason: Some("duplicate".to_owned()),
            snapshot,
            total_rows: preview.total_rows,
            duplicates: preview.duplicates,
        });
    }
    if !preview.mergeable {
        return Err(ExchangeError::Overlap);
    }
    if existing.len() >= MAX_SNAPSHOTS {
        return Err(ExchangeError::TooManySnapshots);
    }
    let imported_at = format_now_iso(now);
    let stored = StoredSnapshot::from_report(report, &imported_at);
    let meta = stored.meta();
    existing.push(stored);
    existing.sort_by(|left, right| right.imported_at.cmp(&left.imported_at));
    Ok(ImportCommit {
        imported: true,
        duplicate: false,
        reason: None,
        snapshot: Some(meta),
        total_rows: preview.total_rows,
        duplicates: preview.duplicates,
    })
}

/// Original metaOf list(): newest importedAt first, at most 240 entries.
pub fn list_snapshots(store: &Store) -> Result<Vec<SnapshotMeta>, ExchangeError> {
    let list = read_snapshots(store)?;
    Ok(list.into_iter().take(MAX_SNAPSHOTS).map(|snapshot| snapshot.meta()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::store::Store;
    use crate::usage::time;
    use crate::usage::types::{Bucket, PriceVersion};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir { path: PathBuf }
    impl TempDir {
        fn new(label: &str) -> Self {
            let sequence = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |value| value.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "hl-usage-exchange-{label}-{}-{sequence}-{stamp}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
        fn store(&self) -> Store { Store::at(self.path.clone()) }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.path); }
    }

    fn day_midnight(day: &str) -> i64 { time::parse_day(day).expect("valid day") * 86_400 }
    fn at(day: &str, hour: i64) -> i64 { day_midnight(day) + hour * 3600 }
    fn totals(input: u64, cached: u64, cache_write: u64, output: u64) -> Totals {
        let total = input + cached + cache_write + output;
        Totals {
            input_tokens: input,
            cached_input_tokens: cached,
            cache_creation_input_tokens: cache_write,
            output_tokens: output,
            reasoning_output_tokens: 0,
            total_tokens: total,
            billable_total_tokens: total,
            conversation_count: 0,
        }
    }
    fn bucket(day: &str, hour: i64, source: Source, model: &str, totals: Totals) -> Bucket {
        Bucket { source, model: model.to_owned(), hour_start: at(day, hour), totals, usage_precision: None }
    }
    fn custom_spec(from: &str, to: &str, now: i64) -> QuerySpec {
        QuerySpec {
            period: Period::Custom,
            from: Some(from.to_owned()),
            to: Some(to.to_owned()),
            tz: TimeZone::Utc,
            sources: Vec::new(),
            model: None,
            project: None,
            now,
        }
    }
    fn report_text(data: &UsageData, from: &str, to: &str, now: i64) -> String {
        build_report(data, &custom_spec(from, to, now), "1.0", now).expect("build report").to_json()
    }

    #[test]
    fn export_roundtrip_and_five_price_states() {
        let mut data = UsageData::default();
        data.buckets.push(bucket("2026-12-10", 12, Source::Codex, "m", totals(1_000_000, 0, 0, 0)));
        data.buckets.push(bucket("2026-12-11", 12, Source::Codex, "u", totals(100, 0, 0, 0)));
        data.buckets.push(bucket("2026-12-12", 12, Source::Codex, "m", totals(1_000_000, 0, 0, 0)));
        data.buckets.push(bucket("2026-12-12", 12, Source::Codex, "u", totals(100, 0, 0, 0)));
        data.buckets.push(bucket("2026-12-13", 12, Source::Codex, "free", totals(500_000, 0, 0, 0)));
        data.prices = vec![
            PriceVersion { model: "m".to_owned(), effective_from: String::new(), input: 1.0, cached: 0.5, cached_write: None, output: 2.0 },
            PriceVersion { model: "free".to_owned(), effective_from: String::new(), input: 0.0, cached: 0.0, cached_write: None, output: 0.0 },
        ];

        let now = day_midnight("2026-12-20");
        let report = build_report(&data, &custom_spec("2026-12-09", "2026-12-13", now), "9.9.9", now).expect("build");
        assert_eq!(report.schema_version, 1);
        assert_eq!(report.kind, "usage-daily-aggregate");
        assert_eq!(report.snapshot_id().len(), 71);
        assert!(report.snapshot_id().starts_with("sha256:"));
        assert_eq!(report.generated_at.as_deref(), Some("2026-12-20T00:00:00.000Z"));
        assert_eq!(report.app.name, "Highlighter");
        assert_eq!(report.app.version, "9.9.9");
        assert_eq!(report.time_zone, "UTC");
        assert_eq!(report.period.period, "custom");
        assert_eq!(report.period.from, "2026-12-09");
        assert_eq!(report.period.to, "2026-12-13");
        assert_eq!(report.sources, vec!["codex", "dsh", "opencode"]);
        assert_eq!(report.source_labels.get("dsh").map(String::as_str), Some("DeepSeek Harness"));
        assert_eq!(report.filters.model, None);
        assert_eq!(report.filters.project, None);

        let days: Vec<&str> = report.daily.iter().map(|row| row.day.as_str()).collect();
        assert_eq!(days, vec!["2026-12-09", "2026-12-10", "2026-12-11", "2026-12-12", "2026-12-13"]);
        let states: Vec<&str> = report.daily.iter().map(|row| row.price_state.as_str()).collect();
        assert_eq!(states, vec!["none", "priced", "unpriced", "partial", "zero"]);
        assert_eq!(report.daily[0].total, 0);
        assert_eq!(report.daily[1].cost_cny, Some(1.0));
        assert_eq!(report.daily[2].cost_cny, None);
        assert_eq!(report.daily[2].unpriced_models, 1);
        assert_eq!(report.daily[3].cost_cny, Some(1.0));
        assert_eq!(report.daily[3].unpriced_models, 1);
        assert_eq!(report.daily[4].cost_cny, Some(0.0));
        assert_eq!(report.totals, ReportTotals {
            days: 5,
            input: 2_500_200,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            total: 2_500_200,
            cost_cny: Some(2.0),
            unpriced_model_days: 2,
            unpriced_days: 1,
            partial_days: 1,
        });
        assert_eq!(report.unpriced_models.count, 1);
        assert_eq!(report.unpriced_models.names, vec!["u"]);
        assert_eq!(report.pricing.mode, "manual");
        assert_eq!(report.pricing.table.len(), 2);
        assert_eq!(report.pricing.table[0].model, "free");
        assert!(!report.pricing.effective_dates);
        assert_eq!(report.pricing.cache_write_rate, "input");
        let version = report.pricing.version.clone().expect("price version");
        assert!(version.starts_with("p2-"));

        let json = report.to_json();
        assert!(json.starts_with("{\n  \"schemaVersion\": 1,"));
        assert!(json.ends_with('\n'));
        assert!(json.contains("\"costCny\": 1,"));
        assert!(json.contains("\"costCny\": null,"));
        let parsed = parse_report(&json).expect("roundtrip parse");
        assert_eq!(parsed.snapshot_id(), report.snapshot_id());
        assert_eq!(parsed.daily, report.daily);
        assert_eq!(parsed.totals, report.totals);
        assert_eq!(parsed.sources, report.sources);
        assert_eq!(parsed.period.from, report.period.from);
        assert_eq!(parsed.period.to, report.period.to);
        assert_eq!(parsed.generated_at, report.generated_at);
        assert_eq!(parsed.pricing.version, report.pricing.version);
        assert_eq!(parsed.pricing.mode, "manual");
        let reparsed = parse_report(&parsed.to_json()).expect("reparse");
        assert_eq!(reparsed.snapshot_id(), report.snapshot_id());

        let csv = report.to_csv();
        assert!(csv.ends_with("\r\n"));
        assert!(csv.contains("\r\n\r\n"));
        let lines: Vec<&str> = csv.split("\r\n").collect();
        let header = lines.iter().position(|line| *line == CSV_HEADER).expect("header");
        assert_eq!(header, 21);
        assert_eq!(lines[20], "");
        assert_eq!(lines[0], "schemaVersion,1");
        assert!(lines.contains(&"kind,usage-daily-aggregate"));
        let body = &lines[header + 1..header + 6];
        assert_eq!(body[0], format!("2026-12-09,0,0,0,0,0,,none,0,{version}"));
        assert_eq!(body[1], format!("2026-12-10,1000000,0,0,0,1000000,1,priced,0,{version}"));
        assert_eq!(body[2], format!("2026-12-11,100,0,0,0,100,unknown,unpriced,1,{version}"));
        assert_eq!(body[3], format!("2026-12-12,1000100,0,0,0,1000100,1,partial,1,{version}"));
        assert_eq!(body[4], format!("2026-12-13,500000,0,0,0,500000,0,zero,0,{version}"));
        assert_eq!(report.file_name("json"), format!("Highlighter-usage-2026-12-09_2026-12-13-{version}.json"));
        assert_eq!(report.file_name("csv"), format!("Highlighter-usage-2026-12-09_2026-12-13-{version}.csv"));
    }

    #[test]
    fn snapshot_identity_text_and_number_format_match_js_shape() {
        let daily = vec![ReportDay {
            day: "2026-11-20".to_owned(),
            input: 1000,
            cache_read: 200,
            cache_write: 100,
            output: 300,
            total: 1600,
            cost_cny: Some(2.2),
            unpriced_models: 0,
            price_state: "priced".to_owned(),
        }];
        let sources = vec!["codex".to_owned()];
        let identity = snapshot_identity_json(1, REPORT_KIND, "Asia/Shanghai", &sources, "2026-11-20", "2026-11-21", &daily);
        assert_eq!(identity, "{\"schemaVersion\":1,\"kind\":\"usage-daily-aggregate\",\"timeZone\":\"Asia/Shanghai\",\"sources\":[\"codex\"],\"from\":\"2026-11-20\",\"to\":\"2026-11-21\",\"daily\":[[\"2026-11-20\",1000,200,100,300,1600,2.2,0]]}");
        assert_eq!(js_number_string(0.0), "0");
        assert_eq!(js_number_string(-0.0), "0");
        assert_eq!(js_number_string(2.0), "2");
        assert_eq!(js_number_string(2.2), "2.2");
        assert_eq!(js_number_string(123456789.0), "123456789");
        assert_eq!(js_number_string(0.000001), "0.000001");
        assert_eq!(js_number_string(1e-7), "1e-7");
        assert_eq!(js_number_string(-1.25e-7), "-1.25e-7");
        assert_eq!(js_number_string(-3e21), "-3e+21");
        assert_eq!(js_number_string(1e21), "1e+21");
        assert_eq!(js_number_string(1.5e21), "1.5e+21");
        assert_eq!(js_number_string(-2.5), "-2.5");
    }

    #[test]
    fn simultaneous_imports_preserve_distinct_reports_and_commit_duplicates_once() {
        let temp = TempDir::new("concurrent");
        let store = temp.store();
        let now = day_midnight("2026-12-20");
        let reports: Vec<_> = (1..=4).map(|n| {
            let day = format!("2026-12-{n:02}");
            report_text(&UsageData::default(), &day, &day, now)
        }).collect();
        let start = std::sync::Barrier::new(8);
        let imported = std::thread::scope(|scope| {
            let jobs: Vec<_> = reports.iter().chain(&reports).map(|text| {
                scope.spawn(|| {
                    start.wait();
                    commit_import(&store, text, now).unwrap().imported
                })
            }).collect();
            jobs.into_iter().map(|job| usize::from(job.join().unwrap())).sum::<usize>()
        });
        assert_eq!(imported, 4);
        assert_eq!(list_snapshots(&store).unwrap().len(), 4);
    }

    #[test]
    fn tampered_snapshot_id_and_content_are_rejected() {
        let data = UsageData::default();
        let now = day_midnight("2026-12-20");
        let text = report_text(&data, "2026-12-01", "2026-12-01", now);
        assert!(parse_report(&text).is_ok());

        let mut value: Value = serde_json::from_str(&text).expect("json");
        value["snapshotId"] = Value::String(format!("sha256:{}", "0".repeat(64)));
        assert_eq!(parse_report(&value.to_string()).unwrap_err(), ReportError::IdentityMismatch);

        let mut value: Value = serde_json::from_str(&text).expect("json");
        value["daily"][0]["total"] = Value::from(1u64);
        assert_eq!(parse_report(&value.to_string()).unwrap_err(), ReportError::IdentityMismatch);

        let mut value: Value = serde_json::from_str(&text).expect("json");
        value.as_object_mut().expect("object").remove("snapshotId");
        assert_eq!(parse_report(&value.to_string()).unwrap_err(), ReportError::BadSnapshotId);

        assert_eq!(parse_report("not json").unwrap_err(), ReportError::InvalidJson);
        assert_eq!(parse_report("{}").unwrap_err(), ReportError::UnsupportedSchemaVersion);
        assert!(ReportError::IdentityMismatch.message().contains("snapshotId"));
    }

    #[test]
    fn snapshot_import_dedupes_rejects_overlap_and_allows_adjacent() {
        let dir = TempDir::new("snapshots");
        let store = dir.store();
        let now = day_midnight("2026-12-20");
        let data = UsageData::default();
        let text_a = report_text(&data, "2026-12-09", "2026-12-11", now);
        let text_b = report_text(&data, "2026-12-11", "2026-12-13", now);
        let text_c = report_text(&data, "2026-12-12", "2026-12-14", now);
        let id_a = parse_report(&text_a).expect("a").snapshot_id().to_owned();
        let id_b = parse_report(&text_b).expect("b").snapshot_id().to_owned();
        let id_c = parse_report(&text_c).expect("c").snapshot_id().to_owned();
        assert_ne!(id_a, id_b);
        assert_ne!(id_a, id_c);

        let fresh = preview_import(&store, &text_a).expect("preview");
        assert!(fresh.mergeable);
        assert!(!fresh.duplicate);
        assert_eq!(fresh.reason, None);
        assert!(fresh.duplicates.is_empty());
        assert_eq!(fresh.days, 3);
        assert_eq!(fresh.total_rows, 3);
        assert_eq!(fresh.snapshot_id, id_a);

        let first = commit_import(&store, &text_a, now + 10).expect("commit a");
        assert!(first.imported);
        assert!(!first.duplicate);
        assert_eq!(first.reason, None);
        assert_eq!(first.total_rows, 3);
        let first_meta = first.snapshot.expect("meta");
        assert_eq!(first_meta.id, id_a);
        assert_eq!(first_meta.from, "2026-12-09");
        assert_eq!(first_meta.to, "2026-12-11");
        assert_eq!(first_meta.days, 3);
        assert_eq!(first_meta.total_tokens, 0);
        assert_eq!(first_meta.cost_cny, None);
        assert_eq!(first_meta.unpriced_models, 0);
        assert_eq!(first_meta.price_version, None);
        assert_eq!(first_meta.imported_at, format_now_iso(now + 10));
        assert_eq!(first_meta.generated_at.as_deref(), Some("2026-12-20T00:00:00.000Z"));
        assert_eq!(list_snapshots(&store).expect("list").len(), 1);

        let again = commit_import(&store, &text_a, now + 20).expect("commit a again");
        assert!(!again.imported);
        assert!(again.duplicate);
        assert_eq!(again.reason.as_deref(), Some("duplicate"));
        assert!(again.snapshot.is_some());
        assert_eq!(list_snapshots(&store).expect("list").len(), 1);

        let duplicate_preview = preview_import(&store, &text_a).expect("preview duplicate");
        assert!(duplicate_preview.duplicate);
        assert!(!duplicate_preview.mergeable);
        assert_eq!(duplicate_preview.reason.as_deref(), Some("duplicate"));
        assert_eq!(duplicate_preview.duplicates.len(), 1);
        assert_eq!(duplicate_preview.duplicates[0].kind, "identical");
        assert_eq!(duplicate_preview.duplicates[0].id, id_a);

        let overlap = preview_import(&store, &text_b).expect("preview overlap");
        assert!(!overlap.mergeable);
        assert!(!overlap.duplicate);
        assert_eq!(overlap.reason.as_deref(), Some("range-overlap"));
        assert!(overlap.duplicates.iter().any(|entry| entry.kind == "overlap" && entry.id == id_a));
        assert!(matches!(commit_import(&store, &text_b, now + 30), Err(ExchangeError::Overlap)));
        assert_eq!(list_snapshots(&store).expect("list").len(), 1);

        let adjacent = preview_import(&store, &text_c).expect("preview adjacent");
        assert!(adjacent.mergeable);
        assert!(adjacent.duplicates.is_empty());
        let third = commit_import(&store, &text_c, now + 40).expect("commit c");
        assert!(third.imported);
        let all = list_snapshots(&store).expect("list");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, id_c);
        assert_eq!(all[1].id, id_a);
        let stored = read_snapshots(&store).expect("raw snapshots");
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].id, id_c);
        assert_eq!(stored[0].daily.len(), 3);
        assert_eq!(stored[0].days, 3);
        assert!(store.snapshots_raw().expect("raw").is_some());
    }

    #[test]
    fn snapshot_limit_is_240_and_duplicate_wins_at_cap() {
        let dir = TempDir::new("limit");
        let store = dir.store();
        let data = UsageData::default();
        let build_now = day_midnight("2027-01-05");
        let mut first_text = String::new();
        for index in 0..MAX_SNAPSHOTS {
            let day = time::add_days("2026-01-01", index as i64);
            let text = report_text(&data, &day, &day, build_now);
            if index == 0 {
                first_text = text.clone();
            }
            let result = commit_import(&store, &text, build_now + index as i64).expect("commit under cap");
            assert!(result.imported, "index {index}");
        }
        assert_eq!(list_snapshots(&store).expect("list").len(), MAX_SNAPSHOTS);

        let duplicate = commit_import(&store, &first_text, build_now + 5000).expect("duplicate at cap");
        assert!(!duplicate.imported);
        assert!(duplicate.duplicate);
        assert_eq!(duplicate.reason.as_deref(), Some("duplicate"));

        let next_day = time::add_days("2026-01-01", MAX_SNAPSHOTS as i64);
        let extra = report_text(&data, &next_day, &next_day, build_now);
        let preview = preview_import(&store, &extra).expect("preview extra");
        assert!(preview.mergeable);
        assert!(matches!(
            commit_import(&store, &extra, build_now + 5001),
            Err(ExchangeError::TooManySnapshots)
        ));
        assert_eq!(list_snapshots(&store).expect("list").len(), MAX_SNAPSHOTS);
    }

    #[test]
    fn csv_escaping_formula_safe_and_quoted_model_filter() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("line1\nline2"), "\"line1\nline2\"");
        assert_eq!(csv_field("line1\r\nline2"), "\"line1\r\nline2\"");
        assert_eq!(csv_field(""), "");
        assert_eq!(formula_safe("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(formula_safe("+1"), "'+1");
        assert_eq!(formula_safe("-1"), "'-1");
        assert_eq!(formula_safe("@x"), "'@x");
        assert_eq!(formula_safe("\tx"), "'\tx");
        assert_eq!(formula_safe("\rx"), "'\rx");
        assert_eq!(formula_safe("normal"), "normal");
        assert_eq!(formula_safe(""), "");

        let data = UsageData::default();
        let now = day_midnight("2026-12-20");
        let mut spec = custom_spec("2026-12-01", "2026-12-01", now);
        spec.sources = vec![Source::Dsh];
        let model = "=SUM(A1), \"x\"\nnext";
        spec.model = Some(model.to_owned());
        let report = build_report(&data, &spec, "1.0", now).expect("build escaping report");
        assert_eq!(report.sources, vec!["dsh"]);
        assert_eq!(report.filters.model.as_deref(), Some(model));
        assert_eq!(report.source_labels.get("dsh").map(String::as_str), Some("DeepSeek Harness"));
        let csv = report.to_csv();
        let expected_model_line = csv_row(&["modelFilter".to_owned(), formula_safe(model)]);
        assert!(csv.contains(&expected_model_line));
        assert!(csv.contains("\r\nsources,dsh\r\n"));
        let json = report.to_json();
        assert!(json.contains("=SUM(A1), \\\"x\\\"\\nnext"));
        assert!(parse_report(&json).is_ok());
    }
}
