use super::*;
use gpui::{HighlightStyle, StyledText};
use std::ops::Range;

/// Clip long notices on character boundaries around the matched source
/// range. The raw editor is left intact, including the user's selection.
fn context(line: &str, span: Range<usize>) -> Option<(String, Range<usize>)> {
    let before = line.get(..span.start)?;
    let matched = line.get(span.clone())?;
    let after = line.get(span.end..)?;
    let from = before.char_indices().rev().nth(31).map_or(0, |(i, _)| i);
    let end = after.char_indices().nth(32).map_or(after.len(), |(i, _)| i);
    let mut out = if from == 0 {
        String::new()
    } else {
        "…".into()
    };
    out.push_str(&before[from..]);
    let highlight = out.len()..out.len() + matched.len();
    out.push_str(matched);
    out.push_str(&after[..end]);
    if end < after.len() {
        out.push('…');
    }
    Some((out, highlight))
}

impl Import {
    pub(super) fn time_review(&self, review: &Review, t: &Task, cx: &Context<Self>) -> Option<Div> {
        let proof = review.times.as_ref()?;
        let fields = [true, false].map(|s| (s, proof.matches(t, s)));
        if fields.iter().all(|(_, item)| item.is_none()) {
            return None;
        }
        let label = if review.show_times {
            pick("收起时间依据", "Hide time details", "收起時間依據")
        } else {
            pick("核对时间", "Check times", "核對時間")
        };
        let id = t.id;
        let expand = tap(("time-proof", id), label)
            .child(glyph(
                if review.show_times {
                    "\u{e70e}"
                } else {
                    "\u{e70d}"
                },
                10.,
                rgb(colors().secondary),
            ))
            .child(text(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(r) = this.analysis.active_mut()
                    && r.current().is_some_and(|t| t.id == id)
                {
                    r.show_times = !r.show_times;
                    cx.notify();
                }
            }));
        let mut view = column()
            .flex_none()
            .gap(px(5.))
            .text_size(px(12.))
            .line_height(px(17.))
            .child(row().child(expand));
        if !review.show_times {
            return Some(view);
        }
        let at = format_time(proof.at);
        let c = colors();
        view = view.child(
            div()
                .debug_selector(|| "time-proof-details".into())
                .text_color(rgb(c.secondary))
                .child(platform_win::tr_format!(
                    "分析基准为本地时间 {at}。请核对原意。",
                    "Local reference: {at}. Check the intended action.",
                    "分析基準為本機時間 {at}。請核對原意。"
                )),
        );
        for (start, field) in fields {
            let Some((date_only, hits)) = field else {
                continue;
            };
            let name = if start {
                tr("可做时间")
            } else {
                tr("截止日期")
            };
            let kind = if review.local_suggestions {
                pick("本机推算", "Local estimate", "本機推算")
            } else if hits.is_empty() {
                pick(
                    "仅模型建议，未找到依据",
                    "Model suggestion only. No match.",
                    "僅模型建議，未找到依據",
                )
            } else if hits.len() > 1 {
                pick(
                    "多处匹配，请逐一核对",
                    "Multiple matches. Check each one.",
                    "多處符合，請逐一核對",
                )
            } else if hits[0].date_only {
                pick("原文只有日期", "Date only in source", "原文只有日期")
            } else {
                pick(
                    "选文有相同时刻",
                    "Same time found in selection",
                    "選文有相同時刻",
                )
            };
            let mut block = column()
                .gap(px(4.))
                .p(px(7.))
                .rounded(edge(6.))
                .bg(rgb(c.canvas))
                .child(
                    div()
                        .text_color(rgb(c.ink))
                        .child(format!("{name} · {kind}")),
                );
            if date_only {
                let hint = if start {
                    pick(
                        "建议只给出日期，按 00:00 处理",
                        "Date-only start uses 00:00",
                        "建議只給出日期，按 00:00 處理",
                    )
                } else {
                    pick(
                        "建议只给出日期，按 23:59 处理",
                        "Date-only deadline uses 23:59",
                        "建議只給出日期，按 23:59 處理",
                    )
                };
                block = block.child(div().text_color(rgb(c.secondary)).child(hint));
            } else if hits.first().is_some_and(|hit| hit.date_only) {
                block = block.child(div().text_color(rgb(c.warning)).child(pick(
                    "选文只有日期，具体时分仍需核对",
                    "Only the day matches. Check the time.",
                    "選文只有日期，具體時分仍需核對",
                )));
            }
            let count = hits.len();
            let key = usize::from(start);
            let index = review.hit_index[key].min(count.saturating_sub(1));
            if let Some(hit) = hits.get(index)
                && let Some(&source) = review.sent_rows.get(hit.line)
                && let Some((line, true, _)) = self.draft.row(source)
                && let Some((excerpt, span)) = context(line.trim(), hit.span.clone())
            {
                let n = source + 1;
                let mut position = row().gap(px(6.)).child(
                    muted(platform_win::tr_format!(
                        "选文第 {n} 行",
                        "Source line {n}",
                        "選文第 {n} 行"
                    ))
                    .flex_1(),
                );
                if count > 1 {
                    let pos = index + 1;
                    let next = platform_win::tr_format!(
                        "下一处 {pos}/{count}",
                        "Next {pos}/{count}",
                        "下一處 {pos}/{count}"
                    );
                    position = position.child(
                        tap(("time-next", key), next.clone())
                            .child(text(next))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(r) = this.analysis.active_mut()
                                    && r.current().is_some_and(|t| t.id == id)
                                {
                                    r.hit_index[key] = (index + 1) % count;
                                    cx.notify();
                                }
                            })),
                    );
                }
                let marked = StyledText::new(excerpt).with_highlights([(
                    span,
                    HighlightStyle {
                        background_color: Some(rgb(c.selected).into()),
                        color: Some(rgb(c.link).into()),
                        ..Default::default()
                    },
                )]);
                block = block.child(position).child(
                    div()
                        .debug_selector(move || format!("time-source-{n}"))
                        .child(marked),
                );
            }
            view = view.child(block);
        }
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_excerpt_preserves_source_bytes_adjacent_to_chinese_and_emoji() {
        let pre = "🕓前".repeat(100);
        let hit = "明日 17:00";
        let text = format!("{pre}{hit}{}", "后".repeat(50));
        let (excerpt, span) = context(&text, pre.len()..pre.len() + hit.len()).unwrap();
        assert_eq!(&excerpt[span], hit);
        assert!(excerpt.starts_with('…') && excerpt.ends_with('…'));
        assert!(context("山", 0..1).is_none());
    }
}
