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

impl DetailStatus {
    pub fn as_str(self) -> &'static str {
        match self { Self::Pending => "pending", Self::Partial => "partial", Self::Ready => "ready" }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s { "pending" => Self::Pending, "partial" => Self::Partial, "ready" => Self::Ready, _ => return None })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DetailsIndex {
    pub sessions: Vec<SessionBucket>,
    pub activities: Vec<ActivityRow>,
    pub status: BTreeMap<Source, DetailStatus>,
}

impl DetailsIndex {
    pub fn clear_source(&mut self, source: Source) {
        self.sessions.retain(|r| r.source != source);
        self.activities.retain(|r| r.source != source);
        self.status.remove(&source);
    }
    pub fn has_any(&self) -> bool { !self.sessions.is_empty() || !self.activities.is_empty() }
}

/// Return the stable public id for a raw identifier. The project id uses the
/// same digest so display-only identifiers never leave this module in the raw.
pub fn stable_id(prefix: &str, value: &str) -> String {
    // 128-bit FNV-1a is deterministic, does not expose the raw identifier,
    // and needs no extra dependency or cryptographic side channel.
    let mut hi: u64 = 0xcbf29ce484222325;
    let mut lo: u64 = 0x84222325cbf29ce4;
    for byte in prefix.bytes().chain([0]).chain(value.bytes()) {
        hi = (hi ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        lo = (lo ^ u64::from(byte.rotate_left(1))).wrapping_mul(0x100000001b3);
    }
    format!("{hi:016x}{lo:016x}")
}

pub fn hex16(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    out
}
