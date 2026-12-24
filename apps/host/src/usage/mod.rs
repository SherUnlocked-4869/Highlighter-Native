//! Local AI CLI usage accounting. This module is shared by the GPUI home view
//! and the host library so the same code performs discovery, parsing, storage
//! and querying. It never modifies CLI logs and never uploads data.
mod aggregate;
pub mod codex;
pub mod details;
pub mod dsh;
pub mod exchange;
pub mod opencode;
pub mod pricing;
mod revision;
pub use revision::StoreRevision;
pub mod query;
pub mod scan;
pub mod store;
pub mod time;
pub mod types;
pub use details::{ActivityRow, DetailStatus, DetailsIndex, SessionBucket};
pub use store::{CachedFile, SourceCache, Store, StoreError, UsageData};
pub use pricing::{CostFields, CostState, PriceError, PriceTable, cost_state, validate_prices};
pub use query::QuerySpec;
pub use scan::{ParsedFile, ScanEnv, ScanProgress, ScanReport, scan_all, scan_source};
pub use time::{DayRange, Period, RangeError, TimeZone};
pub use types::{Bucket, PriceVersion, Source, SourceState, SourceStatus, Totals};

/// The original wording for the three source display names. Callers translate
/// nothing here: these labels are identical in every locale.
pub fn source_label(source: Source) -> &'static str { source.label() }
