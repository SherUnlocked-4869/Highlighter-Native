use super::*;
use platform_win::locale::tr;

impl Import {
    fn mode_tabs(&self, cx: &mut Context<Self>) -> Div {
        let c = colors();
        let choices = [
            (ImportMode::One, "存为一条"),
            (ImportMode::Split, "逐行拆分"),
            (ImportMode::Chain, "按顺序做"),
        ];
        let hint = match self.mode {
            ImportMode::One => "首行作为标题，余下内容放进备注。",
            ImportMode::Split => "每个勾选行创建一项，空行自动跳过。",
            ImportMode::Chain => "按勾选行串联，完成上一步再做下一步。",
        };
        column()
            .gap(px(5.))
            .child(
                row()
                    .p(px(3.))
                    .rounded(edge(8.))
                    .bg(rgb(c.canvas))
                    .children(
                        choices
                            .into_iter()
                            .enumerate()
                            .map(|(index, (mode, name))| {
                                let current = self.mode == mode;
                                tap(("conversion-mode", index), tr(name))
                                    .flex_1()
                                    .justify_center()
                                    .aria_toggled(if current {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    })
                                    .when(current, |d| {
                                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                                    })
                                    .child(text(tr(name)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.mode = mode;
                                        this.changed(cx);
                                    }))
                            }),
                    ),
            )
            .child(muted(tr(hint)))
    }

    fn preview_row(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let Some((label, keep, _)) = self.draft.row(index) else {
            return div();
        };
        let c = colors();
        let ink = if keep { c.ink } else { c.secondary };
        let version = self.version;
        let action = |op| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, w, cx| {
                if this.version == version {
                    this.edit(index, op, w, cx);
                }
            })
        };
        let item = label.trim().to_owned();
        row()
            .w_full()
            .h(px(34.))
            .gap(px(3.))
            .px(px(3.))
            .child(
                tap(
                    ("check-line", index),
                    platform_win::tr_format!(
                        "选择第 {} 行",
                        "Select line {}",
                        "選擇第 {} 行",
                        index + 1
                    ),
                )
                .justify_center()
                .px_0()
                .w(px(28.))
                .flex_none()
                .aria_toggled(if keep { Toggled::True } else { Toggled::False })
                .child(glyph(
                    if keep { "\u{e73a}" } else { "\u{e739}" },
                    15.,
                    rgb(if keep { c.link } else { ink }),
                ))
                .on_click(action(Some(Edit::Check))),
            )
            .child(
                tap(
                    ("edit-line", index),
                    platform_win::tr_format!(
                        "编辑第 {} 行",
                        "Edit line {}",
                        "編輯第 {} 行",
                        index + 1
                    ),
                )
                .flex_1()
                .px(px(3.))
                .child(muted((index + 1).to_string()).flex_none())
                .child(text(item).flex_1().text_color(rgb(ink)))
                .child(glyph("\u{e70f}", 12., rgb(c.secondary)))
                .on_click(action(None)),
            )
            .child(small(("up-line", index), "上移", "\u{e74a}").map(|btn| {
                if index > 0 {
                    btn.on_click(action(Some(Edit::Up)))
                } else {
                    btn.invisible()
                }
            }))
            .child(small(("down-line", index), "下移", "\u{e74b}").map(|btn| {
                if index + 1 < self.draft.len() {
                    btn.on_click(action(Some(Edit::Down)))
                } else {
                    btn.invisible()
                }
            }))
            .child(button(("join-line", index), "并入上行", "").map(|btn| {
                if index > 0 {
                    btn.on_click(action(Some(Edit::JoinPrevious)))
                } else {
                    btn.invisible()
                }
            }))
    }

    fn preview(&self, cx: &mut Context<Self>) -> Div {
        let count = self.draft.len();
        let keep = self.draft.selected();
        let all = keep == count;
        let weak = cx.weak_entity();
        let list = gpui::uniform_list(
            ("conversion-rows", self.version),
            count,
            move |range, _, cx| {
                weak.update(cx, |this, cx| {
                    range
                        .map(|index| this.preview_row(index, cx))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            },
        )
        .track_scroll(&self.rows_scroll)
        .size_full();
        column()
            .gap(px(2.))
            .child(
                row()
                    .gap(px(5.))
                    .child(bold(platform_win::tr_format!(
                        "已选 {keep} / {count} 行",
                        "{keep} of {count} lines selected",
                        "已選 {keep} / {count} 行"
                    )))
                    .child(fill())
                    .child(
                        button("check-all-lines", if all { "全不选" } else { "全选" }, "")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.editing(cx) {
                                    return;
                                }
                                this.draft.select_all(!all);
                                this.changed(cx);
                            })),
                    ),
            )
            .child(card().h(px(count.min(4) as f32 * 34. + 2.)).child(list))
    }

    fn destination(&self, cx: &mut Context<Self>) -> Div {
        let c = colors();
        let name = self
            .lists
            .iter()
            .find(|item| item.id == self.list)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        column()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(12.))
                    .child(
                        column()
                            .flex_1()
                            .gap(px(5.))
                            .child(muted(tr("所属清单")))
                            .child(
                                tap("target-list", tr("所属清单"))
                                    .bg(rgb(c.canvas))
                                    .child(text(name).flex_1())
                                    .child(glyph("\u{e70d}", 12., rgb(c.secondary)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.list_open ^= true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(tag("截止日期", &self.date)),
            )
            .when(self.list_open, |d| {
                d.child(
                    column()
                        .id("choose-list")
                        .max_h(px(134.))
                        .overflow_y_scroll()
                        .children(self.lists.iter().map(|item| {
                            let id = item.id;
                            choice(("conversion-list", id), item.name.clone(), id == self.list)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.list = id;
                                    this.reassigned = false;
                                    this.list_open = false;
                                    this.changed(cx);
                                }))
                        })),
                )
            })
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        check_button("conversion-today", "加入今天", self.plan).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.plan ^= true;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(check_button("conversion-star", "标星", self.star).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.star ^= true;
                            cx.notify();
                        }),
                    )),
            )
    }

    fn reference_row(&self, reference: &Reference, cx: &mut Context<Self>) -> Div {
        let (caption, description) = match reference.kind.as_str() {
            "网址" => ("保留原地址", reference.target.clone()),
            "文件" => ("关联文件", reference.target.clone()),
            "截图历史" => ("关联截图", tr("仅保存引用，不复制图片").into()),
            "录屏标记" => {
                let ms = reference.offset_ms.unwrap_or_default();
                (
                    "关联标记",
                    format!(
                        "{:02}:{:02}:{:02}.{:03} · {}",
                        ms / 3_600_000,
                        ms / 60_000 % 60,
                        ms / 1_000 % 60,
                        ms % 1_000,
                        tr("仅保存引用")
                    ),
                )
            }
            _ => ("关联来源", reference.kind.clone()),
        };
        row()
            .gap(px(4.))
            .child(
                check_button("conversion-link", caption, self.attach)
                    .flex_none()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.attach ^= true;
                        cx.notify();
                    })),
            )
            .child(muted(description).flex_1())
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let has_row_choices = self.draft.len() > 1 || self.draft.selected() != self.draft.len();
        column()
            .flex_none()
            .gap(px(11.))
            .py(px(12.))
            .px(px(16.))
            .child(
                column()
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(bold(tr("核对并编辑文字")))
                            .child(fill())
                            .child(muted(tr("只保存勾选的内容"))),
                    )
                    .child(self.editor.clone())
                    .when_some(self.reference.as_ref(), |d, reference| {
                        d.child(self.reference_row(reference, cx))
                    }),
            )
            .child(self.mode_tabs(cx))
            .when(has_row_choices, |d| d.child(self.preview(cx)))
            .child(self.destination(cx))
    }
}

