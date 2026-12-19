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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thinking {
    pub supported: bool,
    pub enabled: bool,
    pub effort: String,
}
impl Default for Thinking {
    fn default() -> Self {
        Self {
            supported: false,
            enabled: false,
            effort: "auto".into(),
        }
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
            && !EFFORTS.contains(&t.effort.as_str())
        {
            return Err("思考强度无效".into());
        }
        Ok(())
    }
}
const EFFORTS: &[&str] = &["auto", "low", "medium", "high", "xhigh", "max"];
const STANDARD: &[&str] = &["auto", "low", "medium", "high"];
const DEEP: &[&str] = &["auto", "low", "high", "max"];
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
    pub fn levels(self) -> &'static [&'static str] {
        match self {
            Self::Toggle | Self::Fixed => &[],
            Self::Standard | Self::FixedLevels => STANDARD,
            Self::Deep => DEEP,
            Self::All | Self::Budget => EFFORTS,
        }
    }
}

pub fn reasoning_mode(base: &str, model: &str) -> ReasoningMode {
    let id = model.to_ascii_lowercase();
    let id = id.split('/').next_back().unwrap_or("");
    let site = Url::parse(base).ok();
    let host = site.as_ref().and_then(|u| u.host_str()).unwrap_or("");
    if id.starts_with("deepseek-r1") || id.starts_with("glm-5.3") || id.starts_with("minimax-m") {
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
        legacy: usize,
        fallback: Option<u32>,
        probe: bool,
    ) {
        let id = self.id.to_ascii_lowercase();
        let normalized = id.rsplit('/').next().unwrap_or(&id);
        let mode = reasoning_mode(&p.base_url, &id);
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
        let legacy_deep = host == "api.deepseek.com" || p.id.eq_ignore_ascii_case("deepseek");
        let legacy_budget = mode == ReasoningMode::Budget && id.contains("deepseek-v");
        let setting = self.capabilities.thinking.as_ref();
        if setting.is_some_and(|t| !t.supported) || mode == ReasoningMode::Fixed {
            return;
        }
        if setting.is_none() && !legacy_deep && !legacy_budget && !responses {
            return;
        }
        let enabled = mode.fixed() || setting.map_or(legacy != 0, |t| t.enabled);
        let wanted = setting.map_or(LEVELS[legacy], |t| t.effort.as_str());
        let effort = if mode.levels().contains(&wanted) {
            wanted
        } else if matches!(wanted, "max" | "xhigh") {
            "high"
        } else {
            "auto"
        };
        let fixed = mode.fixed();
        if responses {
            if enabled && effort != "auto" {
                body["reasoning"] =
                    json!({"effort":if setting.is_none()&&effort=="max"{"high"}else{effort}});
            } else if !enabled && setting.is_some() && !fixed {
                body["reasoning"] = json!({"effort":"none"});
            }
        } else if mode == ReasoningMode::Budget {
            body["enable_thinking"] = json!(enabled);
            if enabled && effort != "auto" {
                let n = match effort {
                    "low" => 1024,
                    "medium" => 4096,
                    "high" => 8192,
                    "xhigh" => 16384,
                    _ => 32768,
                };
                body["thinking_budget"] = json!(n);
            }
        } else if mode == ReasoningMode::Deep
            || legacy_deep
            || mode == ReasoningMode::Toggle
                && !normalized.starts_with("qwen")
                && !url.as_ref().is_some_and(local)
        {
            body["thinking"] = json!({"type":if enabled{"enabled"}else{"disabled"}});
            if enabled && effort != "auto" && mode != ReasoningMode::Toggle {
                body["reasoning_effort"] = json!(effort);
            }
        } else if mode == ReasoningMode::Toggle {
            body["enable_thinking"] = json!(enabled);
        } else if enabled && effort != "auto" {
            body["reasoning_effort"] = json!(effort);
        } else if !enabled && !fixed {
            body["reasoning_effort"] = json!("none");
        }
    }
}
