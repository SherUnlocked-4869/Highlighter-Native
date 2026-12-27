//! Snapshot statistics for the review window. Creation and finish times are
//! independent, so the report's current overdue/waiting rows cannot be used
//! to reconstruct these events.
use super::{Board, clock::DAYS, day};
use crate::usage::time::{civil_from_days, days_from_civil};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    Day,
    Month,
    Year,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trends {
    pub unit: Unit,
    pub buckets: Vec<Bucket>,
}

/// Inclusive local calendar days, clipped to the requested range. The IDs
/// preserve board order for drill-down. Late finishes also appear in completed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bucket {
    pub from: i64,
    pub to: i64,
    pub created: Vec<u64>,
    pub completed: Vec<u64>,
    pub late: Vec<u64>,
    pub skipped: Vec<u64>,
}

impl Unit {
    fn ordinal(self, date: i64) -> i64 {
        match self {
            Self::Day => date,
            Self::Month => {
                let (y, m, _) = civil_from_days(date);
                i64::from(y) * 12 + i64::from(m) - 1
            }
            Self::Year => i64::from(civil_from_days(date).0),
        }
    }

    fn start(self, ordinal: i64) -> i64 {
        let (year, month) = match self {
            Self::Day => return ordinal,
            Self::Month => (ordinal / 12, ordinal % 12 + 1),
            Self::Year => (ordinal, 1),
        };
        days_from_civil(year as i32, month as u32, 1).expect("valid calendar period")
    }
}

impl Board {
    /// One pass over the current list membership and status. Include empty
    /// periods, using days up to 92 days, then months up to 120 calendar months.
    pub fn trends(&self, from: i64, to: i64, list: Option<u64>) -> Trends {
        if from > to || !DAYS.contains(&from) || !DAYS.contains(&to) {
            return Trends::default();
        }
        let unit = if to - from < 92 {
            Unit::Day
        } else if Unit::Month.ordinal(to) - Unit::Month.ordinal(from) < 120 {
            Unit::Month
        } else {
            Unit::Year
        };
        let first = unit.ordinal(from);
        let mut buckets: Vec<_> = (first..=unit.ordinal(to))
            .map(|n| Bucket {
                from: unit.start(n).max(from),
                to: (unit.start(n + 1) - 1).min(to),
                ..Bucket::default()
            })
            .collect();
        let index = |minute| {
            let date = day(minute);
            (from..=to)
                .contains(&date)
                .then(|| (unit.ordinal(date) - first) as usize)
        };
        for task in &self.tasks {
            if task.trash.is_some() || list.is_some_and(|id| id != task.list) {
                continue;
            }
            if let Some(i) = task.created.and_then(index) {
                buckets[i].created.push(task.id);
            }
            if let Some(done) = task.done
                && let Some(i) = index(done)
            {
                let bucket = &mut buckets[i];
                if task.skipped {
                    bucket.skipped.push(task.id);
                } else {
                    bucket.completed.push(task.id);
                    if task.due.is_some_and(|due| done > due) {
                        bucket.late.push(task.id);
                    }
                }
            }
        }
        Trends { unit, buckets }
    }
}