impl Render for Import {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors();
        let count = self.draft.count(self.mode);
        let label = if self.busy {
            tr("正在保存…").into()
        } else {
            platform_win::tr_format!("创建 {count} 项", "Create ({count})", "建立 {count} 項")
        };
        let title = if self.standalone {
            window_frame::title_region()
        } else {
            div()
        };
        let head = row()
            .flex_none()
            .gap(px(8.))
            .px(px(16.))
            .h(px(46.))
            .child(
                title
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .h_full()
                    .child(glyph("\u{e73a}", 18., rgb(c.link)))
                    .child(bold(tr("转为待办")).text_size(px(16.)))
                    .child(muted(tr(&self.source))),
            )
            .child(
                small("conversion-close", "关闭", "\u{e711}")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            );
        let foot = column()
            .id(("conversion-footer", self.list))
            .flex_none()
            .gap(px(6.))
            .px(px(16.))
            .py(px(10.))
            .when(self.reassigned && self.error.is_none(), |d| {
                d.child(div().text_size(px(12.)).text_color(rgb(c.warning)).child(
                    platform_win::locale::pick(
                        "原清单已删除，已改为收件箱。请确认后创建。",
                        "List removed. Confirm Inbox or choose another list.",
                        "原清單已刪除，已改為收件匣。請確認後建立。",
                    ),
                ))
            })
            .when_some(self.error.as_ref(), |d, message| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(c.danger))
                        .child(message.clone()),
                )
            })
            .child(
                row()
                    .gap(px(7.))
                    .child(muted("Ctrl + Enter").flex_1())
                    .child(
                        button("conversion-cancel", "取消", "")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        primary("conversion-save", label, "")
                            .when(count == 0 || self.busy, |d| d.opacity(0.6))
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            );
        let panel = column()
            .relative()
            .overflow_hidden()
            .size_full()
            .bg(rgb(c.surface))
            .when(!self.standalone, |d| {
                d.max_w(px(610.))
                    .max_h(px(if self.draft.len() > 1 { 645. } else { 480. }))
                    .rounded(edge(12.))
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(c.divider))
            })
            .child(head)
            .child(line())
            .child(
                div()
                    .id("conversion-body")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(self.body(cx)),
            )
            .child(line())
            .child(foot)
            .when(self.busy, |d| d.child(div().absolute().inset_0().occlude()));
        let root = if self.standalone {
            div().absolute().inset_0().occlude()
        } else {
            veil().p(px(10.))
        };
        root.id("conversion")
            .role(Role::Dialog)
            .aria_label(tr("转为待办"))
            .tab_group()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(rgb(c.ink))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(panel)
    }
}
