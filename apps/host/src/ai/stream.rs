use super::*;
use platform_win::selection::Tool;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

pub(super) fn source_code(text: &str) -> &'static str {
    if text.chars().any(|c| {
        matches!(c, '\u{3040}'..='\u{30ff}')
            || "々気駅円図楽売読発変経続広転芸県黒験権観関戦単価帰済歩".contains(c)
    }) {
        "ja"
    } else if text.chars().any(|c| matches!(c, '\u{ac00}'..='\u{d7af}')) {
        "ko"
    } else if text.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}')) {
        "zh"
    } else if text.is_ascii() {
        "en"
    } else {
        "auto"
    }
}

fn messages(
    settings: &Toolbar,
    tool: Tool,
    original: &str,
    turns: &[(String, String)],
    question: Option<&str>,
    mt: bool,
    model: &Model,
) -> Result<Vec<Value>, String> {
    let translation = tool == Tool::Translate;
    let custom = settings.action(tool);
    let source = SOURCE[settings.source];
    let detected = source_code(original);
    let target = if settings.source == 0 && settings.target == 0 && detected == "zh" {
        "英文"
    } else {
        TARGET[settings.target]
    };
    if mt {
        if !translation || question.is_some() {
            return Err("该模型仅支持翻译，请在功能模型中选择支持对话的模型".into());
        }
        let from = [detected, "zh", "ja", "en", "ko"][settings.source];
        let to = match target {
            "英文" => "en",
            "日文" => "ja",
            _ => "zh",
        };
        let content = format!(
            "Translate the given text from {from} to {to}.\nReturn only the translated text, with no extra commentary.\n\nText:\n{original}"
        );
        if inference::tokens(&content) + 4 > model.budget(None) {
            return Err("超出模型上下文，请缩短原文或调大上下文".into());
        }
        return Ok(vec![json!({"role":"user","content":content})]);
    }
    let system = if question.is_some() {
        if !settings.follow_up || turns.len() > LIMITS[settings.limit] {
            return Err("追问已关闭或已达到轮数上限".into());
        }
        let task = if translation {
            format!("划词翻译（{source} → {target}）")
        } else {
            custom.map_or_else(
                || "划词解释".to_owned(),
                |a| {
                    format!(
                        "自定义指令「{}」\n\n【原始任务的指令】\n{}",
                        a.name, a.prompt
                    )
                },
            )
        };
        format!(
            "你正在「划词助手」的结果窗口中继续对话。\n用户此前划选了一段文本并执行了「{}」操作，你已回答（见上文助手消息）。\n现在请直接回答用户的追问，可以引用原文或此前的回答，不要重复输出此前的完整回答。\n使用与用户提问相同的语言回答。\n\n【原始任务】{task}",
            custom.map_or_else(|| tool.label(), |a| a.name.as_str())
        )
    } else if translation {
        let mut prompt = format!(
            "你是专业翻译引擎。源语言为{source}，目标语言为{target}。只输出译文，保持段落、列表和表格结构，不添加解释。"
        );
        if settings.translate != DEFAULT_TRANSLATE_PROMPT {
            prompt.push_str("\n\n");
            prompt.push_str(settings.translate.trim());
        }
        prompt
    } else {
        custom.map_or_else(|| settings.explain.clone(), |a| a.prompt.clone())
    };
    let mut remaining_tokens = model.budget(None);
    let required = inference::tokens(&system)
        + inference::tokens(question.unwrap_or(original))
        + 8
        + turns
            .first()
            .map_or(0, |(q, a)| inference::tokens(q) + inference::tokens(a) + 8);
    remaining_tokens = remaining_tokens
        .checked_sub(required)
        .ok_or("超出模型上下文，请缩短原文或调大上下文")?;
    let mut messages = vec![json!({"role":"system","content":system})];
    // Keep the first pair and most recent complete pairs within the
    // original 24,000 UTF-16 unit history budget.
    let units = |s: &str| s.encode_utf16().count();
    let mut start = turns.len();
    if let Some((text, first)) = turns.first() {
        let mut remaining = 24000usize.saturating_sub(
            units(&system) + units(text) + units(first) + units(question.unwrap_or("")),
        );
        while start > 1 {
            let (q, a) = &turns[start - 1];
            let Some(left) = remaining.checked_sub(units(q) + units(a)) else {
                break;
            };
            let Some(left_tokens) =
                remaining_tokens.checked_sub(inference::tokens(q) + inference::tokens(a) + 8)
            else {
                break;
            };
            remaining_tokens = left_tokens;
            remaining = left;
            start -= 1;
        }
    }
    for (user, assistant) in turns.iter().take(1).chain(turns.iter().skip(start)) {
        messages.push(json!({"role":"user","content":user}));
        messages.push(json!({"role":"assistant","content":assistant}));
    }
    messages.push(json!({"role":"user","content":question.unwrap_or(original)}));
    Ok(messages)
}

