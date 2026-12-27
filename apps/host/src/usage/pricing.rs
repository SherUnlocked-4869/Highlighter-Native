//! Manual, versioned CNY prices. Missing prices are never treated as zero.
use super::time;
use super::types::{PriceVersion, Totals};
use std::collections::BTreeSet;

pub const MAX_PRICES: usize = 100;
pub const MAX_RATE: f64 = 1_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriceError {
    TooMany,
    Invalid,
    Duplicate,
}

impl PriceError {
    pub fn message(self) -> &'static str {
        match self {
            PriceError::TooMany => "最多可保存 100 条模型单价。",
            PriceError::Invalid => "请填写同一模型的输入、缓存读和输出三项单价（0 到 1000000），或全部留空。",
            PriceError::Duplicate => "同一模型的生效日期不能重复；留空表示一直生效，只能有一条。",
        }
    }
}

fn rate_ok(value: f64) -> bool { value.is_finite() && (0.0..=MAX_RATE).contains(&value) }

pub fn normalize_price(row: &PriceVersion) -> Result<PriceVersion, PriceError> {
    let model = row.model.trim();
    if model.is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
        return Err(PriceError::Invalid);
    }
    if !rate_ok(row.input) || !rate_ok(row.cached) || !rate_ok(row.output) {
        return Err(PriceError::Invalid);
    }
    if let Some(write) = row.cached_write && !rate_ok(write) {
        return Err(PriceError::Invalid);
    }
    let effective = row.effective_from.trim();
    if !effective.is_empty() && time::parse_day(effective).is_none() {
        return Err(PriceError::Invalid);
    }
    Ok(PriceVersion {
        model: model.to_owned(),
        effective_from: effective.to_owned(),
        input: row.input,
        cached: row.cached,
        cached_write: row.cached_write,
        output: row.output,
    })
}

// Check each trimmed (model, date) pair in input order. The editor rejects
// duplicates while the persisted reader skips them and keeps the first.
fn unique_prices(rows: &[PriceVersion]) -> impl Iterator<Item = Result<PriceVersion, PriceError>> {
    let mut seen = BTreeSet::new();
    rows.iter().map(move |row| {
        let price = normalize_price(row)?;
        if !seen.insert((row.model.trim(), row.effective_from.trim())) {
            return Err(PriceError::Duplicate);
        }
        Ok(price)
    })
}

fn sort_prices(rows: &mut [PriceVersion]) {
    rows.sort_unstable_by(|a, b| (&a.model, &a.effective_from).cmp(&(&b.model, &b.effective_from)));
}

/// Validate a complete editor submission. Partial or duplicate rows are rejected.
pub fn validate_prices(rows: &[PriceVersion]) -> Result<Vec<PriceVersion>, PriceError> {
    if rows.len() > MAX_PRICES { return Err(PriceError::TooMany); }
    let mut out = unique_prices(rows).collect::<Result<Vec<_>, _>>()?;
    sort_prices(&mut out);
    Ok(out)
}

/// Skip invalid persisted rows before applying the cap, then sort by model and date.
pub fn normalize_prices(rows: &[PriceVersion]) -> Vec<PriceVersion> {
    let mut out: Vec<_> = unique_prices(rows).filter_map(Result::ok).take(MAX_PRICES).collect();
    sort_prices(&mut out);
    out
}

#[derive(Clone, Debug, Default)]
pub struct PriceTable {
    rows: Vec<PriceVersion>,
    pub version: Option<String>,
    pub versioned: bool,
}

pub fn version_stamp(rows: &[PriceVersion]) -> Option<String> {
    if rows.is_empty() { return None; }
    let mut parts: Vec<String> = rows.iter().map(|row| {
        let write = row.cached_write.map_or_else(String::new, |v| v.to_string());
        format!("{}|{}|{}|{}|{}|{}", row.model, row.input, row.cached, write, row.output, row.effective_from)
    }).collect();
    parts.sort();
    Some(format!("p2-{:012x}", crate::fingerprint::fnv1a(parts.join("\n").as_bytes()) & 0xffff_ffff_ffff))
}

