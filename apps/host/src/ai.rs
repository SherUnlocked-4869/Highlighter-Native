//! Providers are read only on settings edits and explicit AI actions.
//! No selected passage or conversation is included in persisted settings.
mod http;
pub mod image_translate;
mod inference;
use inference::LEVELS;
pub use inference::{Connection, Effort, ReasoningMode, Thinking, ThinkingOptions};
mod ocr;
pub(crate) use ocr::{CHARS as OCR_BATCH_UNITS, DESTINATION_CHANGED, ocr_destination, translate_ocr};
#[cfg(test)]
pub(crate) use ocr::sample_ocr_requests;
mod store;
mod stream;
pub mod todo;
mod toolbar_buttons;
pub mod transcript;
pub mod vision;
use platform_win::selection::Tool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::AtomicBool;
use store::AiPreference;
pub use stream::{Fragment, answer};
use url::{Host, Url};
use zeroize::Zeroize;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub protocol: String,
    #[serde(default)]
    pub preset_id: String,
    #[serde(default)]
    pub models_verified: bool,
    pub enabled: bool,
    #[serde(skip)]
    pub has_api_key: bool,
    #[serde(skip)]
    pub clear_key: bool,
    #[serde(default, skip_serializing_if = "Connection::empty")]
    pub connection: Connection,
    pub api_key: String,
    pub models: Vec<Model>,
    pub headers: BTreeMap<String, String>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "ModelCapabilities::empty")]
    pub capabilities: ModelCapabilities,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCapabilities {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reasoning: String,
    // The old catalog omitted false values. Distinguish an absent capability
    // from an explicit opt-out, including for known Index vision models.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
}

impl ModelCapabilities {
    pub fn image_input(&self, base: &str, id: &str) -> bool {
        self.vision
            .unwrap_or_else(|| image_translate::index_model(id) && image_translate::official(base))
    }