pub(super) fn payload(
    p: &Provider,
    model: &Model,
    messages: &[Value],
    responses: bool,
    level: usize,
    ocr: bool,
) -> Value {
    let stream = !ocr && p.connection.streaming.unwrap_or(true);
    let mut body = if responses {
        json!({"model":model.id,"input":messages,"stream":stream})
    } else {
        json!({"model":model.id,"messages":messages,"stream":stream})
    };
    let reasoning = if ocr {
        None
    } else {
        let options = model.capabilities.thinking_options(&p.base_url, &model.id);
        options.resolve(level).map(|effort| (options.mode, effort))
    };
    model.configure(
        p,
        &mut body,
        responses,
        reasoning,
        ocr.then_some(AUTO_OUTPUT_TOKENS),
        false,
    );
    if !responses
        && model.capabilities.thinking.is_none()
        && matches!(reasoning, None | Some((_, Effort::Off)))
        && !model.id.starts_with("gpt-5")
        && !model.id.starts_with("o3")
        && !model.id.starts_with("o4-")
    {
        body["temperature"] = json!(if ocr { 0.2 } else { 0.3 });
    }
    body
}

/// Accepted is local turn metadata. Neither it nor supplemental reasoning
/// is part of the copied answer or subsequent model messages.
pub enum Fragment<'a> {
    Accepted(usize),
    Answer(&'a str),
    Detail(&'a str),
}

pub fn answer(
    route: &Conversation,
    original: &str,
    turns: &[(String, String)],
    question: Option<&str>,
    cancel: &AtomicBool,
    mut on_delta: impl FnMut(Fragment<'_>),
) -> Result<String, String> {
    use crate::settings::{AI, TRANSLATION, enabled};
    let tool = route.tool;
    if tool == Tool::Translate && !enabled(TRANSLATION) {
        return Err("请在「设置 → 模型与翻译」启用翻译".into());
    }
    if (tool != Tool::Translate || question.is_some()) && !enabled(AI) {
        return Err("请在「设置 → 模型与翻译」启用 AI".into());
    }
    let settings = toolbar()?;
    let feature = route.feature.as_str();
    let level = match tool {
        Tool::Translate => settings.translation_thinking,
        Tool::Explain => settings.explanation_thinking,
        _ => {
            settings
                .action(tool)
                .filter(|a| a.enabled && a.feature() == feature)
                .ok_or("自定义功能已停用或删除，请重新划词")?
                .thinking
        }
    };
    let saved = Secrets::load()?;
    let missing = "请在“模型 → 功能模型”中为划词功能选择可用模型";
    let (provider, model) = saved.0.selected(feature).ok_or(missing)?;
    if provider.id != route.provider_id
        || provider.base_url != route.address
        || provider.protocol != route.protocol
        || provider.connection.request_path != route.request_path
        || model.id != route.model
    {
        return Err("功能模型已更改，请重新划词开始新会话".into());
    }
    let mt = model.translation_only();
    let messages = messages(&settings, tool, original, turns, question, mt, model)?;
    if question.is_some() {
        // The system instruction and new question enclose complete pairs.
        // Only now is it safe for the renderer to discard a retry's old pair.
        let included = messages.len().saturating_sub(2) / 2;
        on_delta(Fragment::Accepted(turns.len().saturating_sub(included)));
    }
    response(
        provider,
        cancel,
        |responses| payload(provider, model, &messages, responses, level, false),
        on_delta,
    )
}

pub(super) fn response(
    provider: &Provider,
    cancel: &AtomicBool,
    body: impl Fn(bool) -> Value,
    on_delta: impl FnMut(Fragment<'_>),
) -> Result<String, String> {
    let mut stream = Stream::new(on_delta);
    http::request(
        provider,
        cancel,
        |responses| Some(body(responses)),
        |chunk| stream.push(chunk),
    )?;
    let text = stream.finish()?;
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("已停止生成".into());
    }
    Ok(text)
}

pub(super) fn image_response(
    provider: &Provider,
    cancel: &AtomicBool,
    body: impl Fn(bool) -> Value,
    mut on_delta: impl FnMut(&str),
) -> Result<String, String> {
    let mut stream = Stream::new(|fragment| {
        if let Fragment::Answer(text) = fragment {
            on_delta(text);
        }
    });
    http::image_request(
        provider,
        cancel,
        http::Kind::ImageTranslation,
        body,
        |chunk| stream.push(chunk),
    )?;
    let text = stream.finish()?;
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("已停止生成".into());
    }
    Ok(text)
}

// Split at complete SSE lines before decoding UTF-8. JSON-only endpoints may
// return an indented document even when the request asked for a stream.
struct Stream<F> {
    pending: Vec<u8>,
    json: Vec<u8>,
    output: String,
    on_delta: F,
    detail_size: usize,
    done: bool,
    events: bool,
    finished: bool,
}
impl<F: FnMut(Fragment<'_>)> Stream<F> {
    fn new(on_delta: F) -> Self {
        Self {
            pending: Vec::new(),
            json: Vec::new(),
            output: String::new(),
            on_delta,
            detail_size: 0,
            done: false,
            events: false,
            finished: false,
        }
    }
    fn push(&mut self, chunk: &[u8]) -> Result<bool, String> {
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            self.pending.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.line()?;
                if self.done {
                    break;
                }
            }
        }
        Ok(self.done)
    }
    fn line(&mut self) -> Result<(), String> {
        let raw = std::mem::take(&mut self.pending);
        let line = std::str::from_utf8(&raw)
            .map_err(|_| "模型响应编码无效")?
            .trim_start_matches('\u{feff}')
            .trim();
        if line.is_empty()
            || line.starts_with(':')
            || line.starts_with("event:")
            || line.starts_with("id:")
            || line.starts_with("retry:")
        {
            return Ok(());
        }
        if let Some(data) = line.strip_prefix("data:") {
            self.events = true;
            let data = data.trim();
            if data == "[DONE]" {
                self.done = true;
                return Ok(());
            }
            if !data.is_empty() {
                self.decode(data.as_bytes())?;
            }
        } else if !self.events {
            self.json.extend_from_slice(line.as_bytes());
        }
        Ok(())
    }
    fn append(&mut self, text: &str) -> Result<(), String> {
        if self.output.len() + text.len() > 1024 * 1024 {
            return Err("回答过长，请缩短原文后重试".into());
        }
        if !text.is_empty() {
            self.output.push_str(text);
            (self.on_delta)(Fragment::Answer(text));
        }
        Ok(())
    }
    fn decode(&mut self, data: &[u8]) -> Result<(), String> {
        let chunk: Value =
            serde_json::from_slice(data).map_err(|_| "无法解析模型响应，请检查 API 地址与协议")?;
        let kind = chunk["type"].as_str().unwrap_or_default();
        if !chunk["error"].is_null()
            || chunk["status"] == "incomplete"
            || matches!(kind, "error" | "response.failed" | "response.incomplete")
        {
            return Err("生成未完成，请检查模型、使用额度和上下文长度".into());
        }
        let choice = &chunk["choices"][0];
        let detail = if matches!(
            kind,
            "response.reasoning_summary_text.delta"
                | "response.reasoning_summary.delta"
                | "response.reasoning.delta"
        ) {
            chunk["delta"]
                .as_str()
                .or_else(|| chunk["delta"]["text"].as_str())
        } else {
            choice["delta"]["reasoning_content"]
                .as_str()
                .or_else(|| choice["message"]["reasoning_content"].as_str())
        };
        if let Some(text) = detail.filter(|s| !s.is_empty()) {
            let remaining = (256 * 1024usize).saturating_sub(self.detail_size);
            let end = text.floor_char_boundary(remaining.min(text.len()));
            if end > 0 {
                (self.on_delta)(Fragment::Detail(&text[..end]));
                self.detail_size += end;
            }
        }
        if kind == "response.output_text.delta" {
            if let Some(text) = chunk["delta"].as_str() {
                self.append(text)?;
            }
        } else if let Some(content) = choice["delta"]["content"].as_str() {
            self.append(content)?;
        } else if self.output.is_empty() {
            let full = if kind == "response.completed" {
                &chunk["response"]
            } else {
                &chunk
            };
            if let Some(text) = choice["message"]["content"]
                .as_str()
                .or_else(|| full["output_text"].as_str())
            {
                self.append(text)?;
            } else if let Some(items) = full["output"].as_array() {
                for part in items
                    .iter()
                    .filter_map(|v| v["content"].as_array())
                    .flatten()
                {
                    if part["type"] == "output_text"
                        && let Some(text) = part["text"].as_str()
                    {
                        self.append(text)?;
                    }
                }
            }
        }
        if matches!(
            choice["finish_reason"].as_str(),
            Some("length" | "content_filter")
        ) {
            return Err("模型提前结束了回答，请缩短原文后重试".into());
        }
        self.finished |= !choice["finish_reason"].is_null();
        self.done = kind == "response.completed";
        Ok(())
    }
    fn finish(mut self) -> Result<String, String> {
        if !self.pending.is_empty() {
            self.line()?;
        }
        if !self.events && !self.json.is_empty() {
            let bytes = std::mem::take(&mut self.json);
            self.decode(&bytes)?;
        }
        if self.output.trim().is_empty() {
            return Err("模型未返回文字内容，请检查功能模型配置".into());
        }
        if self.events && !(self.done || self.finished) {
            return Err("连接中断，回答未完成".into());
        }
        Ok(self.output)
    }
}
