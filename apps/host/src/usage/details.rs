//! Detail index for projects, sessions, skills and tools. Only aggregate
//! metadata is stored: hashed session/project IDs, local display titles and
//! tool/skill names. Prompts, responses, command arguments and raw paths are
//! never persisted.
use super::types::{Source, Totals};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionBucket {
    pub source: Source,
    /// Stable digest of the source session id; never the raw id.
    pub session: String,
    pub title: String,
    /// Stable digest of the normalized working directory.
    pub project: String,
    pub project_name: String,
    pub model: String,
    pub hour_start: i64,
    pub first_at: i64,
    pub last_at: i64,
    pub active_seconds: f64,
    #[serde(flatten)]
    pub totals: Totals,
}

impl Default for SessionBucket {
    fn default() -> Self {
        Self {
            source: Source::Codex, session: String::new(), title: String::new(), project: String::new(),
            project_name: String::new(), model: String::new(), hour_start: 0, first_at: 0,
            last_at: 0, active_seconds: 0.0, totals: Totals::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityRow {
    pub source: Source,
    pub session: String,
    pub project: String,
    pub project_name: String,
    pub model: String,
    pub hour_start: i64,
    /// `tool` or `skill`.
    pub kind: String,
    pub name: String,
    pub calls: u64,
    pub last_at: i64,
}

impl Default for ActivityRow {
    fn default() -> Self {
        Self {
            source: Source::Codex, session: String::new(), project: String::new(),
            project_name: String::new(), model: String::new(), hour_start: 0,
            kind: String::new(), name: String::new(), calls: 0, last_at: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DetailStatus {
    Pending,
    Partial,
    #[default]
    Ready,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DetailsIndex {
    pub sessions: Vec<SessionBucket>,
    pub activities: Vec<ActivityRow>,
    pub status: BTreeMap<Source, DetailStatus>,
}

/// Return the stable public id for a raw identifier. The project id uses the
/// same digest so display-only identifiers never leave this module in the raw.
pub fn stable_id(prefix: &str, value: &str) -> String {
    crate::fingerprint::paired(prefix.bytes().chain([0]).chain(value.bytes()))
}
