use super::*;
use review::{Review, RowEdit};
mod timing;

struct DestinationHint(String);
impl Render for DestinationHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        card()
            .max_w(px(380.))
            .p(px(9.))
            .shadow_md()
            .text_size(px(12.))
            .text_color(rgb(colors().ink))
            .child(self.0.clone())
    }
}

impl Import {
    pub(super) fn analysis_bar(&self, fit: Fit, cx: &Context<Self>) -> Div {
        let c = colors();
        let a = &self.analysis;
        let target = match &a.target {
            None => {
                return self.analysis_actions(
                    fit,
                    muted(tr("正在读取模型…"))
                        .id("analysis-loading")
                        .role(Role::Status),
                    None::<Div>,
                    cx,
                );
            }
            Some(Err(e)) => {
                return self.analysis_actions(
                    fit,
                    button("convert-reload-model", "重新读取模型", "\u{e72c}")
                        .on_click(cx.listener(|this, _, _, cx| this.reload_model(cx))),
                    Some(
                        div()
                            .id("analysis-unavailable")
                            .role(Role::Status)
                            .debug_selector(|| "analysis-unavailable".into())
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(c.warning))
                            .child(platform_win::locale::tr_error(e)),
                    ),
                    cx,
                );
            }
            Some(Ok(target)) => target,
        };
        let running = a.running();
        let caption = if running {
            "停止分析"
        } else if a.at_source() {
            "重新分析"
        } else {
            "AI 分析"
        };
        let button = button(
            "convert-analyze",
            caption,
            if running { "\u{e71a}" } else { "\u{e945}" },
        )
        .bg(rgb(c.selected))
        .text_color(rgb(c.selected_ink))
        .on_click(cx.listener(move |this, _, w, cx| {
            if running {
                this.stop_analysis(cx);
            } else {
                this.start_analysis(false, w, cx);
            }
        }));
        let name = &target.name;
        let model = &target.model;
        let address = target.document_address();
        let hint = platform_win::tr_format!(
            "发送勾选文字和本地日期、时间、星期\n{name} · {model}\n{address}",
            "Send checked text and the local date, time and weekday\n{name} · {model}\n{address}",
            "傳送勾選文字和本機日期、時間、星期\n{name} · {model}\n{address}"
        );
        self.analysis_actions(
            fit,
            button,
            Some(
                muted(if running {
                    platform_win::tr_format!(
                        "正在分析 · {model}",
                        "Analyzing · {model}",
                        "正在分析 · {model}"
                    )
                } else {
                    platform_win::tr_format!(
                        "勾选文字 → {name} · {model}",
                        "Checked text → {name} · {model}",
                        "勾選文字 → {name} · {model}"
                    )
                })
                .id("analysis-destination")
                .tooltip(move |_, cx| cx.new(|_| DestinationHint(hint.clone())).into()),
            ),
            cx,
        )
    }

    fn analysis_actions(
        &self,
        fit: Fit,
        action: impl IntoElement,
        info: Option<impl IntoElement>,
        cx: &Context<Self>,
    ) -> Div {
        let a = &self.analysis;
        let bar = row()
            .gap(px(6.))
            .child(action)
            .when(!a.at_source() && !a.running(), |d| {
                d.child(
                    button("manual-review", "手动整理", "")
                        .on_click(cx.listener(|this, _, w, cx| this.manual_review(w, cx))),
                )
            });
        let block = column().gap(px(4.));
        let mut block = match info {
            None => block.child(bar),
            Some(info) if fit.narrow || a.target.as_ref().is_some_and(Result::is_err) => {
                block.child(bar).child(info)
            }
            Some(info) => block.child(bar.child(div().min_w_0().flex_1().child(info))),
        };
        if a.replacing {
            block = block.child(
                column()
                    .gap(px(3.))
                    .p(px(6.))
                    .rounded(edge(6.))
                    .bg(rgb(colors().raised))
                    .child(
                        div()
                            .text_size(px(12.))
                            .child(tr("重新分析成功后会替换当前草稿，包括手动修改。")),
                    )
                    .child(
                        row()
                            .justify_end()
                            .gap(px(5.))
                            .child(
                                button("keep-analysis", "保留草稿", "")
                                    .on_click(cx.listener(|this, _, _, cx| this.stop_analysis(cx))),
                            )
                            .child(primary("replace-analysis", "分析并替换", "").on_click(
                                cx.listener(|this, _, w, cx| this.start_analysis(true, w, cx)),
                            )),
                    ),
            );
        }
        block
    }

    fn task_row(&self, i: usize, fit: Fit, cx: &Context<Self>) -> Div {
        let Some(review) = self.analysis.active() else {
            return div();
        };
        let Some(t) = review.board.tasks.get(i) else {
            return div();
        };
        let c = colors();
        let id = t.id;
        let title = review.caption(t);
        let checked = review.checked(id);
        let origin = review.origin(id);
        let warning = origin.map(|o| o.warning.as_str()).filter(|s| !s.is_empty());
        let notes = if t.notes.is_empty() {
            tr("无备注").to_owned()
        } else {
            t.notes.lines().next().unwrap_or_default().to_owned()
        };
        let due = t
            .due
            .map(editor::short_due)
            .or_else(|| {
                t.start.map(|v| {
                    let date = format_time(v);
                    platform_win::tr_format!("{date} 起", "From {date}", "{date} 起")
                })
            })
            .unwrap_or_else(|| tr("未设截止").to_owned());
        let link = review.dependencies(t);
        let active = review.index == i;
        let label = platform_win::tr_format!("编辑第 {} 项", "Edit task {}", "編輯第 {} 項", i + 1);
        let delete =
            platform_win::tr_format!("删除第 {} 项", "Delete task {}", "刪除第 {} 項", i + 1);
        let select =
            platform_win::tr_format!("选择第 {} 项", "Select task {}", "選擇第 {} 項", i + 1);
        row()
            .w_full()
            .h(px(51.))
            .gap(px(3.))
            .pr(px(3.))
            .when(active, |d| d.bg(rgb(c.selected)))
            .child(
                tap(("draft-check", id), select)
                    .flex_none()
                    .px_0()
                    .w(px(28.))
                    .justify_center()
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .child(glyph(
                        if checked { "\u{e73a}" } else { "\u{e739}" },
                        15.,
                        rgb(if checked { c.link } else { c.secondary }),
                    ))
                    .on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.edit_task(RowEdit::Check(id), w, cx)
                        }),
                    ),
            )
            .child(
                tap(("ai-row", id), label)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(6.))
                    .when(!checked, |d| d.text_color(rgb(c.secondary)))
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .child(
                        muted((i + 1).to_string())
                            .w(px(if i < 99 { 18. } else { 24. }))
                            .text_center()
                            .flex_none(),
                    )
                    .child(
                        column()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                row().gap(px(6.)).child(bold(title).flex_1()).child(
                                    muted(due)
                                        .flex_none()
                                        .when(fit.narrow, |d| d.text_size(px(10.)))
                                        .when(t.due.is_some(), |d| d.text_color(rgb(c.link))),
                                ),
                            )
                            .child(
                                row()
                                    .gap(px(7.))
                                    .when_some(origin, |d, o| {
                                        let line = o.line;
                                        d.child(
                                            muted(platform_win::tr_format!(
                                                "第 {line} 行",
                                                "Line {line}",
                                                "第 {line} 行"
                                            ))
                                            .flex_none(),
                                        )
                                    })
                                    .when(!t.deps.is_empty() && warning.is_none(), |d| {
                                        d.child(
                                            muted(link)
                                                .max_w(gpui::relative(0.56))
                                                .text_color(rgb(c.link)),
                                        )
                                    })
                                    .child(if let Some(message) = warning {
                                        muted(message).flex_1().text_color(rgb(c.warning))
                                    } else {
                                        muted(notes).flex_1()
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.edit_task(RowEdit::Select(id), w, cx)
                    })),
            )
            .child(
                tap(("remove-ai-row", id), delete)
                    .flex_none()
                    .size(px(27.))
                    .justify_center()
                    .px_0()
                    .child(glyph("\u{e74d}", 13., rgb(c.secondary)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.edit_task(RowEdit::Delete(id), w, cx)
                    })),
            )
    }

    fn task_list(&self, review: &Review, fit: Fit, cx: &Context<Self>) -> Div {
        let weak = cx.weak_entity();
        let len = review.board.tasks.len();
        let list = gpui::uniform_list("extracted-tasks", len, move |range, _, cx| {
            weak.update(cx, |this, cx| {
                range.map(|i| this.task_row(i, fit, cx)).collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .track_scroll(&review.scroll)
        .size_full();
        card()
            .flex_none()
            .h(px((len.min(fit.review_rows) * 51 + 2) as f32))
            // Keep wheel momentum inside a long preview. Otherwise a
            // fling to the last row can also scroll the list off the form.
            .when(len > fit.review_rows, |d| {
                d.on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .child(list)
    }

    fn link_choice(&self, index: usize, cx: &Context<Self>) -> Div {
        let Some(r) = self.analysis.active() else {
            return div();
        };
        let Some(&i) = r.links.as_ref().and_then(|l| l.candidates.get(index)) else {
            return div();
        };
        let Some(t) = r.board.tasks.get(i) else {
            return div();
        };
        let id = t.id;
        let mut caption = format!("{} · {}", i + 1, r.caption(t));
        if !r.checked(id) {
            caption.push_str(pick(" · 未勾选", " · Not selected", " · 未勾選"));
        }
        let active = r.current().is_some_and(|t| t.deps.contains(&id));
        div().h(px(32.)).child(
            choice(("draft-link", id), caption, active)
                .h_full()
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_link(id, cx))),
        )
    }

    fn link_editor(&self, r: &Review, fit: Fit, cx: &Context<Self>) -> Div {
        let (Some(current), Some(links)) = (r.current(), &r.links) else {
            return div();
        };
        let title = r.caption(current);
        let count = current.deps.len();
        let mut body = column()
            .flex_1()
            .gap(px(if fit.short { 4. } else { 8. }))
            .py(px(if fit.short { 4. } else { 9. }))
            .px(fit.padding())
            .child(
                row()
                    .flex_none()
                    .gap(px(8.))
                    .child(bold(tr("选择前置任务")).flex_none())
                    .child(text(title).flex_1()),
            )
            .child(
                muted(platform_win::tr_format!(
                    "已选 {count} 项 · 全部完成后才可开始",
                    "{count} selected · Finish all prerequisites before starting",
                    "已選 {count} 項 · 全部完成後才可開始"
                ))
                .flex_none(),
            );
        if r.board.tasks.len() == 1 {
            return body.child(muted(tr("新增其他待办后即可添加关系。")));
        }
        if let Some(search) = &links.search {
            body = body.child(
                div()
                    .flex_none()
                    .debug_selector(|| "draft-link-search".into())
                    .child(search.clone()),
            );
        }
        let n = links.candidates.len();
        if n == 0 {
            return body
                .child(muted(tr("没有匹配的任务")).debug_selector(|| "draft-link-empty".into()));
        }
        let weak = cx.weak_entity();
        let list = gpui::uniform_list("draft-links", n, move |range, _, cx| {
            weak.update(cx, |this, cx| {
                range.map(|i| this.link_choice(i, cx)).collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .track_scroll(&links.scroll)
        .size_full();
        body.child(
            div()
                .flex_1()
                .min_h_0()
                .debug_selector(|| "draft-links".into())
                .child(list),
        )
    }

    fn task_fields(&self, r: &Review, t: &Task, fit: Fit, cx: &Context<Self>) -> Div {
        let c = colors();
        let links =
            column()
                .flex_1()
                .gap(px(5.))
                .child(muted(tr("添加关系")))
                .child(
                    tap("draft-relations", tr("添加关系"))
                        .w_full()
                        .bg(rgb(c.canvas))
                        .border_color(rgb(c.divider))
                        .child(text(r.dependencies(t)).flex_1().text_color(rgb(
                            if t.deps.is_empty() {
                                c.secondary
                            } else {
                                c.link
                            },
                        )))
                        .child(glyph("\u{e76c}", 10., rgb(c.secondary)))
                        .on_click(cx.listener(|this, _, w, cx| this.open_links(w, cx))),
                );
        let start_open = self
            .picker
            .as_ref()
            .and_then(planner::Picker::start_id)
            .is_some();
        let due = planner::due_field(t.due, self.picker.is_some() && !start_open, cx);
        let dates = if r.show_start {
            let start = planner::start_field(t, start_open, cx);
            let fields = if fit.narrow {
                column()
                    .gap(px(6.))
                    .child(start.flex_none())
                    .child(due.flex_none())
            } else {
                row().items_start().gap(px(12.)).child(start).child(due)
            };
            column().gap(px(6.)).child(fields).child(links.flex_none())
        } else if fit.narrow {
            column()
                .gap(px(6.))
                .child(due.flex_none())
                .child(links.flex_none())
        } else {
            row().items_start().gap(px(12.)).child(due).child(links)
        };
        column()
            .gap(px(6.))
            .child(
                tag("任务标题", &r.title)
                    .flex_none()
                    .debug_selector(|| "ai-title".into()),
            )
            .child(
                tag("备注", &r.notes)
                    .flex_none()
                    .debug_selector(|| "ai-notes".into()),
            )
            .child(dates)
            .when_some(self.time_review(r, t, cx), |d, proof| d.child(proof))
    }

    pub(super) fn review_body(&self, r: &Review, fit: Fit, cx: &mut Context<Self>) -> Div {
        let mut body = column()
            .flex_none()
            .gap(px(8.))
            .py(px(9.))
            .px(fit.padding());
        if r.links.is_some() {
            return self.link_editor(r, fit, cx);
        }
        let n = r.board.tasks.len();
        let checked = r.selected_count();
        let summary = if r.is_file() || checked != n {
            platform_win::tr_format!(
                "已选 {checked} / {n} 项",
                "{checked} of {n} selected",
                "已選 {checked} / {n} 項"
            )
        } else {
            let count: usize = r.board.tasks.iter().map(|t| t.deps.len()).sum();
            platform_win::tr_format!(
                "{n} 项 · {count} 条关系",
                "{n} tasks · {count} links",
                "{n} 項 · {count} 條關係"
            )
        };
        body = body
            .child(
                row()
                    .gap(px(4.))
                    .when(!r.is_file(), |d| {
                        d.child(
                            button("show-source", "核对原文", "\u{e72b}").on_click(
                                cx.listener(|this, _, w, cx| this.show_source(true, w, cx)),
                            ),
                        )
                    })
                    .child(muted(summary).flex_1())
                    .when_some(r.next_warning(), |d, (n, id)| {
                        let hint = pick("查看原文件提示", "Review file warnings", "查看原始檔提示");
                        let caption = if fit.narrow {
                            n.to_string()
                        } else {
                            platform_win::tr_format!(
                                "原文件提示 {n}",
                                "File warnings ({n})",
                                "原始檔提示 {n}"
                            )
                        };
                        d.child(
                            tap("next-file-warning", hint)
                                .flex_none()
                                .text_color(rgb(colors().warning))
                                .child(glyph("\u{e7ba}", 14., rgb(colors().warning)))
                                .child(text(caption))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.edit_task(RowEdit::Select(id), w, cx)
                                })),
                        )
                    })
                    .child(
                        button("new-draft-task", "新增待办", "\u{e710}")
                            .text_color(rgb(colors().link))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.edit_task(RowEdit::Add, w, cx)),
                            ),
                    ),
            )
            .when(r.local_suggestions, |d| {
                d.child(
                    div()
                        .id("notice-drafts")
                        .role(Role::Status)
                        .debug_selector(|| "local-notice-drafts".into())
                        .text_color(rgb(colors().link))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(tr(
                            "AI 返回空清单。以下是根据停服时段在本机整理的建议，请核对后创建。",
                        )),
                )
            })
            .when_some(r.file_notice(), |d, msg| {
                d.child(
                    div()
                        .debug_selector(|| "file-notice".into())
                        .text_color(rgb(colors().secondary))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(msg.to_owned()),
                )
            })
            .when_some(r.notice.as_ref(), |d, msg| d.child(muted(msg.clone())));
        if let Some(t) = r.current() {
            body = body
                .child(self.task_list(r, fit, cx))
                .when_some(
                    r.origin(t.id).filter(|o| !o.warning.is_empty()),
                    |d, origin| {
                        let line = origin.line;
                        let warning = &origin.warning;
                        d.child(
                            div()
                                .debug_selector(|| "file-warning".into())
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(colors().warning))
                                .child(platform_win::tr_format!(
                                    "原文件第 {line} 行 · {warning}",
                                    "Source line {line} · {warning}",
                                    "原始檔第 {line} 行 · {warning}"
                                )),
                        )
                    },
                )
                .child(self.task_fields(r, t, fit, cx));
        } else {
            body = body.child(
                muted(tr("暂无待办，可点击“新增待办”。"))
                    .py(px(18.))
                    .text_center(),
            );
        }
        body.child(line())
            .child(self.destination(fit, cx))
            .when_some(self.reference.as_ref(), |d, r| {
                d.child(self.reference_row(r, cx))
            })
    }
}