impl PriceTable {
    pub fn new(rows: &[PriceVersion]) -> Self {
        let rows = normalize_prices(rows);
        Self {
            version: version_stamp(&rows),
            versioned: rows.iter().any(|row| !row.effective_from.is_empty()),
            rows,
        }
    }

    pub fn rows(&self) -> &[PriceVersion] { &self.rows }
    pub fn is_empty(&self) -> bool { self.rows.is_empty() }
    pub fn has(&self, model: &str) -> bool {
        self.rows.binary_search_by(|row| row.model.as_str().cmp(model)).is_ok()
    }

    /// The version in force on the given local day. An empty effective date is
    /// a legacy "always" row; if no day is passed, the latest row is returned.
    pub fn price_for(&self, model: &str, day: Option<&str>) -> Option<&PriceVersion> {
        // Rows are unique and ordered by (model, date). The last eligible
        // entry can be a previous model when this model has no current rate.
        let end = self.rows.partition_point(|row| match row.model.as_str().cmp(model) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => day.is_none_or(|d| row.effective_from.as_str() <= d),
            std::cmp::Ordering::Greater => false,
        });
        self.rows[..end].last().filter(|row| row.model == model)
    }

    pub fn model_cost(&self, model: &str, totals: &Totals, day: Option<&str>) -> Option<f64> {
        let price = self.price_for(model, day)?;
        let write_rate = price.cached_write.unwrap_or(price.input);
        Some((
            totals.input_tokens as f64 * price.input
                + totals.cache_creation_input_tokens as f64 * write_rate
                + totals.cached_input_tokens as f64 * price.cached
                + totals.output_tokens as f64 * price.output
        ) / 1_000_000.0)
    }
}

/// Classify a row for the chart legend and bar rendering. Mirrors the original
/// shared usage-format costState: no activity, unpriced, partial, real zero, priced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostState { None, Unpriced, Partial, Zero, Priced }

