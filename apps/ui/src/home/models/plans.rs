//! Static Coding Plan metadata from Highlighter's shared/coding-plan-presets.
//! Only a provider created through the plan picker receives these overrides.
use super::*;

pub(super) struct Plan {
    pub id: &'static str,
    pub docs: &'static str,
    pub url: &'static str,
    pub fallback: &'static [(&'static str, &'static str)],
}

pub(super) const PRESETS: &[Plan] = &[
    Plan {
        id: "opencode-go",
        docs: "https://opencode.ai/v2/docs/console/go/",
        url: "https://opencode.ai/zen/go/v1",
        fallback: &[
            ("kimi-k3", "Kimi K3"),
            ("glm-5.3", "GLM 5.3"),
            ("deepseek-v4-flash", "DeepSeek V4 Flash"),
            ("deepseek-v4", "DeepSeek V4"),
            ("kimi-k2.6", "Kimi K2.6"),
            ("mimo-v2.5", "MiMo V2.5"),
            ("glm-5.3-flash", "GLM 5.3 Flash"),
        ],
    },
    Plan {
        id: "glm-coding-plan",
        docs: "https://docs.bigmodel.cn/cn/coding-plan/overview",
        url: "https://open.bigmodel.cn/api/coding/paas/v4",
        fallback: &[("glm-5.3", "GLM 5.3"), ("glm-5.3-flash", "GLM 5.3 Flash")],
    },
    Plan {
        id: "minimax-coding-plan",
        docs: "https://platform.minimax.cn/docs/guides/text-generation",
        url: "https://api.minimax.cn/v1",
        fallback: &[
            ("MiniMax-M3", "MiniMax M3"),
            ("MiniMax-M2.7", "MiniMax M2.7"),
            ("MiniMax-M2.5", "MiniMax M2.5"),
        ],
    },
];

pub(super) fn get(id: &str) -> Option<&'static Plan> {
    PRESETS.iter().find(|plan| plan.id == id)
}

pub(super) fn badge() -> Div {
    div()
        .flex_none()
        .rounded(general::edge(6.))
        .px_2()
        .py_1()
        .bg(gpui::rgb(general::colors().selected))
        .text_color(selected_text())
        .text_size(px(11.))
        .child("Coding Plan")
}

impl Plan {
    pub(super) fn headers(&self) -> BTreeMap<String, String> {
        if self.id == "opencode-go" {
            // Resolve the session placeholder only at request time.
            BTreeMap::from([
                (
                    "User-Agent".into(),
                    format!("highlighter/{}", env!("CARGO_PKG_VERSION")),
                ),
                ("x-opencode-session".into(), "\x24{sessionId}".into()),
            ])
        } else {
            BTreeMap::new()
        }
    }

    pub(super) fn filter(&self, models: Vec<Model>, limit: usize) -> Vec<Model> {
        // The Go catalog also advertises Anthropic /messages and Responses
        // models. Only exclude those documented as incompatible with /chat.
        const OTHER_ENDPOINT: &[&str] = &[
            "minimax-m3",
            "minimax-m2.7",
            "minimax-m2.5",
            "qwen3.8-max",
            "qwen3.8-flash",
            "qwen3.7-max",
            "qwen3.7-plus",
            "qwen3.6-plus",
            "grok-4.7",
            "grok-4.6",
            "gpt-6-luna",
            "gpt-5.6-luna",
            "muse-spark-1.3-contributor",
            "muse-spark-1.2-contributor",
        ];
        let mut seen = HashSet::new();
        models
            .into_iter()
            .filter_map(|model| {
                let id: String = model.id.trim().chars().take(200).collect();
                let key = id.to_lowercase();
                if key.is_empty()
                    || (self.id == "opencode-go" && OTHER_ENDPOINT.contains(&key.as_str()))
                    || !seen.insert(key)
                {
                    return None;
                }
                let name = model.name.trim();
                let name = if name.is_empty() {
                    id.clone()
                } else {
                    name.chars().take(120).collect()
                };
                Some(Model {
                    id,
                    name,
                    capabilities: model.capabilities,
                })
            })
            .take(limit)
            .collect()
    }
}
