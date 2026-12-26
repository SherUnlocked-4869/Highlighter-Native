use super::*;
use gpui::{Div, Stateful};

impl Proof {
    fn button(
        &self,
        label: &'static str,
        action: Button,
        primary: bool,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let ticket = self.draft.revision;
        home::action_button(label, label.into(), primary, enabled)
            .flex_none()
            .px(px(10.))
            .when(enabled, |b| {
                b.on_click(cx.listener(move |view, event: &gpui::ClickEvent, w, cx| {
                    // The next step can put a different action under the same
                    // pointer. A double-click must never send or discard edits.
                    if ticket != view.draft.revision
                        || (matches!(action, Button::Send | Button::Discard | Button::Todo)
                            && event.click_count() > 1)
                    {
                        return;
                    }
                    view.act(action, w, cx);
                }))
            })
    }

    fn element(&self, index: usize, weak: &WeakEntity<Self>, p: Palette) -> AnyElement {
        let Some(text) = self.draft.text.get(index) else {
            return div().into_any_element();
        };
        let checked = self.draft.checked[index];
        let active = self.active == index;
        let number = index + 1;
        let label = tr_format!("第 {number} 段", "Passage {number}", "第 {number} 段");
        let summary = text
            .split_whitespace()
            .take(18)
            .collect::<Vec<_>>()
            .join(" ");
        let check = weak.clone();
        let open = weak.clone();
        div()
            .w_full()
            .px(px(5.))
            .py(px(2.))
            .child(
                div()
                    .id(("proof-row", index))
                    .w_full()
                    .h(px(59.))
                    .flex()
                    .items_center()
                    .rounded(p.radius)
                    .bg(if active { p.soft } else { p.surface })
                    .cursor_pointer()
                    .hover(move |v| if active { v } else { v.bg(p.hover) })
                    .on_click(move |_, w, cx| {
                        let _ = open.update(cx, |view, cx| view.switch(index, false, w, cx));
                    })
                    .child(
                        div()
                            .id(("proof-check", index))
                            .role(Role::CheckBox)
                            .aria_label(label.clone())
                            .aria_toggled(if checked {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .w(px(37.))
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(move |_, w, cx| {
                                cx.stop_propagation();
                                let _ =
                                    check.update(cx, |view, cx| view.switch(index, true, w, cx));
                            })
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(if checked { p.primary } else { p.outline })
                                    .bg(if checked { p.primary } else { p.surface })
                                    .text_color(p.on_primary)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(if checked { "✓" } else { "" }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pr(px(8.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(if active { p.on_soft } else { p.muted })
                                    .child(label),
                            )
                            .child(div().text_ellipsis().text_size(px(13.)).child(summary)),
                    ),
            )
            .into_any_element()
    }

    fn editor_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let rows = list(self.list.clone(), move |i, _, cx| {
            let Some(view) = weak.upgrade() else {
                return div().into_any_element();
            };
            view.read(cx).element(i, &weak, p)
        })
        .size_full();
        let checked = self.draft.checked[self.active];
        let reset =
            self.invalid || self.draft.text[self.active] != self.draft.original[self.active].text;
        let number = self.active + 1;
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .w(gpui::relative(0.36))
                    .min_w(px(164.))
                    .flex_none()
                    .h_full()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .p_2()
                            .flex_none()
                            .child(self.button(
                                pick("全选", "Select all", "全選"),
                                Button::All,
                                false,
                                true,
                                cx,
                            ))
                            .child(self.button(
                                pick("全不选", "Clear", "全部取消"),
                                Button::None,
                                false,
                                true,
                                cx,
                            )),
                    )
                    .child(div().min_h_0().flex_1().child(rows)),
            )
            .child(
                div()
                    .id("proof-content")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(tr_format!(
                                        "校对第 {number} 段",
                                        "Edit passage {number}",
                                        "校對第 {number} 段"
                                    ))
                                    .child(self.button(
                                        if checked {
                                            pick("取消勾选", "Uncheck", "取消勾選")
                                        } else {
                                            pick("勾选此段", "Select", "勾選此段")
                                        },
                                        Button::Toggle,
                                        !checked,
                                        true,
                                        cx,
                                    )),
                            )
                            .child(self.editor.clone())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_color(p.muted).child(pick(
                                        "识别原文",
                                        "Original OCR",
                                        "辨識原文",
                                    )))
                                    .child(self.button(
                                        pick("还原此段", "Restore", "還原此段"),
                                        Button::Reset,
                                        false,
                                        reset,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .whitespace_normal()
                                    .line_height(px(20.))
                                    .child(self.draft.original[self.active].text.clone()),
                            ),
                    ),
            )
    }

    fn footer(&self, p: Palette, cx: &Context<Self>) -> Div {
        let row = div()
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px(px(15.))
            .py(px(10.))
            .border_t_1()
            .border_color(p.line);
        if self.discard {
            return row
                .child(div().flex_1().min_w_0().text_color(p.danger).child(pick(
                    "放弃本次校对？",
                    "Discard these edits?",
                    "放棄本次校對？",
                )))
                .child(self.button(
                    pick("继续编辑", "Keep editing", "繼續編輯"),
                    Button::Continue,
                    true,
                    true,
                    cx,
                ))
                .child(self.button(
                    pick("放弃并关闭", "Discard", "放棄並關閉"),
                    Button::Discard,
                    false,
                    true,
                    cx,
                ));
        }
        let count = self.draft.count();
        let row = row.child(div().flex_1().min_w_0().child(tr_format!(
            "已勾选 {count} 段",
            "{count} selected",
            "已勾選 {count} 段"
        )));
        if self.draft.submitting {
            row.child(pick("正在核对选段…", "Checking passages…", "正在核對選段…"))
        } else if self.draft.preview.is_some() {
            row.child(self.button(
                pick("返回校对", "Back", "返回校對"),
                Button::Back,
                false,
                true,
                cx,
            ))
            .child(self.button(
                pick("确认发送并翻译", "Send and translate", "確認傳送並翻譯"),
                Button::Send,
                true,
                true,
                cx,
            ))
        } else {
            row.child(self.button(
                pick("取消", "Cancel", "取消"),
                Button::Close,
                false,
                true,
                cx,
            ))
            .child(self.button(
                pick("转为待办", "To-do", "轉為待辦"),
                Button::Todo,
                false,
                count > 0,
                cx,
            ))
            .child(self.button(
                pick("核对发送内容", "Review selected text", "核對傳送內容"),
                Button::Review,
                true,
                count > 0,
                cx,
            ))
        }
    }
}

