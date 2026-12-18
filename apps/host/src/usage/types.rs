//! Shared usage contracts: identifiers, token vocabulary and source status.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The three supported local CLI usage sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Source {
    #[default]
    Codex,
    Dsh,
    Opencode,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Codex, Source::Dsh, Source::Opencode];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Codex => "codex",
            Source::Dsh => "dsh",
            Source::Opencode => "opencode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "codex" => Some(Source::Codex),
            "dsh" => Some(Source::Dsh),
            "opencode" => Some(Source::Opencode),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Codex => "Codex",
            Source::Dsh => "DeepSeek Harness",
            Source::Opencode => "OpenCode",
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
}
impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(self.as_str()) }
}
impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = String::deserialize(d)?;
        Source::parse(&value).ok_or_else(|| serde::de::Error::custom("unknown usage source"))
    }
}

/// Absolute bucket totals, matching TokenTracker's queue vocabulary.
/// `input_tokens` is uncached prompt input; `cached_input_tokens` is cache read
/// and `cache_creation_input_tokens` is cache write. `total_tokens` is their sum
/// plus output (the source parsers avoid double-counting reasoning).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub input_tokens: u64,
    #[serde(alias = "cached_tokens")]
    pub cached_input_tokens: u64,
    #[serde(alias = "cache_creation_tokens")]
    pub cache_creation_input_tokens: u64,
    pub output_tokens: u64,
    #[serde(alias = "reasoning_tokens")]
    pub reasoning_output_tokens: u64,
    pub total_tokens: u64,
    pub billable_total_tokens: u64,
    pub conversation_count: u64,
}

impl Totals {
    pub fn is_zero(&self) -> bool {
        self.input_tokens == 0
            && self.cached_input_tokens == 0
            && self.cache_creation_input_tokens == 0
            && self.output_tokens == 0
            && self.reasoning_output_tokens == 0
            && self.total_tokens == 0
            && self.billable_total_tokens == 0
            && self.conversation_count == 0
    }

    pub fn add(&mut self, other: &Self) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.cached_input_tokens = self.cached_input_tokens.saturating_add(other.cached_input_tokens);
        self.cache_creation_input_tokens = self.cache_creation_input_tokens.saturating_add(other.cache_creation_input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.reasoning_output_tokens = self.reasoning_output_tokens.saturating_add(other.reasoning_output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        self.billable_total_tokens = self.billable_total_tokens.saturating_add(other.billable_total_tokens);
        self.conversation_count = self.conversation_count.saturating_add(other.conversation_count);
    }

    /// Tokens shown by the dashboard. Cache can be excluded without changing the stored totals.
    pub fn display_total(&self, include_cache: bool) -> u64 {
        let total = if self.total_tokens != 0 { self.total_tokens } else { self.billable_total_tokens };
        if include_cache { total } else { total.saturating_sub(self.cached_input_tokens) }
    }

    /// Billable tokens used by the original query layer, preferring the explicit column.
    pub fn billable(&self) -> u64 {
        if self.billable_total_tokens != 0 { self.billable_total_tokens } else { self.total_tokens }
    }

    /// Uncached prompt input stored in `input_tokens`.
    pub fn uncached_input(&self) -> u64 { self.input_tokens }

    /// Prompt tokens including cache read and write; used by the cache-hit rate.
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cached_input_tokens)
            .saturating_add(self.cache_creation_input_tokens)
    }

    /// Cache read / (uncached input + cache read + cache write); zero denominator is unknown.
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let denominator = self.prompt_tokens();
        (denominator > 0).then(|| self.cached_input_tokens as f64 / denominator as f64)
    }

    /// Sentinel tokens counted by TokenTracker as billable. Prefer the explicit
    /// field and fall back to total_tokens when a source does not provide it.
    pub fn active(&self) -> bool {
        self.total_tokens > 0 || self.billable_total_tokens > 0 || self.conversation_count > 0
    }
}

/// One absolute half-hour bucket. `hour_start` is UTC seconds since the Unix epoch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bucket {
    pub source: Source,
    pub model: String,
    pub hour_start: i64,
    #[serde(flatten)]
    pub totals: Totals,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_precision: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SourceState {
    Ok,
    Empty,
    Unreadable,
    Absent,
    #[default]
    Error,
}

impl SourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceState::Ok => "ok",
            SourceState::Empty => "empty",
            SourceState::Unreadable => "unreadable",
            SourceState::Absent => "absent",
            SourceState::Error => "error",
        }
    }
    pub fn from_str(value: &str) -> Option<Self> {
        Some(match value {
            "ok" => SourceState::Ok,
            "empty" => SourceState::Empty,
            "unreadable" => SourceState::Unreadable,
            "absent" => SourceState::Absent,
            "error" => SourceState::Error,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceStatus {
    pub state: SourceState,
    pub detected: bool,
    pub readable: bool,
    pub files: u64,
    /// Total bytes of the currently discovered source files, when readable.
    pub size_bytes: Option<u64>,
    pub last_scan_at: Option<i64>,
    pub last_error: Option<String>,
    pub detail: Option<String>,
    pub coverage_start_at: Option<i64>,
}

impl SourceStatus {
    pub fn new(state: SourceState) -> Self {
        Self { state, ..Default::default() }
    }
}

/// A configured versioned price in CNY per million tokens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PriceVersion {
    pub model: String,
    /// Inclusive local day (`YYYY-MM-DD`), or empty for "always".
    pub effective_from: String,
    pub input: f64,
    pub cached: f64,
    pub cached_write: Option<f64>,
    pub output: f64,
}

impl Default for PriceVersion {
    fn default() -> Self {
        Self { model: String::new(), effective_from: String::new(), input: 0.0, cached: 0.0, cached_write: None, output: 0.0 }
    }
}
