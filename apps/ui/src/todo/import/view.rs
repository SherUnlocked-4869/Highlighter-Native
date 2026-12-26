use super::*;
mod tasks;
use gpui::Pixels;
use platform_win::locale::{pick, tr};

#[derive(Clone, Copy)]
struct Fit {
    narrow: bool,
    short: bool,
    review_rows: usize,
}

impl Fit {
    fn new(width: f32, height: f32) -> Self {
        Self {
            narrow: width < 430.,
            short: height < 360.,
            // Reserve the selected title and save controls even in Quick.
            review_rows: if height < 330. {
                1
            } else if height < 415. {
                2
            } else {
                3
            },
        }
    }

    fn padding(self) -> Pixels {
        px(if self.narrow { 10. } else { 16. })
    }

    fn head_height(self) -> Pixels {
        px(if self.short { 38. } else { 46. })
    }

    fn footer_padding(self) -> Pixels {
        px(if self.short { 5. } else { 10. })
    }
}

impl Import {
    fn mode_tabs(&self, fit: Fit, cx: &mut Context<Self>) -> Div {
        let c = colors();
        let choices = [
            (
                ImportMode::One,
                "存为一条",
                pick("一条", "One task", "一項"),
            ),
            (
                ImportMode::Split,
                "逐行拆分",
                pick("逐行", "Per line", "逐行"),
            ),
            (ImportMode::Chain, "按顺序做", pick("顺序", "Chain", "依序")),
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
                    .children(choices.into_iter().enumerate().map(
                        |(index, (mode, name, short))| {
                            let current = self.mode == mode;
                            tap(("conversion-mode", index), tr(name))
                                .flex_1()
                                .justify_center()
                                .when(fit.narrow, |d| d.px(px(3.)))
                                .aria_toggled(if current {
                                    Toggled::True
                                } else {
                                    Toggled::False
                                })
                                .when(current, |d| {
                                    d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                                })
                                .child(text(if fit.narrow { short } else { tr(name) }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mode = mode;
                                    this.changed(cx);
                                }))
                        },
                    )),
            )
            .child(
                div()
                    .text_color(rgb(c.secondary))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .child(tr(hint)),
            )
    }

    fn preview_row(&self, index: usize, fit: Fit, cx: &mut Context<Self>) -> Div {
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
                .when(!fit.narrow, |d| {
                    d.child(glyph("\u{e70f}", 12., rgb(c.secondary)))
                })
                .on_click(action(None)),
            )
            .child(small(("up-line", index), "上移", "\u{e74a}").map(|btn| {
                if index > 0 {
                    btn.on_click(action(Some(Edit::Up)))
                } else {
                    btn.invisible().tab_stop(false)
                }
            }))
            .child(small(("down-line", index), "下移", "\u{e74b}").map(|btn| {
                if index + 1 < self.draft.len() {
                    btn.on_click(action(Some(Edit::Down)))
                } else {
                    btn.invisible().tab_stop(false)
                }
            }))
            .child(
                button(("join-line", index), "并入上行", "")
                    .when(fit.narrow, |d| d.w(px(62.)).px_0().text_size(px(12.)))
                    .map(|btn| {
                        if index > 0 {
                            btn.on_click(action(Some(Edit::JoinPrevious)))
                        } else {
                            btn.invisible().tab_stop(false)
                        }
                    }),
            )
    }

    fn preview(&self, fit: Fit, cx: &mut Context<Self>) -> Div {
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
                        .map(|index| this.preview_row(index, fit, cx))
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
                    .child(bold(if fit.narrow {
                        format!("{keep} / {count}")
                    } else {
                        platform_win::tr_format!(
                            "已选 {keep} / {count} 行",
                            "{keep} of {count} lines selected",
                            "已選 {keep} / {count} 行"
                        )
                    }))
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
            .child(
                card()
                    .h(px(
                        count.min(if fit.short { 2 } else { 4 }) as f32 * 34. + 2.
                    ))
                    .child(list),
            )
    }

    fn destination(&self, fit: Fit, cx: &mut Context<Self>) -> Div {
        let c = colors();
        let name = self
            .lists
            .iter()
            .find(|item| item.id == self.list)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        let individual_dates = self.analysis.active().is_some();
        let fields = if fit.narrow {
            column().gap(px(6.))
        } else {
            row().gap(px(12.))
        };
        column()
            .gap(px(6.))
            .child(
                fields
                    .child(
                        column()
                            .flex_1()
                            .when(fit.narrow, |d| d.flex_none())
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
                    .when(!fit.narrow && !individual_dates, |d| {
                        d.child(planner::due_field(self.due, self.picker.is_some(), cx))
                    }),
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
            .when(fit.narrow && !individual_dates, |d| {
                d.child(planner::due_field(self.due, self.picker.is_some(), cx).flex_none())
            })
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(
                        check_button(
                            "conversion-today",
                            &agenda::plan_caption(self.plan_day),
                            self.plan,
                        )
                        .flex_none()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.plan ^= true;
                            cx.notify();
                        })),
                    )
                    .child(
                        check_button("conversion-star", "标星", self.star)
                            .flex_none()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.star ^= true;
                                cx.notify();
                            })),
                    ),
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

    fn body(&self, fit: Fit, cx: &mut Context<Self>) -> Div {
        if let Some(review) = self.analysis.active() {
            return self.review_body(review, fit, cx);
        }
        let has_row_choices = self.draft.len() > 1 || self.draft.selected() != self.draft.len();
        column()
            .flex_none()
            .gap(px(if fit.short { 7. } else { 11. }))
            .py(px(if fit.short { 5. } else { 12. }))
            .px(fit.padding())
            .child(
                column()
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(7.))
                            .when(!fit.narrow, |d| {
                                d.child(bold(tr("核对并编辑文字"))).child(fill())
                            })
                            .child(muted(tr("只保存勾选的内容"))),
                    )
                    .child(
                        div()
                            .debug_selector(|| "conversion-text".into())
                            .child(self.editor.clone()),
                    )
                    .when_some(self.reference.as_ref(), |d, reference| {
                        d.child(self.reference_row(reference, cx))
                    }),
            )
            .child(self.analysis_bar(fit, cx))
            .when(!self.analysis.at_source(), |d| {
                d.child(self.mode_tabs(fit, cx))
            })
            .when(has_row_choices, |d| d.child(self.preview(fit, cx)))
            .when(!self.analysis.at_source(), |d| {
                d.child(self.destination(fit, cx))
            })
    }
}