impl Render for Proof {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(w);
        let omitted = self.draft.omitted;
        let recipient = if self.draft.recipient.is_empty() {
            pick(
                "接收方暂不可用，请先检查翻译设置",
                "Recipient unavailable. Check translation settings.",
                "接收方暫時無法使用，請先檢查翻譯設定",
            )
            .to_owned()
        } else {
            let to = &self.draft.recipient;
            tr_format!("接收方　{to}", "Recipient   {to}", "接收方　{to}")
        };
        let content = if self.draft.submitting {
            div().into_any_element()
        } else if let Some(preview) = &self.draft.preview {
            div()
                .id("proof-confirmation")
                .size_full()
                .overflow_y_scroll()
                .children(preview.items.iter().enumerate().map(|(i, row)| {
                    let number = i + 1;
                    div()
                        .mx(px(16.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(p.line)
                        .child(div().text_color(p.muted).text_size(px(11.)).mb_1().child(
                            tr_format!("选文 {number}", "Selection {number}", "選文 {number}"),
                        ))
                        .child(
                            div()
                                .whitespace_normal()
                                .line_height(px(21.))
                                .child(row.text.clone()),
                        )
                }))
                .into_any_element()
        } else {
            self.editor_panel(p, cx).into_any_element()
        };
        div().size_full().flex().flex_col().track_focus(&self.focus)
            .font_family("Segoe UI Variable Text").text_size(px(13.)).bg(p.background).text_color(p.text)
            .capture_key_down(cx.listener(Self::key))
            .child(div().flex_none().flex().flex_col().gap_1().px(px(16.)).py(px(12.))
                .border_b_1().border_color(p.line)
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).whitespace_normal().child(recipient))
                .child(div().text_size(px(12.)).text_color(p.muted).child(if self.draft.reselecting {
                    pick(
                        "仅发送本次勾选的文字和翻译指令。成功后更新勾选段的译文，手工译文可在对照中恢复。",
                        "Only checked text and instructions are sent. Successful results replace those translations. You can restore manual edits in Compare.",
                        "只傳送本次勾選的文字和翻譯指令。成功後更新勾選段的譯文，手動譯文可在對照中還原。",
                    )
                } else {
                    pick(
                        "仅发送勾选的文字和翻译指令，译为中文。校对不改变原文或历史索引。",
                        "Only checked text and instructions are sent for Chinese translation. The OCR and history index stay unchanged.",
                        "只傳送勾選的文字和翻譯指令，翻譯為中文。校對不會變更原文或歷史索引。",
                    )
                }))
                .when(omitted > 0, |v| v.child(div().text_color(p.muted)
                    .child(tr_format!("另有 {omitted} 段超出上限，保留原文", "{omitted} passages exceed the limit and stay local.", "另有 {omitted} 段超過上限，保留原文")))))
            .child(div().flex_1().min_h_0().child(content))
            .when(self.draft.preview.is_some() && self.draft.unchecked_edits(), |v| {
                v.child(div().flex_none().px(px(16.)).py(px(6.)).text_color(p.danger).child(pick(
                    "未勾选段落中的本次修改不会发送或保留。",
                    "Edits to unchecked passages will be discarded without sending.",
                    "未勾選段落中的本次修改不會傳送或保留。",
                )))
            })
            .when_some(self.error.clone(), |v, message| v.child(div().id("proof-error").role(Role::Status)
                .flex_none().px(px(16.)).py(px(6.)).text_color(p.danger).child(message)))
            .child(self.footer(p, cx))
    }
}
