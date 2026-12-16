//! Explicit main-window actions. Keep conversations in the window and never
//! include translation drafts or clipboard history in an unrelated request.
use super::{Secrets, defaults, endpoint, local, stream};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

fn input(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("请输入文字".into());
    }
    if text.encode_utf16().nth(24000).is_some() {
        return Err("单次输入最多 24000 个字符".into());
    }
    Ok(text)
}

fn submit(
    feature: &str,
    messages: impl FnOnce(bool) -> Vec<Value>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let config = defaults()?;
    let saved = Secrets::load()?;
    let missing = if feature == "chat" {
        "请在「AI 与模型 → 功能模型」配置 AI 对话模型"
    } else {
        "请在「AI 与模型 → 功能模型」配置翻译模型"
    };
    let (provider, model) = saved.0.selected(feature).ok_or(missing)?;
    let mt = model.translation_only();
    if !provider.enabled || !model.supports(feature) || (mt && feature != "translation") {
        return Err(missing.into());
    }
    if provider.api_key.trim().is_empty() && !local(&endpoint(&provider.base_url)?) {
        return Err("请在「AI 与模型」填写服务商的 API 密钥".into());
    }
    let messages = messages(mt);
    stream::complete(
        provider,
        cancel,
        |responses| {
            let mut body = stream::payload(provider, &model.id, &messages, responses, 0);
            if responses {
                body["max_output_tokens"] = json!(config.max_tokens);
            } else {
                body["max_tokens"] = json!(config.max_tokens);
                body["temperature"] = json!(if feature == "translation" {
                    0.2
                } else {
                    config.temperature
                });
            }
            body
        },
        |_| {},
    )
}

pub fn chat(
    turns: &[(String, String)],
    question: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let question = input(question)?;
    submit(
        "chat",
        |_| {
            let mut remaining = 64000usize;
            let mut start = turns.len();
            for (q, a) in turns.iter().rev().take(20) {
                let Some(left) =
                    remaining.checked_sub(q.encode_utf16().count() + a.encode_utf16().count())
                else {
                    break;
                };
                remaining = left;
                start -= 1;
            }
            let mut messages = Vec::with_capacity((turns.len() - start) * 2 + 1);
            for (q, a) in &turns[start..] {
                messages.push(json!({"role":"user","content":q}));
                messages.push(json!({"role":"assistant","content":a}));
            }
            messages.push(json!({"role":"user","content":question}));
            messages
        },
        cancel,
    )
}

fn code(name: &str) -> Result<&'static str, String> {
    match name {
        "中文" => Ok("zh"),
        "英文" => Ok("en"),
        "日文" => Ok("ja"),
        "韩文" => Ok("ko"),
        "繁体中文" => Ok("zh-Hant"),
        _ => Err("请选择翻译语言".into()),
    }
}

pub fn translate(
    text: &str,
    source: &str,
    target: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let text = input(text)?;
    let (from, source) = match source {
        "auto" | "自动检测" => (stream::source_code(text), "自动检测"),
        name => (code(name)?, name),
    };
    let to = code(target)?;
    submit(
        "translation",
        |mt| {
            if mt {
                return vec![json!({"role":"user","content":format!(
                    "Translate the given text from {from} to {to}.\nReturn only the translated text, with no extra commentary.\n\nText:\n{text}"
                )})];
            }
            vec![
                json!({"role":"system","content":format!(
                    "你是专业翻译引擎。源语言：{source}；目标语言：{target}。只输出译文，保持段落、列表和表格结构，不添加解释。"
                )}),
                json!({"role":"user","content":text}),
            ]
        },
        cancel,
    )
}
