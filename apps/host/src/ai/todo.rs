//! Explicit, one-shot text extraction. Do not reuse selection history,
//! task storage, OCR images, file references, or any custom system prompt.
use super::{Model, ModelSettings, Provider, Secrets, endpoint, inference, local, stream};
use crate::todo::{
    Task, TimeEvidence, day, format_time, now, outage_drafts, parse_time, validate_drafts,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

pub use super::vision::Destination;

pub const FEATURE: &str = "todo:analyze";
const PROMPT: &str = include_str!("todo_prompt.txt");
const UNAVAILABLE: &str = "请在「模型 → 功能模型」为待办分析选择可用的文本模型。";
const DISABLED: &str = "待办分析的供应商已停用，请在「模型」中启用或改选其他供应商。";
const ADDRESS: &str = "待办分析的 API 地址无效，请在「模型」中检查供应商地址。";
const MISSING_KEY: &str = "请在「模型」中为待办分析的供应商填写 API 密钥。";
const CHANGED: &str = "待办分析模型已变更，请核对新模型后再分析。";
const INVALID: &str = "AI 返回的待办格式不完整，请重新分析或手动整理。";
const EMPTY: &str = "AI 未提取到待办。可补充要做的事和时间，或手动整理。";

fn route<'a>(
    settings: &'a ModelSettings,
    expected: Option<&Destination>,
) -> Result<(&'a Provider, &'a Model), &'static str> {
    let (p, m) = settings.selected(FEATURE).ok_or(UNAVAILABLE)?;
    if !p.enabled {
        return Err(DISABLED);
    }
    if !m.supports(FEATURE) {
        return Err(UNAVAILABLE);
    }
    let url = endpoint(&p.base_url).map_err(|_| ADDRESS)?;
    if p.api_key.is_empty() && !local(&url) {
        return Err(MISSING_KEY);
    }
    if expected.is_some_and(|e| *e != Destination::new(p, m)) {
        return Err(CHANGED);
    }
    Ok((p, m))
}

fn settings() -> Result<Secrets, String> {
    if !crate::settings::enabled(crate::settings::AI) {
        return Err("请在「设置 → 模型与翻译」启用 AI".into());
    }
    Secrets::load()
}

pub fn destination() -> Result<Destination, String> {
    let saved = settings()?;
    let (p, m) = route(&saved.0, None)?;
    Ok(Destination::new(p, m))
}

fn messages(text: &str, at: i64, model: &Model) -> Result<[Value; 2], String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 32_768 || text.contains('\0') {
        return Err("请输入 1 至 32,768 字的待办内容。".into());
    }
    let weekday = ["四", "五", "六", "日", "一", "二", "三"][day(at).rem_euclid(7) as usize];
    let data = json!({"local_time":format_time(at),"weekday":format!("星期{weekday}"),"text":text})
        .to_string();
    if inference::tokens(PROMPT) + inference::tokens(&data) + 8 > model.budget(None) {
        return Err("超出模型上下文，请缩短原文或调大上下文".into());
    }
    Ok([
        json!({"role":"system","content":PROMPT}),
        json!({"role":"user","content":data}),
    ])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    tasks: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: u64,
    title: String,
    notes: String,
    // Older model replies have no availability field.
    start: Option<String>,
    // Required property. A literal null is different from a missing key.
    due: Value,
    depends_on: Vec<u64>,
}

struct Decoded {
    rows: Vec<Task>,
    // True means availability, false means deadline. Capture this before
    // local calendar defaults turn a date into 00:00 or 23:59.
    dates: HashSet<(u64, bool)>,
}

fn decode(text: &str) -> Result<Decoded, String> {
    let text = text.trim().trim_start_matches('\u{feff}').trim();
    let raw = if let Some(fence) = text.strip_prefix("```") {
        let (language, rest) = fence.split_once('\n').ok_or(INVALID)?;
        if !language.trim().is_empty() && !language.trim().eq_ignore_ascii_case("json") {
            return Err(INVALID.into());
        }
        rest.trim_end().strip_suffix("```").ok_or(INVALID)?.trim()
    } else {
        text
    };
    let plan: Plan = serde_json::from_str(raw).map_err(|_| INVALID)?;
    if plan.tasks.len() > 500 {
        return Err("每次最多创建 500 项，请分批保存。".into());
    }
    let mut rows = Vec::with_capacity(plan.tasks.len());
    let mut dates = HashSet::new();
    for item in plan.tasks {
        for (start, raw) in [(true, item.start.as_deref()), (false, item.due.as_str())] {
            if raw.is_some_and(|s| s.trim().len() == 10) {
                dates.insert((item.id, start));
            }
        }
        let start = match item.start {
            None => None,
            Some(value) if value.trim().is_empty() => return Err(INVALID.into()),
            Some(value) => parse_time(&value, false)
                .map_err(|_| "AI 返回了无效可做时间，请重新分析或手动整理。")?,
        };
        let due = match item.due {
            Value::Null => None,
            Value::String(value) if !value.trim().is_empty() => parse_time(&value, true)
                .map_err(|_| "AI 返回了无效截止日期，请重新分析或手动整理。")?,
            _ => return Err(INVALID.into()),
        };
        rows.push(Task {
            id: item.id,
            title: item.title.trim().to_owned(),
            notes: item.notes.trim().to_owned(),
            start,
            due,
            deps: item.depends_on,
            ..Task::default()
        });
    }
    if !rows.is_empty() {
        validate_drafts(&rows)?;
    }
    Ok(Decoded { rows, dates })
}

/// Keep locally inferred work distinct from a model's answer all the way to
/// the preview. An error, refusal or malformed graph never triggers a retry.
#[derive(Debug)]
pub struct Extraction {
    pub rows: Vec<Task>,
    pub local: bool,
    pub times: TimeEvidence,
}

impl Extraction {
    /// Use exactly the checked text and local minute of the original request,
    /// even if the response arrives across midnight.
    pub fn from_reply(output: &str, text: &str, at: i64) -> Result<Self, String> {
        let Decoded { mut rows, dates } = decode(output)?;
        let local = rows.is_empty();
        if local {
            rows = outage_drafts(text, at).ok_or(EMPTY)?;
            validate_drafts(&rows)?;
        }
        let times = TimeEvidence::new(text, at, &rows, &dates);
        Ok(Self { rows, local, times })
    }
}

pub fn analyze(
    text: &str,
    expected: &Destination,
    cancel: &AtomicBool,
) -> Result<Extraction, String> {
    let saved = settings()?;
    let (provider, model) = route(&saved.0, Some(expected))?;
    complete(provider, model, text, now(), cancel)
}

fn complete(
    provider: &Provider,
    model: &Model,
    text: &str,
    at: i64,
    cancel: &AtomicBool,
) -> Result<Extraction, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("已停止生成".into());
    }
    let input = messages(text, at, model)?;
    let output = stream::response(
        provider,
        cancel,
        |responses| {
            let mut body = stream::payload(provider, model, &input, responses, 0, false);
            if let Some(t) = body.get_mut("temperature") {
                *t = json!(0.1);
            }
            body
        },
        |_| {},
    )?;
    Extraction::from_reply(&output, text, at)
}

#[cfg(test)]
mod tests;