    fn empty(&self) -> bool {
        self == &Self::default()
    }
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub feature: String,
    pub provider_id: String,
    pub model: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettings {
    pub providers: Vec<Provider>,
    pub assignments: Vec<Assignment>,
}
const FEATURES: [&str; 6] = [
    "chat",
    "translation",
    "ocr-translate",
    "toolbar:translate",
    "toolbar:explain",
    todo::FEATURE,
];
impl Default for ModelSettings {
    fn default() -> Self {
        let model = "deepseek-v4-flash";
        Self {
            providers: vec![
                Provider {
                    id: "deepseek".into(),
                    name: "DeepSeek".into(),
                    base_url: "https://api.deepseek.com".into(),
                    protocol: "openai-chat".into(),
                    enabled: true,
                    models: vec![Model {
                        id: model.into(),
                        name: "DeepSeek V4 Flash".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                image_translate::official_provider(),
            ],
            assignments: FEATURES
                .into_iter()
                .map(|feature| Assignment {
                    feature: feature.into(),
                    provider_id: "deepseek".into(),
                    model: model.into(),
                })
                .collect(),
        }
    }
}

const AUTO_OUTPUT_TOKENS: u32 = 4096;

pub const SOURCE: [&str; 5] = ["自动识别", "中文", "日文", "英文", "韩文"];
pub const TARGET: [&str; 3] = ["中文", "日文", "英文"];
pub const LIMITS: [usize; 4] = [3, 5, 10, 20];
pub const DEFAULT_TRANSLATE_PROMPT: &str = "你是一个专业的翻译助手。请按照设置的语言方向翻译用户输入的文本，只输出翻译结果，不要添加任何额外说明或解释。";
pub const DEFAULT_EXPLAIN_PROMPT: &str = "你是一个知识渊博的解说专家。请对用户提供的文本进行深入分析和解读：\n\n### 核心要点\n先用一句话概括核心内容。\n\n### 详细解释\n对文本中的关键概念、术语、背景进行详细解释，帮助用户全面理解。如果涉及专业知识，请进行通俗易懂的说明。\n\n### 延伸知识\n补充相关的背景信息、实际应用场景或有趣的引申知识点。\n\n请使用中文回答，内容充实但不冗长，层次分明。";

pub const CUSTOM_LIMIT: usize = 12;
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAction {
    // A compact slot is used in the live toolbar. Assignments and result
    // windows instead use a permanent ID that survives edits and reordering.
    pub id: String,
    pub slot: u8,
    pub name: String,
    pub prompt: String,
    pub thinking: usize,
    pub enabled: bool,
    pub position: usize,
}
impl CustomAction {
    pub fn feature(&self) -> String {
        format!("custom:{}", self.id)
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Toolbar {
    pub custom: Vec<CustomAction>,
    pub image_button: Option<bool>,
    image_position: Option<usize>,
    pub todo_button: Option<bool>,
    todo_position: Option<usize>,
    pub source: usize,
    pub target: usize,
    pub translate: String,
    pub image_translate: String,
    pub explain: String,
    pub translation_thinking: usize,
    pub explanation_thinking: usize,
    pub follow_up: bool,
    pub limit: usize,
}
impl Default for Toolbar {
    fn default() -> Self {
        Self {
            custom: Vec::new(),
            image_button: None,
            image_position: None,
            todo_button: None,
            todo_position: None,
            source: 0,
            target: 0,
            translate: DEFAULT_TRANSLATE_PROMPT.into(),
            image_translate: image_translate::DEFAULT_PROMPT.into(),
            explain: DEFAULT_EXPLAIN_PROMPT.into(),
            translation_thinking: 0,
            explanation_thinking: 2,
            follow_up: true,
            limit: 2,
        }
    }
}
impl Toolbar {
    fn validate(&self) -> Result<(), String> {
        if self.source >= SOURCE.len()
            || self.target >= TARGET.len()
            || self.limit >= LIMITS.len()
            || self.translation_thinking >= LEVELS.len()
            || self.explanation_thinking >= LEVELS.len()
        {
            return Err("划词设置无效".into());
        }
        let mut slots = HashSet::new();
        let mut ids = HashSet::new();
        let mut positions = HashSet::new();
        for item in &self.custom {
            if item.slot as usize >= CUSTOM_LIMIT
                || !slots.insert(item.slot)
                || item.id.is_empty()
                || item.id.len() > 64
                || !item
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || !ids.insert(&item.id)
                || item.thinking >= LEVELS.len()
                || item.position >= 8 + self.custom.len()
                || !positions.insert(item.position)
            {
                return Err("自定义功能的顺序或编号无效".into());
            }
            if item.name.trim().is_empty()
                || item.name.encode_utf16().count() > 16
                || item.name.chars().any(char::is_control)
            {
                return Err("自定义功能名称不能为空，最多 16 个字符".into());
            }
            if item.prompt.trim().is_empty()
                || item.prompt.contains('\0')
                || item.prompt.encode_utf16().count() > 6000
            {
                return Err(format!("请为“{}”填写提示词，最多 6000 个字符", item.name));
            }
        }
        for text in [&self.translate, &self.explain, &self.image_translate] {
            if text.trim().is_empty() || text.contains('\0') || text.encode_utf16().count() > 6000 {
                return Err("提示词不能为空，最多 6000 个字符".into());
            }
        }
        Ok(())
    }
    pub fn action(&self, tool: Tool) -> Option<&CustomAction> {
        let slot = tool.slot()?;
        self.custom.iter().find(|a| a.slot == slot)
    }
    pub fn save(&self) -> Result<(), String> {
        self.validate()?;
        store::save(AiPreference::Toolbar, self)
    }
}
pub fn toolbar() -> Result<Toolbar, String> {
    let settings: Toolbar = store::load(AiPreference::Toolbar)?;
    settings.validate()?;
    Ok(settings)
}
/// Only labels and gaps travel to the toolbar, never prompts, keys or model IDs.
pub(crate) fn custom_buttons(
    layout: platform_win::selection::ToolbarSettings,
) -> Vec<(Tool, String, usize)> {
    toolbar()
        .map(|s| s.extra_buttons(layout))
        .unwrap_or_default()
}
pub fn local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain("localhost")) => true,
        _ => false,
    }
}
pub fn endpoint(base: &str) -> Result<Url, String> {
    let url = Url::parse(base.trim()).map_err(|_| "请填写完整的 API 地址")?;
    if base.len() > 2048
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
        || base.chars().any(char::is_control)
        || !(url.scheme() == "https" || url.scheme() == "http" && local(&url))
    {
        return Err("请填写不含凭据、参数或片段的 HTTPS 地址，仅本机允许 HTTP".into());
    }
    Ok(url)
}

pub fn valid_header(name: &str, value: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_|~-".contains(&b))
        && !matches!(
            lower.as_str(),
            "authorization"
                | "proxy-authorization"
                | "cookie"
                | "set-cookie"
                | "host"
                | "connection"
                | "content-length"
                | "transfer-encoding"
                | "content-type"
                | "accept-encoding"
                | "api-key"
                | "x-api-key"
                | "__proto__"
                | "constructor"
                | "prototype"
        )
        && !lower.split('-').any(|word| {
            matches!(
                word,
                "token" | "secret" | "credential" | "password" | "apikey"
            )
        })
        && !value.trim().is_empty()
        && value.chars().count() <= 256
        && value
            .chars()
            .all(|c| matches!(c,'\t'|' '..='~'|'\u{a0}'..='\u{ff}'))
}

// Keep unmasked keys out of the page's retained state and out of errors.
struct Secrets(ModelSettings);
impl Drop for Secrets {
    fn drop(&mut self) {
        for p in &mut self.0.providers {
            p.api_key.zeroize();
        }
    }
}
impl Secrets {
    fn load() -> Result<Self, String> {
        store::load(AiPreference::Providers).map(Self)
    }
    fn masked(mut self) -> ModelSettings {
        image_translate::resolve_default(&mut self.0);
        for p in &mut self.0.providers {
            p.clear_key = false;
            p.has_api_key = !p.api_key.is_empty();
            p.api_key.zeroize();
        }
        std::mem::take(&mut self.0)
    }
    fn merge(&self, provider: &mut Provider) -> Result<(), String> {
        let base = endpoint(&provider.base_url)?;
        provider.base_url = base.as_str().trim_end_matches('/').to_owned();
        provider.connection.validate()?;
        if provider.api_key.is_empty()
            && !provider.clear_key
            && let Some(old) = self
                .0
                .providers
                .iter()
                .find(|p| p.id == provider.id && !p.api_key.is_empty())
        {
            if endpoint(&old.base_url)?.as_str().trim_end_matches('/') != provider.base_url {
                return Err("API 地址已更改，请重新填写 API 密钥".into());
            }
            provider.api_key.clone_from(&old.api_key);
        }
        if provider.api_key.len() > 512 || !provider.api_key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("API 密钥包含无效字符或超出长度".into());
        }
        if !matches!(
            provider.protocol.as_str(),
            "openai-chat" | "openai-responses"
        ) {
            return Err("请选择可用的 API 协议".into());
        }
        let mut headers = HashSet::new();
        if provider.headers.len() > 10
            || provider
                .headers
                .iter()
                .any(|(k, v)| !valid_header(k, v) || !headers.insert(k.to_ascii_lowercase()))
        {
            return Err("请检查自定义请求头，最多 10 项，不能包含凭据或重复名称".into());
        }
        Ok(())
    }
}
pub fn models() -> Result<ModelSettings, String> {
    Secrets::load().map(Secrets::masked)
}
pub fn save_models(value: &ModelSettings) -> Result<ModelSettings, String> {
    if value.providers.len() > 20 {
        return Err("最多添加 20 个供应商".into());
    }
    let old = Secrets::load()?;
    let mut next = Secrets(value.clone());
    let mut ids = HashSet::new();
    for p in &mut next.0.providers {
        if p.id.is_empty()
            || p.id.len() > 64
            || !p
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !ids.insert(p.id.clone())
            || p.name.trim().is_empty()
            || p.name.chars().count() > 100
        {
            return Err("供应商名称或标识无效，标识不能重复".into());
        }
        old.merge(p)?;
        for model in &p.models {
            model.capabilities.validate()?;
        }
        let mut models = HashSet::new();
        if p.models.len() > 100
            || p.models.iter().any(|v| {
                v.id.trim().is_empty()
                    || v.id.chars().count() > 256
                    || v.id.chars().any(char::is_control)
                    || v.name.chars().count() > 256
                    || !models.insert(&v.id)
            })
        {
            return Err("请检查模型 ID 和名称，每个供应商最多 100 个模型且 ID 不能重复".into());
        }
    }
    if next
        .0
        .assignments
        .iter()
        .any(|a| a.feature.starts_with("custom:"))
    {
        let custom: HashSet<_> = toolbar()?
            .custom
            .iter()
            .map(CustomAction::feature)
            .collect();
        next.0
            .assignments
            .retain(|a| !a.feature.starts_with("custom:") || custom.contains(&a.feature));
    }
    let mut seen = HashSet::new();
    for item in &next.0.assignments {
        if item.feature == image_translate::FEATURE {
            if !seen.insert(&item.feature)
                || !image_translate::valid_choice(&next.0.providers, item)
            {
                return Err(image_translate::NO_MODEL.into());
            }
            continue;
        }
        if (!FEATURES.contains(&item.feature.as_str()) && !item.feature.starts_with("custom:"))
            || !seen.insert(&item.feature)
            || !(item.provider_id.is_empty() && item.model.is_empty()
                || next.0.providers.iter().any(|p| {
                    p.id == item.provider_id && p.models.iter().any(|m| m.id == item.model)
                }))
        {
            return Err("请检查功能模型分配，所选模型不存在或功能重复".into());
        }
    }
    image_translate::clear_changed_consent(&old.0, &next.0)?;
    store::save(AiPreference::Providers, &next.0)?;
    Ok(next.masked())
}

fn provider_request(
    p: &Provider,
    payload: impl Fn(bool) -> Option<Value>,
) -> Result<Value, String> {
    let mut input = Secrets(ModelSettings {
        providers: vec![p.clone()],
        assignments: vec![],
    });
    let provider = &mut input.0.providers[0];
    Secrets::load()?.merge(provider)?;
    let mut data = Vec::new();
    http::request(provider, &AtomicBool::new(false), payload, |part| {
        data.extend_from_slice(part);
        Ok(false)
    })?;
    let response: Value =
        serde_json::from_slice(&data).map_err(|_| "供应商未返回有效 JSON，请检查地址和协议")?;
    if !response["error"].is_null() {
        return Err("供应商拒绝了请求，请检查协议和密钥".into());
    }
    Ok(response)
}

pub fn fetch_models(p: &Provider) -> Result<Vec<Model>, String> {
    let raw = provider_request(p, |_| None)?;
    let rows = raw["data"]
        .as_array()
        .or_else(|| raw["models"].as_array())
        .or_else(|| raw.as_array())
        .ok_or("该供应商未返回模型列表，请手动填写模型 ID")?;
    let mut seen = HashSet::new();
    let list = rows
        .iter()
        .filter_map(|entry| {
            let id = entry["id"].as_str().or_else(|| entry.as_str())?.trim();
            if id.is_empty()
                || id.chars().count() > 256
                || id.chars().any(char::is_control)
                || !seen.insert(id)
            {
                return None;
            }
            let name = entry["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or(id);
            Some(Model {
                id: id.into(),
                name: name.chars().filter(|c| !c.is_control()).take(256).collect(),
                ..Default::default()
            })
        })
        .take(2000)
        .collect();
    Ok(list)
}

pub fn connect(p: &Provider) -> Result<(), String> {
    let model = p.models.first().ok_or("请先获取或手动添加模型")?;
    let answer = provider_request(p, |responses| {
        let mut body = if responses {
            json!({"model":model.id,"input":"Reply OK."})
        } else {
            json!({"model":model.id,"messages":[{"role":"user","content":"Reply OK."}]})
        };
        model.configure(p, &mut body, responses, None, Some(64), true);
        Some(body)
    })?;
    if answer["choices"][0].is_object()
        || answer["output"][0].is_object()
        || answer["output_text"].is_string()
    {
        Ok(())
    } else {
        Err("供应商未返回可识别的模型响应".into())
    }
}

/// Bind the result window to one route. A settings change must not forward
/// the previous conversation to another provider. Never retain the key.
pub struct Conversation {
    pub tool: Tool,
    pub label: String,
    feature: String,
    pub disabled: Option<&'static str>,
    pub limit: usize,
    provider_id: String,
    address: String,
    request_path: String,
    model: String,
    protocol: String,
}
impl Conversation {
    #[cfg(feature = "ui-test-fixtures")]
    pub fn synthetic(label: String) -> Self {
        Self {
            tool: Tool::Custom0,
            label,
            feature: String::new(),
            disabled: None,
            limit: 4,
            provider_id: String::new(),
            address: String::new(),
            request_path: String::new(),
            model: String::new(),
            protocol: String::new(),
        }
    }

    pub fn destination_label(&self) -> String {
        format!("{} · {}{}", self.model, self.address.trim_end_matches('/'), self.request_path)
    }
}
fn configured(tool: Tool) -> Option<Conversation> {
    let settings = toolbar().ok();
    let (feature, label) = match tool {
        Tool::Translate => ("toolbar:translate".to_owned(), tool.label().to_owned()),
        Tool::Explain => ("toolbar:explain".to_owned(), tool.label().to_owned()),
        _ => {
            let item = settings.as_ref()?.action(tool).filter(|v| v.enabled)?;
            (item.feature(), item.name.clone())
        }
    };
    if let Ok(value) = models()
        && let Some((p, m)) = value.selected(&feature)
        && p.enabled
        && (tool == Tool::Translate || !m.translation_only())
        && let Ok(url) = endpoint(&p.base_url)
        && (p.has_api_key || local(&url))
    {
        let disabled = if !settings.as_ref().is_some_and(|v| v.follow_up) {
            Some("划词追问已在设置中关闭")
        } else if m.translation_only() {
            Some("当前模型仅支持翻译，无法追问。请在「模型」设置中为划词功能选择一个支持对话的模型")
        } else {
            None
        };
        return Some(Conversation {
            tool,
            label,
            feature,
            disabled,
            limit: settings.map_or(0, |v| LIMITS[v.limit]),
            provider_id: p.id.clone(),
            address: p.base_url.clone(),
            request_path: p.connection.request_path.clone(),
            protocol: p.protocol.clone(),
            model: m.id.clone(),
        });
    }
    None
}

pub fn conversation(tool: Tool) -> Option<Conversation> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if let Some(route) = configured(tool) {
        return Some(route);
    }
    unsafe {
        let host = FindWindowW(platform_win::HOST, std::ptr::null());
        if !host.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(host, &mut pid);
            AllowSetForegroundWindow(pid);
            PostMessageW(host, platform_win::REOPEN, crate::home::OPEN_MODELS, 0);
        }
    }
    None
}

impl ModelSettings {
    pub fn thinking_options(&self, feature: &str) -> Option<(&str, ThinkingOptions)> {
        let (provider, model) = self.selected(feature)?;
        (provider.enabled && model.supports(feature)).then(|| {
            (
                model.name.as_str(),
                model
                    .capabilities
                    .thinking_options(&provider.base_url, &model.id),
            )
        })
    }

