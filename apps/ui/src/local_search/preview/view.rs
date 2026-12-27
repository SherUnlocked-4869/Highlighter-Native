//! Display only the current decoded frame and metadata. Unsupported or
//! over-budget files keep the same information panel and reason text.
use super::{Context, PreviewState, Search};
use super::super::{Palette, format_size, format_time, tr};
use crate::home::note;
use gpui::{Div, Focusable, Role, Stateful, div, prelude::*, px};
use highlighter_host::local_search::JsonLayout;

enum MarkBlock {
    Heading(u8, String),
    Paragraph(String),
    ListItem { indent: usize, ordered: bool, number: String, text: String },
    Code { lang: String, lines: Vec<String> },
    Quote(String),
    Rule,
}

fn clean_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '`' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != '`' {
                    end += 1;
                }
                if end < chars.len() {
                    for c in &chars[index + 1..end] {
                        out.push(*c);
                    }
                    index = end + 1;
                } else {
                    out.push('`');
                    index += 1;
                }
            }
            '*' | '_' if chars.get(index + 1) == Some(&chars[index]) => {
                index += 2;
            }
            '[' => {
                let mut close = index + 1;
                while close < chars.len() && chars[close] != ']' && chars[close] != '\n' {
                    close += 1;
                }
                if close < chars.len()
                    && chars[close] == ']'
                    && chars.get(close + 1) == Some(&'(')
                {
                    let mut end = close + 2;
                    while end < chars.len() && chars[end] != ')' && chars[end] != '\n' {
                        end += 1;
                    }
                    if end < chars.len() && chars[end] == ')' {
                        for c in &chars[index + 1..close] {
                            out.push(*c);
                        }
                        out.push_str(" (");
                        for c in &chars[close + 2..end] {
                            out.push(*c);
                        }
                        out.push(')');
                        index = end + 1;
                        continue;
                    }
                }
                out.push(chars[index]);
                index += 1;
            }
            c => {
                out.push(c);
                index += 1;
            }
        }
    }
    out
}

fn ordered_list_item(line: &str) -> Option<(String, &str)> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 6 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some((line[..digits].to_owned(), rest.trim()))
}

fn text_block(blocks: &mut Vec<MarkBlock>, paragraph: &mut Vec<String>) {
    if paragraph.is_empty() {
        return;
    }
    blocks.push(MarkBlock::Paragraph(clean_inline(&paragraph.join(" "))));
    paragraph.clear();
}

fn parse_markdown(text: &str) -> Vec<MarkBlock> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some((_, lines)) = code.as_mut() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let (lang, lines) = code.take().unwrap_or_default();
                blocks.push(MarkBlock::Code { lang, lines });
            } else {
                lines.push(line.to_owned());
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            text_block(&mut blocks, &mut paragraph);
            let lang = trimmed.trim_start_matches(['`', '~']).trim().to_owned();
            code = Some((lang, Vec::new()));
            continue;
        }
        if trimmed.is_empty() {
            text_block(&mut blocks, &mut paragraph);
            continue;
        }
        let indent = (line.len() - trimmed.len()) / 2;
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
            text_block(&mut blocks, &mut paragraph);
            let heading = trimmed[hashes + 1..].trim().trim_end_matches('#').trim();
            blocks.push(MarkBlock::Heading(hashes as u8, clean_inline(heading)));
            continue;
        }
        if trimmed.len() >= 3
            && trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | '='))
        {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::Rule);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::Quote(clean_inline(rest.trim())));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::ListItem {
                indent,
                ordered: false,
                number: String::new(),
                text: clean_inline(rest.trim()),
            });
            continue;
        }
        if let Some((number, rest)) = ordered_list_item(trimmed) {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::ListItem {
                indent,
                ordered: true,
                number,
                text: clean_inline(rest),
            });
            continue;
        }
        paragraph.push(trimmed.to_owned());
    }
    if let Some((lang, lines)) = code.take() {
        blocks.push(MarkBlock::Code { lang, lines });
    }
    text_block(&mut blocks, &mut paragraph);
    blocks
}

fn preview_reason(reason: Option<&str>) -> String {
    let key = match reason {
        Some("directory") => "这是一个文件夹，不提供内容预览",
        Some("binary") => "二进制文件，无法以文本预览",
        Some("empty") => "文件为空",
        Some("unsupported") => "此文件类型暂不支持内容预览",
        Some("image-too-large") => "图片超过大小上限，未加载预览",
        Some("image-decode-failed") => "无法解码此图片，仅显示元数据",
        Some("unreadable") | Some("missing") | Some("invalid-path") => "无法读取此文件",
        _ => "无法读取此文件",
    };
    tr(key).to_owned()
}

