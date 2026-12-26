//! Local personal task list shared by the desktop UI, capture tools and reminder scheduler.
//! See `clock` for the wall-clock representation and `store` for write coordination.
use serde::{Deserialize, Serialize};

mod clock;
mod edit;
mod export;
mod import;
pub mod ingress;
mod query;
pub use query::TaskStatus;
mod recognize;
pub use recognize::recognize;
mod repeat;
pub mod runtime;
mod store;
#[cfg(test)]
mod tests;
mod validate;
pub use clock::{day, format_day, format_time, now, parse_time, time_label};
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
    pub templates: Vec<Template>,
    pub hide_title: bool,
    /// Never recycle an ID after permanent deletion or undo.
    pub high_water: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub id: u64,
    pub name: String,
    pub color: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub notes: String,
    /// Zero means the inbox, which is never stored as a named list.
    pub list: u64,
    pub star: bool,
    /// All timestamps are local minutes except plan, which is a calendar day.
    pub due: Option<i64>,
    pub start: Option<i64>,
    pub plan: Option<i64>,
    pub remind: Option<i64>,
    pub notified: Option<i64>,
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

    /// The notification scheduler changes only the delivery receipt. Keep
    /// derived equality for every other field, including future additions.
    pub fn same_content(&self, other: &Self) -> bool {
        if self.notified == other.notified {
            return self == other;
        }
        let mut comparable = self.clone();
        comparable.notified = other.notified;
        comparable == *other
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
            templates,
            hide_title,
            high_water,
        } = self;
        high_water == &other.high_water
            && hide_title == &other.hide_title
            && lists == &other.lists
            && filters == &other.filters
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
        let claims: std::collections::HashMap<_, _> = self
            .tasks
            .iter()
            .filter_map(|t| {
                t.notified
                    .filter(|&m| t.remind == Some(m))
                    .map(|m| (t.id, m))
            })
            .collect();
        self.clone_from(snapshot);
        for task in &mut self.tasks {
            task.notified = task
                .remind
                .filter(|&m| task.notified == Some(m) || claims.get(&task.id) == Some(&m));
        }
        self.high_water = floor;
        self.revision = revision;
    }
}
