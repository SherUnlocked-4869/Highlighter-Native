use super::*;

pub(super) const GROUPS: [&str; 7] = [
    "全部",
    "国内厂商",
    "海外厂商",
    "聚合平台",
    "Coding Plan",
    "本地模型",
    "自定义",
];
pub(super) const SINGAPORE: &str = "https://dashscope-intl.aliyuncs.com/compatible-mode/v1";
pub(super) struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub group: usize,
    pub url: &'static str,
    pub site: &'static str,
    pub key: &'static str,
    pub aliases: &'static str,
    pub models: &'static [(&'static str, &'static str)],
}
macro_rules! preset {
    ($id:literal,$name:literal,$group:literal,$url:expr,$site:expr,$key:literal,$aliases:literal,$models:expr) => {
        Preset {
            id: $id,
            name: $name,
            group: $group,
            url: $url,
            site: $site,
            key: $key,
            aliases: $aliases,
            models: $models,
        }
    };
}
pub(super) const ALL: &[Preset] = &[
    preset!(
        "deepseek",
        "DeepSeek",
        1,
        "https://api.deepseek.com",
        "https://api-docs.deepseek.com/zh-cn/",
        "https://platform.deepseek.com/api_keys",
        "深度求索",
        &[
            ("deepseek-v4-flash", "DeepSeek V4 Flash"),
            ("deepseek-v4-pro", "DeepSeek V4 Pro")
        ]
    ),
    preset!(
        "qwen",
        "阿里云百炼",
        1,
        "https://dashscope.aliyuncs.com/compatible-mode/v1",
        "https://help.aliyun.com/zh/model-studio/",
        "https://bailian.console.aliyun.com/",
        "通义千问 阿里百炼",
        &[
            ("qwen-plus", "Qwen Plus"),
            ("qwen-vl-max", "Qwen VL Max"),
            ("qwen-mt-turbo", "Qwen MT Turbo")
        ]
    ),
    preset!(
        "glm",
        "智谱 GLM",
        1,
        "https://open.bigmodel.cn/api/paas/v4",
        "https://docs.bigmodel.cn/",
        "https://open.bigmodel.cn/usercenter/proj-mgmt/apikeys",
        "智谱清言",
        &[
            ("glm-5.3", "GLM 5.3"),
            ("glm-5.3-flash", "GLM 5.3 Flash"),
            ("glm-4.6v", "GLM 4.6V")
        ]
    ),
    preset!(
        "kimi",
        "Kimi",
        1,
        "https://api.moonshot.cn/v1",
        "https://platform.kimi.com/docs/get-api-key",
        "https://platform.kimi.com/",
        "月之暗面 moonshot",
        &[
            ("kimi-k2.6", "Kimi K2.6"),
            ("moonshot-v1-32k", "Moonshot 32K")
        ]
    ),
    preset!(
        "minimax",
        "MiniMax",
        1,
        "https://api.minimax.cn/v1",
        "https://platform.minimax.cn/docs/",
        "https://platform.minimax.cn/",
        "",
        &[
            ("MiniMax-M3", "MiniMax M3"),
            ("MiniMax-M2.7", "MiniMax M2.7")
        ]
    ),
    preset!(
        "ark",
        "火山方舟",
        1,
        "https://ark.cn-beijing.volces.com/api/v3",
        "https://docs.volcengine.com/docs/ark/compatible-with-openai-sdk?lang=zh",
        "https://console.volcengine.com/ark/",
        "豆包 doubao",
        &[]
    ),
    preset!(
        "hunyuan",
        "腾讯混元",
        1,
        "https://api.hunyuan.cloud.tencent.com/v1",
        "https://cloud.tencent.com/document/product/1729/111007",
        "https://console.cloud.tencent.com/hunyuan/",
        "",
        &[("hunyuan-turbos-latest", "Hunyuan TurboS")]
    ),
    preset!(
        "mimo",
        "小米 MiMo",
        1,
        "https://api.xiaomimimo.com/v1",
        "https://platform.xiaomimimo.com/docs",
        "https://platform.xiaomimimo.com/",
        "",
        &[
            ("mimo-v2.5", "MiMo V2.5"),
            ("mimo-v2.5-pro", "MiMo V2.5 Pro")
        ]
    ),
    preset!(
        "baidu",
        "百度千帆",
        1,
        "https://qianfan.baidubce.com/v2",
        "https://cloud.baidu.com/doc/qianfan-api/",
        "https://console.bce.baidu.com/qianfan/",
        "文心 ernie",
        &[("ernie-4.5-turbo-32k", "ERNIE 4.5 Turbo")]
    ),
    preset!(
        "openai",
        "OpenAI",
        2,
        "https://api.openai.com/v1",
        "https://platform.openai.com/docs/",
        "https://platform.openai.com/api-keys",
        "GPT",
        &[
            ("gpt-4.1", "GPT-4.1"),
            ("gpt-5", "GPT-5"),
            ("o3", "o3"),
            ("gpt-4o-mini", "GPT-4o mini")
        ]
    ),
    preset!(
        "gemini",
        "Google Gemini",
        2,
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "https://ai.google.dev/gemini-api/docs/openai?hl=zh-cn",
        "https://aistudio.google.com/apikey",
        "谷歌",
        &[
            ("gemini-2.5-flash", "Gemini 2.5 Flash"),
            ("gemini-2.5-pro", "Gemini 2.5 Pro")
        ]
    ),
    preset!(
        "xai",
        "xAI",
        2,
        "https://api.x.ai/v1",
        "https://docs.x.ai/",
        "https://console.x.ai/",
        "Grok",
        &[("grok-4", "Grok 4")]
    ),
    preset!(
        "mistral",
        "Mistral",
        2,
        "https://api.mistral.ai/v1",
        "https://docs.mistral.ai/",
        "https://console.mistral.ai/",
        "",
        &[("mistral-large-latest", "Mistral Large")]
    ),
    preset!(
        "openrouter",
        "OpenRouter",
        3,
        "https://openrouter.ai/api/v1",
        "https://openrouter.ai/docs",
        "https://openrouter.ai/settings/keys",
        "",
        &[
            ("openai/gpt-4.1", "GPT-4.1"),
            ("google/gemini-2.5-flash", "Gemini Flash")
        ]
    ),
    preset!(
        "siliconflow",
        "硅基流动",
        3,
        "https://api.siliconflow.cn/v1",
        "https://docs.siliconflow.cn/",
        "https://cloud.siliconflow.cn/account/ak",
        "",
        &[
            ("Qwen/Qwen3-32B", "Qwen3 32B"),
            ("deepseek-ai/DeepSeek-R1", "DeepSeek R1"),
            ("deepseek-ai/DeepSeek-V3.2", "DeepSeek V3.2")
        ]
    ),
    preset!(
        "modelscope",
        "魔搭 ModelScope",
        3,
        "https://api-inference.modelscope.cn/v1",
        "https://modelscope.cn/docs/",
        "https://modelscope.cn/my/overview",
        "",
        &[("Qwen/Qwen3-8B", "Qwen3 8B")]
    ),
    preset!(
        "opencode-go",
        "Open Code Go",
        4,
        plans::PRESETS[0].url,
        plans::PRESETS[0].docs,
        "https://opencode.ai/zen",
        "",
        plans::PRESETS[0].fallback
    ),
    preset!(
        "glm-coding-plan",
        "GLM Coding Plan",
        4,
        plans::PRESETS[1].url,
        plans::PRESETS[1].docs,
        "https://open.bigmodel.cn/usercenter/proj-mgmt/apikeys",
        "智谱",
        plans::PRESETS[1].fallback
    ),
    preset!(
        "minimax-coding-plan",
        "MiniMax Coding Plan",
        4,
        plans::PRESETS[2].url,
        plans::PRESETS[2].docs,
        "https://platform.minimax.cn/",
        "",
        plans::PRESETS[2].fallback
    ),
    preset!(
        "ollama",
        "Ollama",
        5,
        "http://127.0.0.1:11434/v1",
        "https://docs.ollama.com/api/openai-compatibility",
        "",
        "",
        &[]
    ),
    preset!(
        "lmstudio",
        "LM Studio",
        5,
        "http://127.0.0.1:1234/v1",
        "https://lmstudio.ai/docs",
        "",
        "",
        &[]
    ),
    preset!(
        "custom",
        "自定义兼容接口",
        6,
        "",
        "",
        "",
        "中转 OpenAI compatible",
        &[]
    ),
];
pub(super) fn find(p: &Provider) -> Option<&'static Preset> {
    ALL.iter().find(|x| x.id == p.preset_id).or_else(|| {
        ALL.iter()
            .find(|x| !x.url.is_empty() && x.url == p.base_url.trim_end_matches('/'))
    })
}
pub(super) fn recommended(url: &str, id: &str) -> ai::ModelCapabilities {
    let lower = id.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    let context = match name {
        "deepseek-v4-flash" | "deepseek-v4-pro" | "qwen-plus" => Some(1_000_000),
        "gpt-4.1" | "gemini-2.5-flash" | "gemini-2.5-pro" => Some(1_048_576),
        "gpt-4o-mini" => Some(128_000),
        "moonshot-v1-32k" | "ernie-4.5-turbo-32k" => Some(32_768),
        _ => None,
    };
    let vision = matches!(
        name,
        "qwen-vl-max"
            | "glm-4.6v"
            | "gpt-4.1"
            | "gpt-4o-mini"
            | "gpt-5"
            | "o3"
            | "gemini-2.5-flash"
            | "gemini-2.5-pro"
    ) || name.contains("-vl-");
    let supported = ai::reasoning_mode(url, id).fixed()
        || name.starts_with("deepseek-v4")
        || name.starts_with("gemini-2.5")
        || name.starts_with("qwen3")
        || matches!(
            name,
            "qwen-plus" | "kimi-k2.6" | "mimo-v2.5" | "mimo-v2.5-pro" | "deepseek-v3.2"
        );
    let thinking = supported.then(|| ai::Thinking {
        supported: true,
        enabled: true,
        ..Default::default()
    });
    ai::ModelCapabilities {
        vision,
        context,
        thinking,
        ..Default::default()
    }
}
impl Preset {
    pub fn models(&self) -> impl Iterator<Item = Model> + '_ {
        self.models.iter().map(|&(id, name)| Model {
            id: id.into(),
            name: name.into(),
            capabilities: recommended(self.url, id),
        })
    }
    pub fn matches(&self, query: &str) -> bool {
        [
            self.id,
            self.name,
            self.aliases,
            self.url,
            GROUPS[self.group],
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(query))
            || self.models.iter().any(|(id, name)| {
                id.to_lowercase().contains(query) || name.to_lowercase().contains(query)
            })
    }
}
pub(super) fn badge(name: &str) -> Div {
    let color = match name.as_bytes().first().copied().unwrap_or_default() % 5 {
        0 => 0x1769bc,
        1 => 0x7651c8,
        2 => 0x137958,
        3 => 0x97591c,
        _ => 0x285a9c,
    };
    div()
        .flex_none()
        .size(px(27.))
        .rounded_md()
        .bg(rgb(0xe7f0ff))
        .text_color(rgb(color))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(name.chars().next().unwrap_or('+').to_string())
}
