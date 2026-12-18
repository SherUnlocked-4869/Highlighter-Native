//! Share only short-lived descriptor scans, never device readings or write authorization.
use crate::{
    hid::{self, EnumerateReport},
    win32::HidApi,
};
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const LIFETIME: Duration = Duration::from_millis(500);
#[derive(Default)]
struct Cache {
    report: Option<(Instant, EnumerateReport)>,
}
impl Cache {
    fn read(
        &mut self,
        now: Instant,
        scan: impl FnOnce() -> Result<EnumerateReport, String>,
    ) -> Result<EnumerateReport, String> {
        if let Some((taken, report)) = &self.report {
            if now.saturating_duration_since(*taken) < LIFETIME {
                return Ok(report.clone());
            }
        }
        // Invalidate before scanning: a failure must not turn an expired scan into
        // fresh presence evidence, or turn an unavailable scan into an empty device list.
        self.report = None;
        let report = scan()?;
        self.report = Some((now, report.clone()));
        Ok(report)
    }
}
pub fn scan(api: &HidApi) -> Result<EnumerateReport, String> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    cache.read(Instant::now(), || hid::enumerate_all_report(api))
}