impl Search {
    fn info_rows(&self, preview: &PreviewState) -> Vec<(&'static str, String)> {
        vec![
            (tr("名称"), preview.name.clone()),
            (tr("路径"), preview.path.clone()),
            (
                tr("大小"),
                preview
                    .payload
                    .as_ref()
                    .map(|payload| format_size(payload.size))
                    .filter(|size| !size.is_empty())
                    .unwrap_or_else(|| "—".to_owned()),
            ),
            (
                tr("修改时间"),
                preview
                    .payload
                    .as_ref()
                    .map(|payload| format_time(payload.modified_at))
                    .filter(|time| !time.is_empty())
                    .unwrap_or_else(|| "—".to_owned()),
            ),
        ]
    }

    fn render_markdown(&self, text: &str, p: Palette) -> Div {
        let blocks = parse_markdown(text);
        let total = blocks.len();
        let mut column = div().flex().flex_col().gap(px(6.)).flex_none();
        for block in blocks.iter().take(2000) {
            let element = match block {
                MarkBlock::Heading(level, text) => {
                    let size = match level {
                        1 => 19.,
                        2 => 16.,
                        3 => 14.,
                        _ => 13.,
                    };
                    div()
                        .text_size(px(size))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(text.clone())
                }
                MarkBlock::Paragraph(text) => div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .child(text.clone()),
                MarkBlock::ListItem { indent, ordered, number, text } => {
                    let gutter = if *ordered {
                        format!("{number}.")
                    } else {
                        "•".to_owned()
                    };
                    div()
                        .flex()
                        .gap(px(6.))
                        .pl(px(14. * (*indent as f32).min(4.)))
                        .child(div().flex_none().text_color(p.muted).child(gutter))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .line_height(px(19.))
                                .child(text.clone()),
                        )
                }
                MarkBlock::Code { lang, lines } => {
                    let mut body = div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .rounded(p.radius.min(px(6.)))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.panel)
                        .px(px(10.))
                        .py(px(8.))
                        .font_family("Consolas")
                        .text_size(px(11.5))
                        .line_height(px(17.));
                    if !lang.is_empty() {
                        body = body.child(
                            div()
                                .font_family("Segoe UI Variable Text")
                                .text_size(px(10.))
                                .text_color(p.muted)
                                .child(lang.clone()),
                        );
                    }
                    for line in lines.iter().take(400) {
                        body = body.child(div().child(line.replace('\t', "    ")));
                    }
                    if lines.len() > 400 {
                        body = body.child(
                            div()
                                .font_family("Segoe UI Variable Text")
                                .text_size(px(11.))
                                .text_color(p.muted)
                                .child(tr("代码块过大，仅显示前 400 行")),
                        );
                    }
                    body
                }
                MarkBlock::Quote(text) => div()
                    .border_l_2()
                    .border_color(p.outline)
                    .pl(px(9.))
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(text.clone()),
                MarkBlock::Rule => div().h(px(1.)).w_full().bg(p.line),
            };
            column = column.child(element);
        }
        if total > 2000 {
            column = column.child(note(tr("内容较大，仅显示前 2000 个块")));
        }
        column
    }

    fn render_code(&self, state: &PreviewState, text: &str, extension: &str, p: Palette) -> Div {
        let count = text.lines().count();
        let max_lines = super::find::CODE_LINES;
        let mut column = div().flex().flex_col().gap(px(2.)).flex_none();
        let label = if extension.is_empty() {
            platform_win::tr_format!(
                "{count} 行",
                "{count} lines",
                "{count} 行",
                count = count
            )
        } else {
            platform_win::tr_format!(
                "{ext} · {count} 行",
                "{ext} · {count} lines",
                "{ext} · {count} 行",
                ext = extension.to_uppercase(),
                count = count
            )
        };
        column = column.child(
            div()
                .text_size(px(10.5))
                .text_color(p.muted)
                .child(label),
        );
        let width = count.min(max_lines).to_string().len().max(2);
        let mut start = 0;
        for (index, line) in text.lines().take(max_lines).enumerate() {
            let number = format!("{:>width$}", index + 1);
            column = column.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .font_family("Consolas")
                            .text_size(px(10.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child(number),
                    )
                    .child(
                        state.highlighted(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family("Consolas")
                                .text_size(px(11.5))
                                .line_height(px(18.)),
                            line,
                            start,
                            p,
                        ),
                    ),
            );
            start += line.len() + 1;
        }
        if count > max_lines {
            column = column.child(note(tr("代码过长，仅显示前 4000 行")));
        }
        column
    }

    pub(in super::super) fn render_preview(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.preview.as_ref()?;
        let p = self.palette;
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(10.))
            .child(
                div()
                    .flex_none()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(p.radius.min(px(7.)))
                    .bg(p.soft)
                    .text_color(p.on_soft)
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(16.))
                    .child("\u{e721}"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(state.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .text_ellipsis()
                            .child(state.path.clone()),
                    ),
            )
            .child(
                div()
                    .id("local-search-preview-close")
                    .role(Role::Button)
                    .aria_label(tr("关闭预览"))
                    .tab_index(0)
                    .cursor_pointer()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(p.radius.min(px(7.)))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|d| d.border_color(p.accent))
                    .text_color(p.muted)
                    .hover(|d| d.bg(p.hover).text_color(p.text))
                    .child(crate::home::fluent("\u{e8bb}", 11.))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.close_preview(cx);
                        w.focus(&this.input.focus_handle(cx), cx);
                    })),
            );
        let mut content = div()
            .id("local-search-preview-body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .px(px(14.))
            .py(px(10.));
        if state.loading {
            content = content
                .items_center()
                .justify_center()
                .child(note("正在生成预览…"));
        } else if let Some(payload) = &state.payload {
            if !payload.ok {
                content = content
                    .items_center()
                    .justify_center()
                    .child(note(preview_reason(payload.reason)));
            } else if payload.kind == "image" && state.image.is_some() {
                content = content
                    .items_center()
                    .justify_center()
                    .child(
                        gpui::img(state.image.as_ref().unwrap().clone())
                            .id("local-search-preview-image")
                            .max_w_full()
                            .max_h_full()
                            .object_fit(gpui::ObjectFit::Contain),
                    );
            } else if payload.kind == "image" || payload.kind == "info" {
                let reason = if payload.kind == "image" {
                    tr("此文件类型暂不支持内容预览").to_owned()
                } else {
                    preview_reason(payload.reason)
                };
                let mut info = div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(8.))
                    .child(note(reason));
                for (label, value) in self.info_rows(state) {
                    info = info.child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .items_start()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(72.))
                                    .text_color(p.muted)
                                    .child(label),
                            )
                            .child(div().flex_1().min_w_0().child(value)),
                    );
                }
                content = content.child(info);
            } else if payload.kind == "markdown" {
                let mut block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.truncated {
                    block = block.child(note("内容过大，仅显示前 512 KiB"));
                }
                block = block.child(self.render_markdown(&payload.text, p));
                content = content.child(block);
            } else if payload.kind == "code" {
                let mut block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.truncated {
                    block = block.child(note("内容过大，仅显示前 512 KiB"));
                }
                block = block.child(self.render_code(state, &payload.text, &payload.extension, p));
                content = content.child(block);
            } else {
                let mut text_block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.truncated {
                    text_block = text_block.child(note("仅预览前 512 KiB，未核验完整文件"));
                }
                let issue = match payload.json {
                    JsonLayout::Invalid => Some("已读完整文件，无法按 JSON 排版"),
                    JsonLayout::TooLong => Some("排版结果过长，按原文显示"),
                    JsonLayout::TooDeep => Some("嵌套过深，按原文显示"),
                    _ => None,
                };
                if let Some(issue) = issue {
                    text_block = text_block.child(note(issue));
                }
                text_block = text_block.child(
                    state.highlighted(
                        div()
                            .font_family("Consolas")
                            .text_size(px(11.5))
                            .line_height(px(17.25)),
                        state.shown(),
                        0,
                        p,
                    ),
                );
                content = content.child(text_block);
            }
        }
        let footer_meta = state
            .payload
            .as_ref()
            .filter(|payload| payload.ok)
            .map(|payload| {
                let size = format_size(payload.size);
                let time = format_time(payload.modified_at);
                let decoding = if payload.lossy {
                    tr("含无法解码的字符")
                } else if payload.normalized {
                    tr("已统一换行")
                } else {
                    ""
                };
                [decoding.to_owned(), size, time]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .unwrap_or_default();
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(14.))
            .py(px(7.))
            .border_t_1()
            .border_color(p.line)
            .text_size(px(11.))
            .text_color(p.muted)
            .child(div().min_w_0().text_ellipsis().child(footer_meta))
            .child(div().flex_none().child(tr(if state.find.is_some() {
                "Enter 下一处 · Shift+Enter 上一处 · Esc 关闭查找"
            } else {
                "按空格键关闭预览"
            })));
        Some(
            div()
                .id("local-search-preview")
                .occlude()
                .absolute()
                .left(px(10.))
                .right(px(10.))
                .top(px(4.))
                .bottom(px(6.))
                .rounded(p.radius)
                .border_1()
                .border_color(p.line)
                .bg(p.panel)
                .shadow_lg()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(header)
                .when_some(self.find_bar(state, cx), |d, bar| d.child(bar))
                .child(content)
                .child(footer),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_keeps_utf8_and_unclosed_code_at_the_end_of_a_preview() {
        let blocks = parse_markdown("# 报告\r\n\r\n> 摘要\r\n~~~rs\r\n  **sample**");
        assert!(matches!(
            blocks.as_slice(),
            [MarkBlock::Heading(1, title), MarkBlock::Quote(quote), MarkBlock::Code { lang, lines }]
                if title == "报告" && quote == "摘要" && lang == "rs" && lines == &["  **sample**"]
        ));
    }
}