impl Render for Import {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = w.viewport_size();
        let width = if self.standalone {
            viewport.width.into()
        } else {
            layout(w).width - 20.
        };
        let fit = Fit::new(width, viewport.height.into());
        let c = colors();
        let review = self.analysis.active();
        let linking = review.is_some_and(|r| r.links.is_some());
        let back = self.analysis.at_source();
        let count = review.map_or_else(|| self.draft.count(self.mode), |r| r.board.tasks.len());
        let running = self.analysis.running();
        let label = if linking {
            tr("确定").into()
        } else if back {
            tr("返回清单").into()
        } else if self.busy {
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
            .px(fit.padding())
            .h(fit.head_height())
            .child(
                title
                    .debug_selector(|| "conversion-title".into())
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .h_full()
                    .when(self.standalone, |d| {
                        d.child(glyph("\u{e7c2}", 14., rgb(c.secondary)))
                    })
                    .child(glyph("\u{e73a}", 18., rgb(c.link)))
                    .child(bold(tr("转为待办")).text_size(px(16.)).flex_none())
                    .child(muted(tr(&self.source))),
            )
            .child(
                small("conversion-close", "关闭", "\u{e711}")
                    .track_focus(&self.close_focus)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if linking {
                            this.finish_links(false, w, cx)
                        } else {
                            this.cancel(cx)
                        }
                    })),
            );
        let foot = column()
            .id(("conversion-footer", self.list))
            .flex_none()
            .gap(px(if fit.short { 3. } else { 6. }))
            .px(fit.padding())
            .py(fit.footer_padding())
            .when(self.reassigned && self.error.is_none(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(c.warning))
                        .child(pick(
                            "原清单已删除，已改为未分类。请确认后创建。",
                            "List removed. Confirm Uncategorized or choose another list.",
                            "原清單已刪除，已改為未分類。請確認後建立。",
                        )),
                )
            })
            .when_some(self.error.as_ref(), |d, message| {
                d.child(
                    div()
                        .id("conversion-error")
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .max_h(px(if fit.short { 32. } else { 80. }))
                        .overflow_y_scroll()
                        .text_color(rgb(c.danger))
                        .child(message.clone()),
                )
            })
            .child(
                row()
                    .gap(px(7.))
                    .child(if fit.narrow {
                        fill()
                    } else {
                        muted("Ctrl + Enter").flex_1()
                    })
                    .child(
                        button("conversion-cancel", "取消", "").on_click(cx.listener(
                            move |this, _, w, cx| {
                                if linking {
                                    this.finish_links(false, w, cx)
                                } else {
                                    this.cancel(cx)
                                }
                            },
                        )),
                    )
                    .child(
                        primary("conversion-save", label, "")
                            .track_focus(&self.save_focus)
                            .when(
                                (!back && count == 0)
                                    || self.busy
                                    || running
                                    || self.analysis.replacing,
                                |d| d.opacity(0.55),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if linking {
                                    this.finish_links(true, w, cx);
                                } else if back && !this.analysis.replacing {
                                    this.show_source(false, w, cx);
                                } else {
                                    this.submit(cx);
                                }
                            })),
                    ),
            );
        let panel = column()
            .relative()
            .overflow_hidden()
            .size_full()
            .bg(rgb(c.surface))
            .when(!self.standalone, |d| {
                d.max_w(px(610.))
                    .max_h(px(if review.is_some() || self.draft.len() > 1 {
                        680.
                    } else {
                        558.
                    }))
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
                    .debug_selector(|| "conversion-body".into())
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(self.body(fit, cx)),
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
            .capture_key_down(cx.listener(|this, e, w, cx| {
                if planner::key(this, e, w, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(Self::key))
            // GPUI on Windows dispatches a caption press to the view first.
            // Consuming it here prevents DefWindowProc from starting the drag.
            .when(!self.standalone, |d| {
                d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            })
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(panel)
            .when_some(
                self.picker.as_ref().filter(|_| !self.suspended),
                |d, picker| d.child(picker.view(w, cx, None)),
            )
    }
}
