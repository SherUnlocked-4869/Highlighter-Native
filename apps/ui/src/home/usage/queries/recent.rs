//! One exclusive, page-scoped projection. Consumers receive query payloads,
//! never a ledger they can save. A cold read owns and compacts the original
//! vectors instead of cloning the parser cache or 24 months of records.
use super::*;
use husage::{DayRange, StoreRevision, UsageData, exchange::SnapshotMeta};

const LIMIT: usize = 16 * 1024 * 1024;

#[derive(PartialEq, Eq)]
struct Key {
    revision: StoreRevision,
    zone: TimeZone,
    zone_label: String,
    range: DayRange,
}

impl Key {
    fn new(store: &husage::Store, view: &View) -> Option<Self> {
        let spec = match view {
            View::Dashboard {
                spec,
                yearly: false,
                ..
            }
            | View::Hour { spec, .. } => spec,
            _ => return None,
        };
        let range = husage::time::rolling_days(30, spec.tz, spec.now);
        let selected = spec.range().ok()?;
        if selected.start_epoch < range.start_epoch || selected.end_epoch > range.end_epoch {
            return None;
        }
        Some(Self {
            revision: store.revision()?,
            zone: spec.tz,
            zone_label: if spec.tz == TimeZone::Local {
                husage::time::local_time_zone_label()
            } else {
                String::new()
            },
            range,
        })
    }
}

struct Recent {
    key: Key,
    data: UsageData,
    snapshots: Vec<SnapshotMeta>,
    db_size: u64,
}

fn trim<T>(rows: &mut Vec<T>, keep: impl FnMut(&T) -> bool) {
    rows.retain(keep);
    rows.shrink_to_fit();
}

fn strings<const N: usize>(fields: [&String; N]) -> usize {
    fields.iter().map(|s| s.capacity()).sum()
}

fn capacity<T>(rows: &Vec<T>) -> usize {
    rows.capacity() * size_of::<T>()
}

impl Recent {
    fn new(
        key: Key,
        mut data: UsageData,
        snapshots: Vec<SnapshotMeta>,
        db_size: u64,
    ) -> Option<Box<Self>> {
        data.cache.clear();
        trim(&mut data.buckets, |r| {
            key.range.contains_epoch(r.hour_start)
        });
        trim(&mut data.details.sessions, |r| {
            key.range.contains_epoch(r.hour_start)
        });
        trim(&mut data.details.activities, |r| {
            key.range.contains_epoch(r.hour_start)
        });
        let result = Self {
            key,
            data,
            snapshots,
            db_size,
        };
        (result.bytes() <= LIMIT).then(|| Box::new(result))
    }

    /// Conservative capacity accounting for the retained projection, not a
    /// claim about process RSS. Each source map has at most three enum keys.
    fn bytes(&self) -> usize {
        let d = &self.data;
        let mut total = size_of::<Self>()
            + 8192
            + self.key.zone_label.capacity()
            + self.key.range.from.capacity()
            + self.key.range.to.capacity()
            + self.key.revision.path_capacity()
            + capacity(&d.buckets)
            + capacity(&d.details.sessions)
            + capacity(&d.details.activities)
            + capacity(&d.prices)
            + capacity(&self.snapshots);
        for b in &d.buckets {
            total += b.model.capacity() + b.usage_precision.as_ref().map_or(0, String::capacity);
        }
        for r in &d.details.sessions {
            total += strings([&r.session, &r.title, &r.project, &r.project_name, &r.model]);
        }
        for r in &d.details.activities {
            total += strings([
                &r.session,
                &r.project,
                &r.project_name,
                &r.model,
                &r.kind,
                &r.name,
            ]);
        }
        for p in &d.prices {
            total += strings([&p.model, &p.effective_from]);
        }
        for s in d.sources.values() {
            total += s.last_error.as_ref().map_or(0, String::capacity)
                + s.detail.as_ref().map_or(0, String::capacity);
        }
        for s in &self.snapshots {
            total += strings([&s.id, &s.from, &s.to, &s.imported_at])
                + capacity(&s.sources)
                + s.sources.iter().map(String::capacity).sum::<usize>()
                + s.price_version.as_ref().map_or(0, String::capacity)
                + s.generated_at.as_ref().map_or(0, String::capacity);
        }
        total
    }
}

#[derive(Default)]
pub(super) struct Cache {
    recent: Option<Box<Recent>>,
    #[cfg(test)]
    pub(super) reads: usize,
}

impl Cache {
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.recent.as_ref().map_or(0, |r| r.bytes())
    }

    pub(super) fn read(&mut self, request: &Request) -> Result<Answer, String> {
        let Request { store, view } = request;
        if matches!(view, View::Disabled) {
            self.recent = None;
            return Ok(Answer::Disabled(store.data_size_bytes()));
        }
        let before = Key::new(store, view);
        if let Some(recent) = &self.recent
            && Some(&recent.key) == before.as_ref()
        {
            let result = request.query(&recent.data, recent.db_size, Ok(recent.snapshots.clone()));
            if before == Key::new(store, view) {
                return result;
            }
        }

        self.recent = None;
        #[cfg(test)]
        {
            self.reads += 1;
        }
        let data = match store.load() {
            Ok(data) => data,
            Err(_) if matches!(view, View::Hour { .. }) => {
                let View::Hour { owner, day, .. } = view else {
                    unreachable!()
                };
                return Ok(Answer::Hour {
                    owner: *owner,
                    day: day.clone(),
                    hours: None,
                });
            }
            Err(e) => return Err(e.message().to_owned()),
        };
        if matches!(view, View::Hour { .. }) {
            return request.query(&data, 0, Ok(Vec::new()));
        }
        let db_size = store.data_size_bytes();
        let snapshots = husage::exchange::list_snapshots(store).map_err(|e| e.message());
        let result = request.query(&data, db_size, snapshots.clone())?;
        if let (Some(key), Ok(snapshots)) = (before, snapshots)
            && Key::new(store, view).as_ref() == Some(&key)
        {
            self.recent = Recent::new(key, data, snapshots, db_size);
        }
        Ok(result)
    }
}