pub fn cost_state(totals: &Totals, cost: Option<f64>, unpriced_models: u64) -> CostState {
    if totals.total_tokens == 0 && totals.billable_total_tokens == 0 && totals.conversation_count == 0 {
        return CostState::None;
    }
    let Some(cost) = cost.filter(|v| v.is_finite()) else { return CostState::Unpriced; };
    if unpriced_models > 0 { return CostState::Partial; }
    if cost == 0.0 { CostState::Zero } else { CostState::Priced }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(model: &str, effective: &str, input: f64, cached: f64, write: Option<f64>, output: f64) -> PriceVersion {
        PriceVersion {
            model: model.to_owned(),
            effective_from: effective.to_owned(),
            input,
            cached,
            cached_write: write,
            output,
        }
    }

    #[test]
    fn cost_state_separates_no_activity_unpriced_partial_zero_and_priced() {
        use CostState::{Partial, Priced, Unpriced, Zero};
        let empty = Totals::default();
        assert_eq!(cost_state(&empty, None, 0), CostState::None);
        assert_eq!(cost_state(&empty, Some(0.), 0), CostState::None);
        for active in [
            Totals { total_tokens: 1_000, ..Default::default() },
            Totals { billable_total_tokens: 1_000, ..Default::default() },
            Totals { conversation_count: 1, ..Default::default() },
        ] {
            assert_eq!(cost_state(&active, None, 0), Unpriced);
            assert_eq!(cost_state(&active, None, 2), Unpriced);
            assert_eq!(cost_state(&active, Some(f64::NAN), 0), Unpriced);
            assert_eq!(cost_state(&active, Some(f64::INFINITY), 1), Unpriced);
            assert_eq!(cost_state(&active, Some(0.4), 1), Partial);
            assert_eq!(cost_state(&active, Some(0.), 1), Partial);
            assert_eq!(cost_state(&active, Some(0.), 0), Zero);
            assert_eq!(cost_state(&active, Some(2.25), 0), Priced);
        }
    }

    #[test]
    fn price_changes_reestimate_only_days_on_or_after_effective_date() {
        let rows = validate_prices(&[
            row("m", "2026-03-01", 1.0, 0.5, None, 2.0),
            row("m", "2026-03-02", 2.0, 1.0, Some(3.0), 4.0),
        ]).unwrap();
        let table = PriceTable::new(&rows);
        let totals = Totals {
            input_tokens: 1_000_000,
            cached_input_tokens: 1_000_000,
            cache_creation_input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            total_tokens: 4_000_000,
            billable_total_tokens: 4_000_000,
            ..Default::default()
        };
        assert_eq!(table.model_cost("m", &totals, Some("2026-02-28")), None);
        assert_eq!(table.model_cost("m", &totals, Some("2026-03-01")), Some(4.5));
        assert_eq!(table.model_cost("m", &totals, Some("2026-03-02")), Some(10.0));
        assert_eq!(table.model_cost("m", &totals, Some("2026-03-05")), Some(10.0));
        assert_eq!(table.model_cost("other", &totals, Some("2026-03-05")), None);
    }

    #[test]
    fn normalized_price_lookup_keeps_first_valid_version_and_model_boundaries() {
        let mut rows = vec![
            row("a", "", 1., 1., None, 1.),
            row("m", "2026-02-01", 2., 1., None, 1.),
            row("m", "2026-01-01", -5., 1., None, 1.),
            row(" m ", " 2026-01-01 ", 3., 1., None, 1.),
            row("m", "2026-01-01", 4., 1., None, 1.),
            row("z", "", 5., 1., None, 1.),
        ];
        let table = PriceTable::new(&rows);
        assert_eq!(table.rows().len(), 4);
        assert!(table.has("m") && !table.has("n"));
        assert_eq!(table.price_for("n", None), None);
        assert_eq!(table.price_for("m", Some("2025-12-31")), None);
        assert_eq!(table.price_for("m", Some("2026-01-01")).unwrap().input, 3.);
        assert_eq!(table.price_for("m", None).unwrap().input, 2.);
        assert_eq!(table.price_for("z", Some("2000-01-01")).unwrap().input, 5.);
        assert_eq!(table.version, PriceTable::new(table.rows()).version);
        for i in 0..MAX_PRICES {
            rows.push(row(&format!("b{i:03}"), "", 1., 1., None, 1.));
        }
        let capped = PriceTable::new(&rows);
        assert_eq!(capped.rows().len(), MAX_PRICES);
        assert!(capped.has("z") && capped.has("b095") && !capped.has("b096"));
    }

    #[test]
    fn price_validation_rejects_partial_invalid_and_duplicate_rows() {
        assert_eq!(normalize_price(&row("m", "", 1.0, 0.0, None, 2.0)), Ok(row("m", "", 1.0, 0.0, None, 2.0)));
        assert_eq!(normalize_price(&row(" ", "", 1.0, 0.0, None, 2.0)), Err(PriceError::Invalid));
        assert_eq!(normalize_price(&row("m", "2026-02-30", 1.0, 0.0, None, 2.0)), Err(PriceError::Invalid));
        assert_eq!(normalize_price(&row("m", "", -1.0, 0.0, None, 2.0)), Err(PriceError::Invalid));
        assert_eq!(normalize_price(&row("m", "", 1.0, 0.0, Some(1_000_001.0), 2.0)), Err(PriceError::Invalid));
        let duplicate = [
            row("m", "", 1.0, 0.0, None, 2.0),
            row(" m ", "", 2.0, 0.0, None, 3.0),
        ];
        assert_eq!(validate_prices(&duplicate), Err(PriceError::Duplicate));
        let many: Vec<PriceVersion> = (0..=MAX_PRICES)
            .map(|index| row(&format!("m{index}"), "", 1.0, 0.0, None, 2.0))
            .collect();
        assert_eq!(validate_prices(&many), Err(PriceError::TooMany));
    }
}
