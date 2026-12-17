//! Local AI CLI usage accounting. This module is shared by the GPUI home view
//! and the host library so the same code performs discovery, parsing, storage
//! and querying. It never modifies CLI logs and never uploads data.
pub mod details;
pub mod pricing;
pub mod query;
pub mod store;
pub mod time;
pub mod types;
pub use details::{ActivityRow, DetailStatus, DetailsIndex, SessionBucket};
pub use store::{CachedFile, SourceCache, Store, StoreError, UsageData};
pub use pricing::{CostFields, CostState, PriceError, PriceTable, cost_state, validate_prices};
pub use query::QuerySpec;
pub use time::{DayRange, Period, RangeError, TimeZone};
pub use types::{Bucket, PriceVersion, Source, SourceState, SourceStatus, Totals};

/// The original wording for the three source display names. Callers translate
/// nothing here: these labels are identical in every locale.
pub fn source_label(source: Source) -> &'static str { source.label() }
