//! The usage page owns one file operation at a time. A reply must belong
//! to the current store and must not unlock a newer operation.
use super::husage::{PriceVersion, QuerySpec, Store, StoreError, exchange};
use std::{fs::File, io::Read, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Prices,
    Export,
    WriteExport,
    Clear,
    Preview,
    Import,
}

#[derive(Default)]
pub(super) struct Jobs {
    generation: u64,
    active: Option<Operation>,
}

impl Jobs {
    pub fn active(&self) -> Option<Operation> {
        self.active
    }

    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn begin(&mut self, action: Operation) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.active = Some(action);
        Some(self.generation)
    }

    pub fn invalidate(&mut self) {
        self.active = None;
    }

    pub fn confirm_export(&mut self, ticket: u64) -> bool {
        if !self.current(ticket) || self.active != Some(Operation::Export) {
            return false;
        }
        self.active = Some(Operation::WriteExport);
        true
    }

    pub fn leave(&mut self) {
        if matches!(self.active, Some(Operation::Preview | Operation::Export)) {
            self.invalidate();
        }
    }

    pub fn current(&self, ticket: u64) -> bool {
        self.generation == ticket && self.busy()
    }

    pub fn finish(&mut self, ticket: u64) -> bool {
        self.generation == ticket && self.active.take().is_some()
    }
}

pub(super) fn write_prices(
    store: &Store,
    expected: &[PriceVersion],
    next: Vec<PriceVersion>,
) -> Result<Vec<PriceVersion>, StoreError> {
    store.update(|data| {
        if data.prices != expected {
            return Err(StoreError::Changed);
        }
        data.prices.clone_from(&next);
        Ok(next)
    })
}

pub(super) struct Export {
    pub name: String,
    pub rows: usize,
    pub text: String,
}

pub(super) fn prepare_export(
    store: &Store,
    spec: &QuerySpec,
    json: bool,
) -> Result<Export, String> {
    let data = store.load().map_err(|e| e.message().to_owned())?;
    let report = exchange::build_report(&data, spec, env!("CARGO_PKG_VERSION"), spec.now)
        .map_err(|e| e.message())?;
    drop(data);
    Ok(Export {
        name: report.file_name(if json { "json" } else { "csv" }),
        rows: report.daily.len(),
        text: if json {
            report.to_json()
        } else {
            report.to_csv()
        },
    })
}

fn read_text(input: impl Read, maximum: usize) -> Result<String, &'static str> {
    let mut bytes = Vec::new();
    input
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "config.usage.dashboard.import-read-failed")?;
    if bytes.len() > maximum {
        return Err("导入的报告超过 8 MiB 上限。");
    }
    String::from_utf8(bytes).map_err(|_| "config.usage.dashboard.import-invalid")
}

pub(super) fn preview_file(
    store: &Store,
    path: &Path,
) -> Result<(String, exchange::ImportPreview), String> {
    let input =
        File::open(path).map_err(|_| "config.usage.dashboard.import-read-failed".to_owned())?;
    // The validator counts UTF-16 units. Bound the UTF-8 read even when
    // the input grows after the user selects it.
    let text = read_text(input, exchange::MAX_REPORT_BYTES * 3)?;
    let preview = exchange::preview_import(store, &text).map_err(|e| e.message())?;
    Ok((text, preview))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_drops_pending_dialogs_but_keeps_confirmed_writes_serialized() {
        let mut jobs = Jobs::default();
        for action in [
            Operation::Export,
            Operation::Preview,
            Operation::Import,
            Operation::Prices,
            Operation::Clear,
        ] {
            let ticket = jobs.begin(action).unwrap();
            jobs.leave();
            let writing = matches!(
                action,
                Operation::Prices | Operation::Import | Operation::Clear
            );
            assert_eq!(jobs.current(ticket), writing);
            assert_eq!(jobs.finish(ticket), writing);
        }
    }

    #[test]
    fn confirmed_export_stays_busy_until_saved_or_store_switches() {
        let mut jobs = Jobs::default();
        let ticket = jobs.begin(Operation::Export).unwrap();
        assert!(jobs.confirm_export(ticket));
        jobs.leave();
        assert!(jobs.begin(Operation::Clear).is_none());
        jobs.invalidate();
        let clear = jobs.begin(Operation::Clear).unwrap();
        assert!(!jobs.confirm_export(ticket));
        assert!(!jobs.finish(ticket));
        assert!(jobs.finish(clear));
    }

    #[test]
    fn report_reader_limits_bytes_and_rejects_non_utf8() {
        assert_eq!(read_text("中".as_bytes(), 3).unwrap(), "中");
        assert!(read_text("中文".as_bytes(), 3).is_err());
        assert!(read_text(&[0xff][..], 3).is_err());
        let mut unlimited = std::io::repeat(0).take(4096);
        assert!(read_text(&mut unlimited, 16).is_err());
        assert_eq!(unlimited.limit(), 4096 - 17);
    }

    #[test]
    fn background_reports_round_trip_without_writing_during_preview() {
        let store = temp();
        let spec = QuerySpec::all(super::super::TimeZone::Utc, 1_800_000_000);
        let output = prepare_export(&store, &spec, true).unwrap();
        assert_eq!(output.rows, 7);
        assert!(output.name.ends_with(".json"));
        let path = store.dir().join(output.name);
        std::fs::create_dir_all(store.dir()).unwrap();
        std::fs::write(&path, &output.text).unwrap();
        let (text, preview) = preview_file(&store, &path).unwrap();
        assert_eq!(text, output.text);
        assert!(preview.mergeable);
        assert!(store.snapshots_raw().unwrap().is_none());
        assert!(
            exchange::commit_import(&store, &text, spec.now)
                .unwrap()
                .imported
        );
        assert!(preview_file(&store, &path).unwrap().1.duplicate);
        let csv = prepare_export(&store, &spec, false).unwrap();
        assert_eq!(csv.rows, 7);
        assert!(csv.name.ends_with(".csv"));
        std::fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn stale_completion_never_cancels_the_current_job() {
        let mut jobs = Jobs::default();
        let old = jobs.begin(Operation::Prices).unwrap();
        assert!(jobs.begin(Operation::Prices).is_none());
        jobs.invalidate();
        let current = jobs.begin(Operation::Prices).unwrap();
        assert!(!jobs.finish(old));
        assert!(jobs.busy());
        assert!(jobs.finish(current));
        assert!(!jobs.finish(current));
    }

    fn temp() -> Store {
        Store::at(std::env::temp_dir().join(format!(
                "usage-price-job-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )))
    }

    #[test]
    fn stale_price_edits_cannot_replace_another_save() {
        let store = temp();
        let price = PriceVersion {
            model: "demo".into(),
            input: 2.,
            ..Default::default()
        };
        let saved = write_prices(&store, &[], vec![price]).unwrap();
        assert_eq!(
            write_prices(&store, &[], Vec::new()),
            Err(StoreError::Changed)
        );
        assert_eq!(store.load().unwrap().prices, saved);
        write_prices(&store, &saved, Vec::new()).unwrap();
        assert!(store.load().unwrap().prices.is_empty());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}
