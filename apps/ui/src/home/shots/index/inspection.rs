//! Explicit single-image review. No scan starts when the scope badge opens.
use super::*;
use gallery::{OcrDraft, OcrScope};
#[cfg(all(test, todo_view_tests))]
mod fixture;
#[cfg(all(test, todo_view_tests))]
use fixture::inspect;
use platform_win::{
    locale::{pick, tr_error},
    tr_format,
};

#[derive(PartialEq, Eq)]
enum Phase {
    Idle,
    Reading,
    Saving,
}

pub(super) struct Panel {
    item: Item,
    cancel: Arc<AtomicBool>,
    phase: Phase,
    draft: Option<Arc<OcrDraft>>,
    snippet: Option<String>,
    warning: Option<String>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn flags(scope: OcrScope) -> &'static str {
    match (scope.scaled(), scope.truncated) {
        (true, true) => pick("缩小 · 文字截断", "Scaled · truncated", "縮小 · 文字截斷"),
        (true, false) => pick("缩小识别", "Scaled", "縮小辨識"),
        (false, true) => pick("文字截断", "Text truncated", "文字截斷"),
        (false, false) => pick("原尺寸 · 未截断", "Full size · uncut", "原尺寸 · 未截斷"),
    }
}

pub(super) fn badge(status: String, ocr: Ocr, scope: Option<OcrScope>) -> String {
    let suffix = if let Some(scope) = scope {
        if scope.truncated || scope.scaled() {
            flags(scope)
        } else {
            pick("范围", "Scope", "範圍")
        }
    } else if matches!(ocr, Ocr::Done(_) | Ocr::Empty) {
        pick("范围未知", "Scope unknown", "範圍未知")
    } else {
        pick("识别范围", "Scope", "辨識範圍")
    };
    format!("{status} · {suffix} ›")
}

fn description(scope: OcrScope) -> String {
    let (w, h) = scope.original;
    let (x, y) = scope.sampled;
    let mode = if scope.careful {
        pick("仔细识别", "Detailed", "仔細辨識")
    } else {
        pick("快速索引", "Quick index", "快速索引")
    };
    format!("{mode}   {w} × {h} → {x} × {y} px   ·   {}", flags(scope))
}

fn snippet(text: &str, query: &str) -> Option<String> {
    if query.is_empty() {
        return None;
    }
    // Use the same order as the index. Preserve exact spaces first, then
    // try the Chinese OCR spacing rule. Greek final sigma depends on the
    // neighboring characters, so lowercase the complete string.
    let lower = text.to_lowercase();
    let compact = !lower.contains(query);
    if compact && !gallery::matches_text(text, query) {
        return None;
    }
    let keep = |c: &char| !compact || !c.is_whitespace();
    let needle = query.chars().filter(keep).collect::<String>();
    let normalized = if compact {
        text.chars().filter(keep).collect::<String>().to_lowercase()
    } else {
        lower
    };
    let pos = normalized.find(&needle)?;
    // Only the two matching endpoints need original byte offsets. Each
    // scalar in a lowercase expansion maps back to its original character.
    let mut offsets = text
        .char_indices()
        .filter(|(_, c)| keep(c))
        .flat_map(|(i, c)| c.to_lowercase().map(move |_| i));
    let at = offsets.nth(normalized[..pos].chars().count())?;
    let end = match needle.chars().count() {
        0 => return None,
        1 => at,
        n => offsets.nth(n - 2)?,
    };
    let before = &text[..at];
    let start = before.rmatch_indices('\n').nth(1).map_or(0, |(i, _)| i + 1);
    let finish = text[end..]
        .match_indices('\n')
        .nth(1)
        .map_or(text.len(), |(i, _)| i + end);
    let start = before
        .char_indices()
        .rev()
        .nth(100)
        .map_or(start, |(i, _)| i.max(start));
    let finish = text[end..]
        .char_indices()
        .nth(101)
        .map_or(finish, |(i, _)| (i + end).min(finish));
    Some(text[start..finish].to_owned())
}

#[cfg(not(all(test, todo_view_tests)))]
fn inspect(
    item: &mut Item,
    draft: Option<Arc<OcrDraft>>,
    stop: &AtomicBool,
) -> Result<Option<OcrDraft>, &'static str> {
    match draft {
        Some(draft) => item.accept_text(&draft, stop).map(|_| None),
        None => item.inspect_text(stop).map(Some),
    }
}

impl Gallery {
    pub(crate) fn inspecting_text(&self) -> bool {
        self.index.inspection.is_some()
    }

