//! Shared policy for the model editor and each outgoing request.
use super::*;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub timeout_secs: Option<u32>,
    pub streaming: Option<bool>,
    pub request_path: String,
    pub models_path: String,
}
impl Connection {
    pub(super) fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.timeout_secs.is_some_and(|t| !(1..=600).contains(&t)) {
            return Err("超时请填写 1 至 600 秒".into());
        }
        for path in [&self.request_path, &self.models_path] {
            if path.is_empty() {
                continue;
            }
            // Paths are always relative to the configured API base, never URLs.
            if path.len() > 512
                || !path.starts_with('/')
                || path.contains("//")
                || path.split('/').any(|x| matches!(x, "." | ".."))
                || !path
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/-._~:".contains(&c))
            {
                return Err("接口路径须以 / 开头，不含域名、参数或相对目录".into());
            }
        }
        Ok(())
    }
}

// Toolbar preferences persist indices. Keep the original four slots in order
// and store provider capabilities by wire name, independent of menu order.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Off,
    Low,
    High,
    Max,
    Medium,
    XHigh,
    Auto,
}
use Effort::*;
pub(super) const LEVELS: [Effort; 7] = [Off, Low, High, Max, Medium, XHigh, Auto];
impl Effort {
    pub fn index(self) -> usize {
        LEVELS
            .iter()
            .position(|&e| e == self)
            .expect("toolbar effort")
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thinking {
    pub supported: bool,
    // Older records have enabled/effort for a single invocation. Neither
    // describes the model's capability set. Use the adapter defaults instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<Effort>,
}

#[derive(Clone)]
pub struct ThinkingOptions {
    pub mode: ReasoningMode,
    pub levels: Vec<Effort>,
}
impl ThinkingOptions {
    // The settings page and the request builder must use the same fallback.
    // A model switch never rewrites the user's preference for the previous model.
    pub fn resolve(&self, index: usize) -> Option<Effort> {
        let wanted = LEVELS.get(index).copied()?;
        if self.levels.contains(&wanted) {
            Some(wanted)
        } else if self.mode == ReasoningMode::Toggle && wanted != Off && self.levels.contains(&Auto)
        {
            Some(Auto)
        } else {
            self.levels.first().copied()
        }
    }
}

impl Thinking {
    pub fn recommended(base: &str, id: &str) -> Option<Self> {
        let mode = reasoning_mode(base, id);
        mode.recommended_for(id).then(|| Self {
            supported: true,
            levels: mode.levels().to_vec(),
        })
    }
}

impl ReasoningMode {
    fn recommended_for(self, id: &str) -> bool {
        let lower = id.to_ascii_lowercase();
        let name = lower.rsplit('/').next().unwrap_or("");
        self.fixed()
            || name.starts_with("deepseek-v4")
            || name.starts_with("gemini-2.5")
            || name.starts_with("gpt-5")
            || name.starts_with("qwen3")
            || matches!(
                name,
                "qwen-plus" | "kimi-k2.6" | "mimo-v2.5" | "mimo-v2.5-pro" | "deepseek-v3.2"
            )
    }
}
impl ModelCapabilities {
    pub fn validate(&self) -> Result<(), String> {
        if self.context == Some(0)
            || self.max_output == Some(0)
            || self
                .context
                .zip(self.max_output)
                .is_some_and(|(ctx, out)| out >= ctx)
        {
            return Err("最大输出需为正整数，且小于上下文长度".into());
        }
        if let Some(t) = &self.thinking
            && (!t.levels.is_empty() && t.levels.iter().all(|&e| e == Off)
                || t.levels
                    .iter()
                    .enumerate()
                    .any(|(i, e)| t.levels[..i].contains(e)))
        {
            return Err("思考强度无效".into());
        }
        Ok(())
    }

    fn allowed_levels(&self, mode: ReasoningMode, id: &str) -> impl Iterator<Item = Effort> + '_ {
        let supported = self
            .thinking
            .as_ref()
            .map_or_else(|| mode.recommended_for(id), |t| t.supported);
        mode.levels().iter().copied().filter(move |level| {
            supported
                && self
                    .thinking
                    .as_ref()
                    .is_none_or(|t| t.levels.is_empty() || t.levels.contains(level))
        })
    }

    pub fn supports_thinking(&self, base: &str, id: &str) -> bool {
        self.allowed_levels(reasoning_mode(base, id), id)
            .any(|e| e != Off)
    }

    pub fn thinking_options(&self, base: &str, id: &str) -> ThinkingOptions {
        let mode = reasoning_mode(base, id);
        let mut levels: Vec<_> = self.allowed_levels(mode, id).collect();
        // An edited endpoint or model ID may invalidate the entire set.
        if !levels.iter().any(|&e| e != Off) {
            levels.clear();
        }
        ThinkingOptions { mode, levels }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReasoningMode {
    Toggle,
    Fixed,
    FixedLevels,
    Standard,
    Deep,
    Budget,
    All,
}
impl ReasoningMode {
    pub fn fixed(self) -> bool {
        matches!(self, Self::Fixed | Self::FixedLevels)
    }
    pub fn levels(self) -> &'static [Effort] {
        match self {
            Self::Fixed => &[Auto],
            Self::Toggle => &[Off, Auto],
            Self::FixedLevels => &[Auto, Low, Medium, High],
            Self::Standard => &[Off, Auto, Low, Medium, High],
            Self::Deep => &[Off, Auto, Low, High, Max],
            Self::All | Self::Budget => &[Off, Auto, Low, Medium, High, XHigh, Max],
        }
    }
}

pub fn reasoning_mode(base: &str, model: &str) -> ReasoningMode {
    let id = model.to_ascii_lowercase();
    let id = id.split('/').next_back().unwrap_or("");
    let site = Url::parse(base).ok();
    let host = site.as_ref().and_then(|u| u.host_str()).unwrap_or("");
    if id == "deepseek-reasoner"
        || id.starts_with("deepseek-r1")
        || id.starts_with("glm-5.3")
        || id.starts_with("minimax-m")
    {
        ReasoningMode::Fixed
    } else if host.ends_with(".siliconflow.cn") || host.ends_with(".siliconflow.com") {
        ReasoningMode::Budget
    } else if host == "api.deepseek.com" || id.starts_with("deepseek-v4") {
        ReasoningMode::Deep
    } else if id.starts_with("kimi-")
        || id.starts_with("qwen")
        || id.starts_with("glm-")
        || id.starts_with("mimo-")
        || id.starts_with("doubao-")
        || host == "localhost"
        || host == "127.0.0.1"
    {
        ReasoningMode::Toggle
    } else if id.starts_with("o3")
        || id.starts_with("o4-")
        || id == "gpt-5"
        || id.starts_with("gemini-2.5-pro")
    {
        ReasoningMode::FixedLevels
    } else if id.starts_with("gemini-") || id.starts_with("gpt-5") {
        ReasoningMode::Standard
    } else {
        ReasoningMode::All
    }
}

// Estimate text cost locally. Avoid retaining histories or loading tokenizer files.
pub(super) fn tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    ascii.div_ceil(3) + text.len().saturating_sub(ascii).div_ceil(2)
}
impl Model {
    pub(super) fn output_limit(&self, fallback: Option<u32>) -> Option<u32> {
        let c = &self.capabilities;
        c.max_output.or_else(|| match c.context {
            Some(context) => Some(
                fallback
                    .unwrap_or(AUTO_OUTPUT_TOKENS)
                    .min((context / 4).max(1)),
            ),
            None => fallback,
        })
    }
    pub(super) fn budget(&self, fallback: Option<u32>) -> usize {
        self.capabilities.context.map_or(usize::MAX, |c| {
            c.saturating_sub(self.output_limit(fallback).unwrap_or(0))
                .saturating_sub(16) as usize
        })
    }
    pub(super) fn configure(
        &self,
        p: &Provider,
        body: &mut Value,
        responses: bool,
        reasoning: Option<(ReasoningMode, Effort)>,
        fallback: Option<u32>,
        probe: bool,
    ) {
        let id = self.id.to_ascii_lowercase();
        let normalized = id.rsplit('/').next().unwrap_or(&id);
        let url = Url::parse(&p.base_url).ok();
        let host = url.as_ref().and_then(|u| u.host_str()).unwrap_or("");
        let openai = host == "api.openai.com"
            || id.starts_with("gpt-")
            || id.starts_with("o3")
            || id.starts_with("o4-");
        if let Some(output) = self.output_limit(fallback) {
            let mut n = if probe { output.min(64) } else { output };
            if responses && probe {
                n = n.max(16);
            }
            body[if responses {
                "max_output_tokens"
            } else if openai {
                "max_completion_tokens"
            } else {
                "max_tokens"
            }] = json!(n);
        }
        // Only selection actions choose an effort. Catalog checks, OCR and
        // image requests have no selection preference to apply.
        let Some((mode, effort)) = reasoning else {
            return;
        };
        if mode == ReasoningMode::Fixed {
            return;
        }
        let enabled = effort != Off;
        let explicit = enabled && effort != Auto;
        if responses {
            if explicit {
                body["reasoning"] = json!({"effort": effort});
            } else if !enabled {
                body["reasoning"] = json!({"effort":"none"});
            }
        } else if mode == ReasoningMode::Budget {
            body["enable_thinking"] = json!(enabled);
            if explicit {
                let n = match effort {
                    Low => 1024,
                    Medium => 4096,
                    High => 8192,
                    XHigh => 16384,
                    Max => 32768,
                    _ => return,
                };
                body["thinking_budget"] = json!(n);
            }
        } else if mode == ReasoningMode::Deep
            || mode == ReasoningMode::Toggle
                && !normalized.starts_with("qwen")
                && !url.as_ref().is_some_and(local)
        {
            body["thinking"] = json!({"type":if enabled{"enabled"}else{"disabled"}});
            if explicit {
                body["reasoning_effort"] = json!(effort);
            }
        } else if mode == ReasoningMode::Toggle {
            body["enable_thinking"] = json!(enabled);
        } else if explicit {
            body["reasoning_effort"] = json!(effort);
        } else if !enabled {
            body["reasoning_effort"] = json!("none");
        }
    }
}