    // No separate vision route. A disabled or text-only chat assignment is
    // a deliberate choice, not permission to send an image to another model.
    fn vision_model(&self) -> Option<(&Provider, &Model)> {
        // Only pre-assignment configurations may use the legacy translation
        // route. A cleared or stale explicit destination must stay unavailable.
        let key = if self.assignments.iter().any(|a| a.feature == "chat") {
            "chat"
        } else {
            "translation"
        };
        let (provider, model) = self.selected(key)?;
        (provider.enabled
            && !provider.base_url.trim().is_empty()
            && model.supports("chat")
            && model.capabilities.vision == Some(true))
        .then_some((provider, model))
    }

    fn selected(&self, feature: &str) -> Option<(&Provider, &Model)> {
        let item = self
            .assignments
            .iter()
            .find(|item| item.feature == feature)
            .or_else(|| {
                if feature == todo::FEATURE || feature.starts_with("custom:") {
                    self.assignments
                        .iter()
                        .find(|a| a.feature == "toolbar:explain")
                } else {
                    None
                }
            })?;
        let provider = self.providers.iter().find(|p| p.id == item.provider_id)?;
        let model = provider.models.iter().find(|m| m.id == item.model)?;
        Some((provider, model))
    }
}
impl Model {
    pub fn supports(&self, feature: &str) -> bool {
        if feature == todo::FEATURE {
            return !self.translation_only()
                && (self.supports("chat") || self.supports("toolbar:explain"));
        }
        let task = match feature {
            "translation" | "ocr-translate" | "toolbar:translate" => "translation",
            "toolbar:explain" => "explain",
            name if name.starts_with("custom:") => "explain",
            _ => "chat",
        };
        let tasks = &self.capabilities.tasks;
        if tasks
            .iter()
            .any(|t| matches!(t.as_str(), "chat" | "translation" | "explain"))
        {
            tasks.iter().any(|t| t == task)
        } else {
            task == "translation" || !self.translation_only()
        }
    }

    pub fn translation_only(&self) -> bool {
        let identity = format!("{} {}", self.id, self.name).to_ascii_lowercase();
        ["hunyuan-mt", "hy-mt", "qwen-mt", "mt-7b"]
            .into_iter()
            .any(|name| identity.contains(name))
    }
}

#[test]
fn explicit_empty_routes_block_legacy_fallbacks() {
    let mut cfg = ModelSettings::default();
    cfg.providers[0].models[0].capabilities.vision = Some(true);
    cfg.assignments.retain(|a| a.feature != "chat");
    assert!(cfg.vision_model().is_some());
    assert!(cfg.selected("custom:example").is_some());
    for key in ["chat", "custom:example"] {
        cfg.assignments.push(Assignment { feature: key.into(), ..Default::default() });
    }
    assert!(cfg.vision_model().is_none());
    assert!(cfg.selected("custom:example").is_none());
    cfg.assignments.last_mut().unwrap().provider_id = "no-longer-configured".into();
    assert!(cfg.selected("custom:example").is_none());
}