    pub(crate) fn inspect_text(&mut self, item: Item, w: &mut Window, cx: &mut Context<Self>) {
        if self.index.queued(&item) || self.index.inspection.is_some() {
            return;
        }
        self.thumbs.pause();
        self.index.inspection = Some(Panel {
            item,
            phase: Phase::Idle,
            cancel: Default::default(),
            draft: None,
            snippet: None,
            warning: None,
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn leave_inspection(&mut self, cx: &mut Context<Self>) {
        if self
            .index
            .inspection
            .as_ref()
            .is_some_and(|p| p.phase == Phase::Saving)
        {
            return;
        }
        self.index.inspection = None;
        cx.notify();
    }

    fn run_inspection(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(panel) = self.index.inspection.as_mut() else {
            return;
        };
        if panel.phase != Phase::Idle || (save && panel.draft.is_none()) {
            return;
        }
        let mut item = panel.item.clone();
        let draft = panel.draft.clone().filter(|_| save);
        panel.phase = if save { Phase::Saving } else { Phase::Reading };
        panel.warning = None;
        panel.cancel = Arc::default();
        let token = panel.cancel.clone();
        let stop = token.clone();
        let query = self.search.clone();
        cx.spawn(async move |this, cx| {
            let (item, result) = cx
                .background_spawn(async move {
                    let result = inspect(&mut item, draft, &stop).map(|result| {
                        result.map(|draft| {
                            let hit = snippet(draft.text(), &query);
                            (Arc::new(draft), hit)
                        })
                    });
                    (item, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = this.index.inspection.as_mut() else {
                    return;
                };
                if !Arc::ptr_eq(&panel.cancel, &token)
                    || token.load(Ordering::Acquire)
                    || !panel.item.same_file(&item)
                {
                    return;
                }
                panel.phase = Phase::Idle;
                match result {
                    Ok(Some((draft, hit))) => {
                        panel.draft = Some(draft);
                        panel.snippet = hit;
                    }
                    Ok(None) => {
                        this.index.inspection = None;
                        this.index.previous = None;
                        this.index
                            .failed_job
                            .take_if(|(token, _)| *token == item.thumbnail_token());
                        if let Some(current) =
                            this.items.iter_mut().find(|entry| entry.same_file(&item))
                        {
                            current.ocr = item.ocr;
                            current.ocr_scope = item.ocr_scope;
                        }
                        this.search_ocr(cx);
                        this.refresh_pending = true;
                        this.message = pick(
                            "已更新这张截图的文字索引",
                            "Text index updated for this capture",
                            "已更新這張截圖的文字索引",
                        )
                        .into();
                    }
                    Err(error) => {
                        panel.warning = Some(tr_error(error));
                        if !save {
                            panel.draft = None;
                            panel.snippet = None;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn inspection_panel(&self, cx: &Context<Self>) -> Div {
        let panel = self.index.inspection.as_ref().unwrap();
        let item = &panel.item;
        let read_token = panel.cancel.clone();
        let save_token = panel.cancel.clone();
        let idle = panel.phase == Phase::Idle;
        let dismiss = panel.phase != Phase::Saving;
        let enabled = idle && self.index.disabled.is_none();
        let mut body = div()
            .id("inspect-ocr-results")
            .border_1()
            .border_color(gpui::rgb(general::colors().divider))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .rounded(general::edge(10.))
            .bg(gpui::rgb(general::colors().surface))
            .flex()
            .flex_col()
            .gap_2();
        let scope = match (item.ocr, item.ocr_scope) {
            (_, Some(scope)) => description(scope),
            (Ocr::Missing, _) => tr("未识别").to_owned(),
            (Ocr::Failed, _) => tr("识别失败").to_owned(),
            _ => pick(
                "旧索引或本次会话没有范围记录，缩小与截断情况未知。",
                "No coverage record for this index. Scaling and truncation are unknown.",
                "舊索引或本次工作階段沒有範圍記錄，縮小與截斷情況未知。",
            )
            .to_owned(),
        };
        body=body.child(note(scope)).child(note(pick(
            "索引最多保存 20,000 个 UTF-16 单位。图片缩小会影响小字识别，未截断也可能有漏字。",
            "The index holds up to 20,000 UTF-16 units. Small text can be missed even without truncation.",
            "索引最多儲存 20,000 個 UTF-16 單位。縮小會影響小字辨識，未截斷也可能有漏字。"
        )));
        if let Some(error) = self.index.disabled {
            body =
                body.child(note(tr_error(error)).text_color(gpui::rgb(general::colors().danger)));
        }
        if let Some(error) = &panel.warning {
            body = body.child(note(error.clone()).text_color(gpui::rgb(general::colors().danger)));
        }
        if let Some(draft) = &panel.draft {
            let n = draft.text().encode_utf16().count();
            body = body
                .child(div().mt_2().child(description(draft.scope())))
                .child(note(tr_format!(
                    "本次预览 {n} 个单位，确认后替换这张图的索引。",
                    "Preview of {n} units. Confirm to replace this index.",
                    "本次預覽 {n} 個單位，確認後取代這張圖的索引。"
                )));
            if !self.search.is_empty() {
                body = body.child(
                    div()
                        .bg(gpui::rgb(general::colors().selected))
                        .text_color(gpui::rgb(general::colors().selected_ink))
                        .rounded(general::edge(6.))
                        .p_2()
                        .child(if let Some(context) = &panel.snippet {
                            tr_format!(
                                "命中附近的原文\n{context}",
                                "Matching text\n{context}",
                                "命中附近的原文\n{context}"
                            )
                        } else {
                            pick(
                                "本次识别文字中未找到搜索词",
                                "No match in this OCR result",
                                "本次辨識文字中未找到搜尋詞",
                            )
                            .to_owned()
                        }),
                );
            }
            if draft.text().is_empty() {
                body = body.child(
                    note(pick(
                        "未识别到文字。替换会清空原文字索引。",
                        "No text found. Replacing clears the old index.",
                        "未辨識到文字。取代會清空原文字索引。",
                    ))
                    .text_color(gpui::rgb(general::colors().danger)),
                );
            } else {
                body = body.child(
                    div()
                        .mt_2()
                        .text_size(px(14.))
                        .flex_none()
                        .child(draft.text().to_owned()),
                );
            }
        } else {
            body=body.child(note(pick("只读取此版本。长图按本机识别预算分带处理，确认前保留原索引。","Only this revision is read. Long images are processed in bands. The old index remains until confirmation.","只讀取此版本。長圖按本機辨識預算分帶處理，確認前保留原索引。")));
        }
        let start = match panel.phase {
            Phase::Reading => tr("识别中…"),
            Phase::Saving => pick("正在保存…", "Saving…", "正在儲存…"),
            _ => pick("仔细识别这张", "Recognize in detail", "仔細辨識這張"),
        };
        let back = if panel.phase == Phase::Reading {
            tr("取消")
        } else {
            tr("返回")
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(div().child(format!(
                "{}   ·   {}   v{}   {} × {}",
                pick("识别范围", "Recognition scope", "辨識範圍"),
                item.date,
                item.version,
                item.width,
                item.height
            )))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        action_button("inspect-back", back.into(), false, dismiss)
                            .when(dismiss, |v| {
                                v.on_click(cx.listener(|this, _, _, cx| this.leave_inspection(cx)))
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        action_button(
                            "inspect-start",
                            start.into(),
                            panel.draft.is_none(),
                            enabled,
                        )
                        .when(enabled, |v| {
                            v.on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                                if this.index.inspection.as_ref().is_some_and(|p| {
                                    current_click(e.click_count(), &read_token, &p.cancel)
                                }) {
                                    this.run_inspection(false, cx);
                                }
                            }))
                        }),
                    )
                    .when(panel.draft.is_some(), |d| {
                        d.child(
                            action_button(
                                "inspect-save",
                                pick("确认替换索引", "Replace index", "確認取代索引").into(),
                                true,
                                enabled,
                            )
                            .when(enabled, |v| {
                                v.on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                                    if this.index.inspection.as_ref().is_some_and(|p| {
                                        current_click(e.click_count(), &save_token, &p.cancel)
                                    }) {
                                        this.run_inspection(true, cx);
                                    }
                                }))
                            }),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_agrees_with_whole_string_lowercase_and_exact_spaces() {
        for (original, query) in [
            ("ΠΕΡΙΟΧΟΣ", "περιοχος"),
            ("ΟΣ A 中", "ος a 中"),
            ("İstanbul", "i\u{307}st"),
            ("北 京\nΟΣ", "北京ος"),
        ] {
            assert!(gallery::matches_text(original, query));
            assert_eq!(snippet(original, query).as_deref(), Some(original));
        }
    }

    #[test]
    fn match_context_keeps_the_original_lines_and_handles_multibyte_text() {
        let text = "a\nb\n支 持\n试 用\nc\nd";
        assert_eq!(
            snippet(text, "支持试用").as_deref(),
            Some("b\n支 持\n试 用\nc")
        );
        assert_eq!(snippet("x\nY\nz", "y").as_deref(), Some("x\nY\nz"));
        assert_eq!(snippet("x\nY\nz", ""), None);
        assert_eq!(snippet("x\nY\nz", "gone"), None);
        let long = format!("{}😀{}", "长".repeat(5000), "图".repeat(5000));
        let context = snippet(&long, "😀").unwrap();
        assert!(context.contains('😀') && context.chars().count() <= 205);
    }
}
