use super::*;
use platform_win::locale::tr;

impl Page {
    fn header(&self, l: Layout, cx: &Context<Self>) -> Div {
        let date = format_day(day(self.at));
        let weekday =
            ["四", "五", "六", "日", "一", "二", "三"][day(self.at).rem_euclid(7) as usize];
        let date = platform_win::tr_format!(
            "{}月{}日 星期{weekday}",
            "{}/{}",
            "{}月{}日 星期{weekday}",
            date[5..7].trim_start_matches('0'),
            date[8..].trim_start_matches('0')
        );
        let c = colors();
        row()
            .w_full()
            .flex_none()
            .gap(px(8.))
            .py(px(if l.dense { 8. } else { 13. }))
            .child(bold(tr("待办清单")).text_size(px(if l.narrow { 20. } else { 22. })))
            .when(l.width > 900., |d| d.child(muted(date)))
            .child(fill())
            .child(self.toolbar(cx))
            .child(
                button(
                    "todo-agenda",
                    if self.agenda.open { "列表" } else { "日历" },
                    if self.agenda.open {
                        "\u{e8fd}"
                    } else {
                        "\u{e787}"
                    },
                )
                .when(self.agenda.open, |d| {
                    d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                })
                .on_click(cx.listener(|this, _, w, cx| this.toggle_agenda(w, cx))),
            )
            .child(
                (if l.narrow {
                    small_if("todo-widget", "桌面小窗", "\u{e8a7}", !self.widget.opening)
                } else {
                    button_if("todo-widget", "桌面小窗", "\u{e8a7}", !self.widget.opening)
                })
                .text_color(rgb(c.secondary))
                .when(!self.widget.opening, |d| d.on_click(cx.listener(|this, _, w, cx| this.open_widget(w, cx)))),
            )
            .child(
                self.menu_trigger(
                    button("todo-convert", "转为待办", "\u{e8d2}")
                        .bg(rgb(c.surface))
                        .border_color(rgb(c.divider)),
                    Menu::Convert,
                    cx,
                ),
            )
            .child(
                primary("todo-create", "新建待办", "\u{e710}")
                    .when(!l.narrow, |d| {
                        d.child(
                            text("N")
                                .text_size(px(11.))
                                .px(px(4.))
                                .rounded(edge(3.))
                                .border_1()
                                .border_color(rgb(c.on_primary).alpha(0.4)),
                        )
                    })
                    .on_click(
                        cx.listener(|this, _, w, cx| this.open_dialog(Dialog::Compose, w, cx)),
                    ),
            )
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(3.))
            .flex_none()
            .child(
                self.form.list_picker.icon_button(
                    "todo-sort",
                    "排序",
                    "\u{e8cb}",
                    [
                        (Sort::Due, "按截止时间"),
                        (Sort::List, "按清单"),
                        (Sort::Star, "星标优先"),
                        (Sort::Manual, "手动排序"),
                    ],
                    self.sort,
                    cx,
                    |this, sort, cx| {
                        this.sort = sort;
                        this.rows.folded.clear();
                        this.refresh(false, cx);
                    },
                ).debug_selector(|| "排序".into()),
            )
            .child(
                self.menu_trigger(
                    small("todo-menu", "更多操作", "\u{e712}").tooltip(|_, cx| {
                        cx.new(|_| crate::panel_chrome::Hint(tr("更多操作"))).into()
                    }),
                    Menu::Options,
                    cx,
                ),
            )
    }

    pub(super) fn inline(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let raw = self.inline.read(cx).query();
        let preview = self.inline_preview.current(raw);
        column()
            .flex_none()
            .pt(px(5.))
            .pb(px(9.))
            .gap(px(4.))
            .when_some(preview, |d, s| {
                d.child(
                    row()
                        .gap(px(6.))
                        .px(px(5.))
                        .child(
                            muted(editor::suggestion_label(s, now()))
                                .flex_1()
                                .text_color(rgb(c.link)),
                        )
                        .child(small("ignore-inline", "保留原文", "\u{e711}").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.inline_preview.dismiss();
                                cx.notify();
                            }),
                        )),
                )
            })
            .child(
                row()
                    .gap(px(6.))
                    .pl(px(7.))
                    .pr(px(3.))
                    .py(px(3.))
                    .bg(rgb(c.canvas))
                    .border_1()
                    .border_color(rgb(c.divider))
                    .rounded(edge(7.))
                    .child(glyph("\u{e710}", 13., rgb(c.link)))
                    .child(div().flex_1().min_w_0().child(self.inline.clone()))
                    .child(
                        primary(
                            "todo-add-inline",
                            if editor::needs_review(raw) {
                                "整理"
                            } else {
                                "添加"
                            },
                            "\u{e751}",
                        )
                        .px(px(7.))
                        .on_click(cx.listener(|this, _, w, cx| this.submit_inline(w, cx))),
                    ),
            )
    }

    fn multi_bar(&self, cx: &Context<Self>) -> Div {
        let n = self.checked.len();
        row()
            .flex_none()
            .py(px(4.))
            .gap(px(3.))
            .child(
                check_button(
                    "task-select-all",
                    if !self
                        .rows
                        .folded
                        .iter()
                        .any(|group| matches!(group, timeline::Group::Primary(_)))
                    {
                        "全选"
                    } else {
                        platform_win::locale::pick(
                            "全选（含折叠）",
                            "All incl. collapsed",
                            "全選（含摺疊）",
                        )
                    },
                    n > 0 && self.rows.ids.len() == n,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.rows.ids.len() == this.checked.len() {
                        this.checked.clear();
                    } else {
                        this.checked.extend(this.rows.ids.iter().copied());
                    }
                    cx.notify();
                })),
            )
            .child(muted(platform_win::tr_format!(
                "已选 {n} 项",
                "{n} selected",
                "已選 {n} 項"
            )))
            .child(fill())
            .child(
                button("todo-multi-cancel", "取消", "").on_click(cx.listener(|this, _, _, cx| {
                    this.set_multi(false, cx);
                })),
            )
            .child(
                if n == 0 {
                    home::action_button("todo-batch", tr("批量整理").into(), false, false)
                        .debug_selector(|| tr("批量整理").into())
                        .px(px(11.))
                } else {
                    primary("todo-batch", "批量整理", "").on_click(cx.listener(|this, _, w, cx| {
                        if !this.checked.is_empty() {
                            this.open_dialog(Dialog::Batch, w, cx);
                        }
                    }))
                },
            )
    }

    fn status(&self, l: Layout, width: f32, cx: &Context<Self>) -> Div {
        let footer = row()
            .flex_none()
            .py(px(if l.dense { 3. } else { 6. }))
            .gap(px(3.))
            .text_size(px(12.));
        let c = colors();
        footer
            .child(
                button("daily-review", "今日完成", "\u{e73e}")
                    .h(px(27.))
                    .text_color(rgb(c.success))
                    .child(text(platform_win::tr_format!(
                        "{} 项",
                        "{}",
                        "{} 項",
                        self.rows.today_done
                    )))
                    .tooltip(|_, cx| {
                        cx.new(|_| crate::panel_chrome::Hint(tr("查看今天全部清单的完成明细")))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.today_completions(w, cx))),
            )
            .child(fill())
            .child(self.quick_filters(width, cx))
            .when_some(
                self.smart
                    .and_then(|id| self.board.smart_lists.iter().find(|s| s.id == id)),
                |d, list| {
                    let id = list.id;
                    d.child(
                        tap("smart-active", tr("编辑智能清单"))
                            .max_w(px(150.))
                            .h(px(26.))
                            .text_color(rgb(c.link))
                            .child(text(list.name.clone()))
                            .child(glyph("\u{e70f}", 11., rgb(c.link)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_dialog(Dialog::Smart(id), w, cx)
                            })),
                    )
                },
            )
            .when(self.undo.is_some(), |d| {
                d.child(
                    small("todo-undo", "撤销上次操作", "\u{e7a7}")
                        .size(px(27.))
                        .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                )
            })
    }

    fn main_page(&mut self, w: &Window, cx: &mut Context<Self>) -> Div {
        let l = layout(w);
        if let Some(g) = &self.graph {
            return self.graph_view(g, l, w, cx);
        }
        let selected = self.selected.and_then(|id| self.rows.task(&self.board, id));
        let tasks = if self.agenda.open {
            self.agenda_view(l, w, cx)
        } else {
            let mut tasks = card().flex_1().h_full().px(px(9.));
            if self.multi {
                tasks = tasks.child(self.multi_bar(cx));
            }
            tasks = tasks.child(self.list_view(cx));
            if !self.multi && !matches!(self.view, View::Trash | View::Done | View::Wait) {
                tasks = tasks.child(self.inline(cx));
            }
            tasks
        };
        let mut area = row()
            .debug_selector(|| "todo-task-area".into())
            .flex_1()
            .relative()
            .min_h_0()
            .gap(px(10.))
            .mt(px(8.))
            .child(tasks);
        if let Some(task) = selected {
            let detail = self.detail(task, cx).w(px(l.detail)).h_full().flex_none();
            area = if l.split && !self.agenda.open {
                area.child(detail)
            } else {
                area.child(veil().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.selected = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ))
                .child(detail.absolute().right_0().top_0().occlude().shadow_lg())
            };
        }
        let rail = self.rail_width(l);
        let width = l.width - if rail > 0. { rail + 12. } else { 0. };
        let content = column()
            .flex_1()
            .h_full()
            .child(self.queries(width, cx))
            .when(self.agenda.open, |d| {
                d.child(self.agenda_bar(l, cx).mt(px(6.)))
            })
            .child(area)
            .child(self.status(l, width, cx));
        column().size_full().child(self.header(l, cx)).child(
            row()
                .flex_1()
                .min_h_0()
                .gap(px(12.))
                .when(rail > 0., |d| d.child(self.navigation(rail, cx)))
                .child(content),
        )
    }

    pub(super) fn error_bar(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        div().child(
            row()
                .id("todo-error")
                .role(Role::Status)
                .gap(px(6.))
                .w_full()
                .flex_none()
                .px(px(8.))
                .py(px(5.))
                .bg(rgb(c.danger_soft))
                .rounded(edge(6.))
                .text_color(rgb(c.danger))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(platform_win::locale::tr_error(
                            self.error.as_deref().unwrap_or_default(),
                        )),
                )
                .when(!self.loaded, |d| {
                    d.child(
                        button("todo-retry", "重试", "")
                            .on_click(cx.listener(|this, _, w, cx| this.load(w, cx))),
                    )
                })
                .child(
                    small("todo-error-close", "关闭提示", "\u{e711}").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    fn discard_box(&self, cx: &Context<Self>) -> Div {
        veil().flex().items_center().justify_center().child(
            card()
                .occlude()
                .w(px(332.))
                .max_w_full()
                .p(px(16.))
                .gap(px(12.))
                .child(bold(tr("放弃未保存的内容？")).text_size(px(16.)))
                .child(div().child(tr("当前草稿还没有保存。放弃后无法恢复。")))
                .child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            button("discard-todo", "放弃草稿", "")
                                .track_focus(&self.drop_focus)
                                .text_color(rgb(colors().danger))
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.discard_changes(w, cx)),
                                ),
                        )
                        .child(
                            primary("keep-todo", "继续编辑", "")
                                .track_focus(&self.keep_focus)
                                .on_click(cx.listener(|this, _, w, cx| this.keep_draft(w, cx))),
                        ),
                ),
        )
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors();
        self.rows.prepare_links(&self.board, self.selected);
        let standalone = self.surface != Surface::Main;
        let mut root = column()
            .id("todo")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .text_size(px(13.))
            .text_color(rgb(c.ink))
            .font_family("Segoe UI Variable Text")
            .when(standalone, |d| {
                d.bg(rgb(c.surface).alpha(self.widget.alpha()))
                    .capture_key_down(cx.listener(|this, e, w, cx| {
                        if this.handle_key(e, w, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .on_key_down(|e, w, cx| {
                        if e.keystroke.key == "tab" {
                            if e.keystroke.modifiers.shift {
                                w.focus_prev(cx);
                            } else {
                                w.focus_next(cx);
                            }
                            cx.stop_propagation();
                        }
                    })
            });
        if self.error.is_some() && !self.modal() {
            root = root.child(self.error_bar(cx));
        }
        root = match self.surface {
            Surface::Main => root.child(self.main_page(w, cx)),
            Surface::Widget if self.editor.is_some() => root,
            Surface::Widget => root.child(self.widget(w, cx)),
            Surface::Quick(_) if self.standalone_success => root.child(self.import_status(cx)),
            Surface::Quick(_) => root,
            Surface::Import if self.editor.is_some() => root,
            Surface::Import => root.child(self.import_status(cx)),
        };
        if !self.modal()
            && !self.widget.folded()
            && !self.widget.settings
            && self.message.is_some()
            && !self.standalone_success
            && self.surface != Surface::Import
        {
            let y = if self.surface == Surface::Widget {
                55.
            } else {
                87.
            };
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(y))
                    .left(px(10.))
                    .max_w(w.viewport_size().width - px(32.))
                    .id("todo-receipt")
                    .role(Role::Status)
                    .occlude()
                    .shadow_md()
                    .rounded(edge(7.))
                    .px(px(10.))
                    .py(px(5.))
                    .bg(rgb(c.surface))
                    .border_1()
                    .border_color(rgb(c.divider))
                    .gap(px(7.))
                    .child(glyph("\u{e73e}", 12., rgb(c.success)))
                    .child(text(platform_win::locale::tr_error(
                        self.message.as_deref().unwrap_or_default(),
                    )))
                    .when_some(
                        self.completed_target.filter(|_| self.graph.is_none()),
                        |d, id| {
                            d.child(
                                button("show-completed-task", "查看任务", "")
                                    .text_color(rgb(c.link))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.toast = None;
                                        this.message = None;
                                        this.completed_target = None;
                                        this.open_task(id, w, cx);
                                    })),
                            )
                        },
                    )
                    .when(self.undo.is_some(), |d| {
                        d.child(
                            button("undo-toast", "撤销", "")
                                .text_color(rgb(c.link))
                                .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                        )
                    }),
            );
        }
        if let Some(dialog) = self.dialog
            && !matches!(dialog, Dialog::When(_))
            && self.editor.is_none()
        {
            root = root.child(self.dialog_view(dialog, w, cx));
        }
        if !self.form.list_picker.expanded("query-tag") {
            self.menu_tags = None;
        }
        if let Some(menu) = self.menu {
            root = root.child(self.menu_view(menu, w, cx));
        }
        if let Some(picker) = &self.form.picker
            && self.editor.is_none()
            && self.discard.is_none()
            && !self.saving
        {
            let error = self
                .error
                .as_deref()
                .filter(|_| matches!(self.dialog, Some(Dialog::When(_))));
            root = root.child(picker.view(w, cx, error));
        }
        if let Some(editor) = &self.editor {
            root = root.child(editor.clone());
        }
        if let Some(preview) = &self.source_preview {
            root = root.child(preview.clone());
        }
        if self.file_import.is_some() {
            root = root.child(
                veil().flex().justify_center().items_center().child(
                    card().px(px(16.)).py(px(8.)).child(
                        row()
                            .gap(px(10.))
                            .child(text(tr("正在读取待办文件…")))
                            .child(button("cancel-file-import", "取消", "").on_click(
                                cx.listener(|this, _, w, cx| this.cancel_file_import(w, cx)),
                            )),
                    ),
                ),
            );
        }
        if self.discard.is_some() {
            root = root.child(self.discard_box(cx));
        }
        if self.blocking_save() {
            root = root.child(
                veil()
                    .bg(gpui::rgba(0x11223308))
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(card().px(px(16.)).py(px(8.)).child(text(tr("正在保存…")))),
            );
        }
        root
    }
}
