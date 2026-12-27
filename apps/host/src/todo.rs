//! Local personal task list shared by the desktop UI, capture tools and reminder scheduler.
//! See `clock` for the wall-clock representation and `store` for write coordination.
use serde::{Deserialize, Serialize};

mod alarm;
pub use alarm::{Alarm, AlarmTime, MAX_ADVANCE, MAX_REMINDERS};
mod batch;
mod clock;
mod edit;
mod export;
mod import;
pub(crate) use import::validate_drafts;
pub mod import_file;
pub mod ingress;
mod query;
pub use query::TaskStatus;
mod recognize;
pub(crate) use recognize::outage_drafts;
pub use recognize::recognize;
pub use recognize::times::{TimeEvidence, TimeHit};
mod repeat;
pub mod runtime;
mod series;
mod smart;
pub use smart::{Criterion, Rule, SmartIndex, SmartList};
mod store;
#[cfg(test)]
mod tests;
pub mod trends;
mod validate;
pub use batch::Bulk;
pub use clock::{day, format_day, format_time, minute_label, now, parse_time, time_label};
pub use store::{BackupScope, CONFLICT, load, path, save, save_from, update, watch_root};
pub(crate) use store::{FILE, FOLDER, MAX_BYTES, WRITER, backup_scope, verify_sealed};

/// Character limit shared by title validation and the paste preview.
pub const TITLE_LIMIT: usize = validate::TITLE;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub revision: u64,
    pub tasks: Vec<Task>,
    pub lists: Vec<List>,
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub smart_lists: Vec<SmartList>,
    pub templates: Vec<Template>,
    pub hide_title: bool,
    /// Never recycle an ID after permanent deletion or undo.
    pub high_water: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    pub name: String,
    pub color: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: u64,
    /// Local minute of creation. Older records have no reliable timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    pub title: String,
    pub notes: String,
    /// Zero means uncategorized. It is never stored as a named list.
    pub list: u64,
    pub star: bool,
    /// All timestamps are local minutes except plan, which is a calendar day.
    pub due: Option<i64>,
    pub start: Option<i64>,
    pub plan: Option<i64>,
    /// Effective reminder for this occurrence, including a user snooze.
    pub remind: Option<i64>,
    /// Preserve the first scheduled minute across repeated ten-minute snoozes.
    /// An untouched v1 task has no such field on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_from: Option<i64>,
    pub notified: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alarms: Vec<Alarm>,
    pub done: Option<i64>,
    pub trash: Option<i64>,
    pub deps: Vec<u64>,
    pub tags: Vec<String>,
    pub steps: Vec<Step>,
    pub repeat: Option<Repeat>,
    /// The immediately preceding occurrence, so reopening cannot silently duplicate work.
    pub previous: Option<u64>,
    pub skipped: bool,
    /// Original preferred day when moving through short months.
    pub month_day: Option<u8>,
    pub source: String,
    pub original: String,
    pub reference: Option<Reference>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub kind: String,
    pub target: String,
    pub offset_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub title: String,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    After(u16),
}

/// Read-only result for a proposed rule. Never submit this copy as a new task.
pub struct RepeatPreview {
    pub task: Task,
    pub existing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub id: u64,
    pub name: String,
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub name: String,
    pub list: Option<u64>,
    pub star: bool,
    pub week: bool,
    pub tag: String,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_range: Option<DateRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_range: Option<DateRange>,
}

/// Inclusive local calendar days. An absent timestamp never matches a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateRange {
    pub start: i64,
    pub end: i64,
}

impl DateRange {
    pub fn between(first: i64, second: i64) -> Self {
        Self {
            start: first.min(second),
            end: first.max(second),
        }
    }

    fn valid(self) -> bool {
        self.start <= self.end
            && clock::DAYS.contains(&self.start)
            && clock::DAYS.contains(&self.end)
    }

    fn covers(self, timestamp: Option<i64>) -> bool {
        timestamp.is_some_and(|t| (self.start..=self.end).contains(&day(t)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum View {
    #[default]
    Next,
    Today,
    Inbox,
    All,
    Wait,
    Done,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Due,
    List,
    Star,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportMode {
    #[default]
    One,
    Split,
    Chain,
}

impl Task {
    pub fn active(&self) -> bool {
        self.done.is_none() && self.trash.is_none()
    }

    fn scheduled_reminder(&self) -> Option<i64> {
        self.snoozed_from.or(self.remind)
    }

    fn receipt_for(&self, value: Option<i64>) -> Option<i64> {
        if value == self.remind {
            self.notified
        } else {
            // Returning to the original alert minute does not replay it.
            value.filter(|&m| self.snoozed_from == Some(m))
        }
    }

    /// An explicit reminder edit supersedes the one-off snooze, even if the
    /// user picked the same minute as the currently postponed reminder.
    pub fn set_reminder(&mut self, value: Option<i64>) {
        self.notified = self.receipt_for(value);
        self.remind = value;
        self.snoozed_from = None;
    }

    /// The notification scheduler changes only the delivery receipt. Keep
    /// derived equality for every other field, including future additions.
    pub fn same_content(&self, other: &Self) -> bool {
        self.same_except_receipts(other)
    }
}

impl Board {
    /// Compare the full editable snapshot, including task order, ID allocation,
    /// settings and saved workflows. Only revisions and delivery receipts vary.
    pub fn same_content(&self, other: &Board) -> bool {
        let Self {
            revision: _,
            tasks,
            lists,
            filters,
            smart_lists,
            templates,
            hide_title,
            high_water,
        } = self;
        high_water == &other.high_water
            && hide_title == &other.hide_title
            && lists == &other.lists
            && filters == &other.filters
            && smart_lists == &other.smart_lists
            && templates == &other.templates
            && tasks.len() == other.tasks.len()
            && tasks
                .iter()
                .zip(&other.tasks)
                .all(|(a, b)| a.same_content(b))
    }

    pub fn get(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    /// Restore the last user edit without rolling back the revision used for conflict detection.
    pub fn undo_from(&mut self, snapshot: &Board) {
        self.apply_snapshot(snapshot);
    }

    /// Receipts belong to a single task and reminder minute, never the due
    /// date. Remember them on finished and trashed items for reopen/restore.
    fn apply_snapshot(&mut self, snapshot: &Board) {
        let floor = self.high_water.max(snapshot.high_water);
        let revision = self.revision;
        // Snoozing also acknowledges the original alert. Undo may race the
        // shell receipt transaction, so keep both the old and effective times.
        let claims: std::collections::HashSet<_> = self
            .tasks
            .iter()
            .flat_map(|t| t.receipts().map(move |m| (t.id, m)))
            .collect();
        self.clone_from(snapshot);
        for task in &mut self.tasks {
            task.acknowledge(&claims);
        }
        self.high_water = floor;
        self.revision = revision;
    }
}
