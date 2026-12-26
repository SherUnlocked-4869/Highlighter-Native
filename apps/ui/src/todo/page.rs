use super::*;
use platform_win::locale::tr;

impl Page {
    pub(crate) fn sidebar(&self, owner: &Entity<Self>, _: &App) -> Div {
        let c = colors();
        let weak = owner.downgrade();
        let add = weak.clone();
        let mut rail = column().pt(px(10.)).gap(px(2.)).child(
            row()
                .pl(px(13.))
                .pr(px(4.))
                .child(
                    muted(tr("我的清单"))
                        .flex_1()
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(
                    small("new-todo-list", "新建清单", "\u{e710}").on_click(move |_, w, cx| {
                        let _ = add.update(cx, |this, cx| {
                            if this.modal() || this.saving {
                                return;
                            }
                            cx.emit(Event::DismissDrawer);
                            this.open_dialog(Dialog::List(0), w, cx);
                        });
                    }),
                ),
        );
        for list in &self.board.lists {
            let id = list.id;
            let i = id as usize;
            let on = self.filter.list == Some(id);
            let go = weak.clone();
            let edit = weak.clone();
            let name = list.name.clone();
            rail = rail.child(
                row()
                    .w_full()
                    .rounded(edge(7.))
                    .when(on, |d| d.bg(rgb(c.selected)))
                    .child(
                        tap(("todo-list", i), name.clone())
                            .flex_1()
                            .gap(px(8.))
                            .px(px(9.))
                            .child(glyph("\u{e8b7}", 15., tool_ink(list.color as usize)))
                            .child(text(name).flex_1())
                            .child(muted(
                                self.rows.lists.get(&id).copied().unwrap_or(0).to_string(),
                            ))
                            .on_click(move |_, w, cx| {
                                let _ = go.update(cx, |page, cx| {
                                    if page.modal() || page.saving {
                                        return;
                                    }
                                    cx.emit(Event::DismissDrawer);
                                    page.switch(View::All, w, cx);
                                    page.filter = Filter {
                                        list: (!on).then_some(id),
                                        ..Filter::default()
                                    };
                                    page.search = None;
                                    page.refresh(false, cx);
                                });
                            }),
                    )
                    .child(
                        small(("edit-todo-list", i), "编辑清单", "\u{e712}")
                            .size(px(22.))
                            .on_click(move |_, w, cx| {
                                let _ = edit.update(cx, |page, cx| {
                                    if page.modal() || page.saving {
                                        return;
                                    }
                                    cx.emit(Event::DismissDrawer);
                                    page.open_dialog(Dialog::List(id), w, cx);
                                });
                            }),
                    ),
            );
        }
        rail.child(self.smart_rail(owner))
    }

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
            .when(l.width > 810., |d| d.child(muted(date)))
            .child(fill())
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
                    small("todo-widget", "桌面小窗", "\u{e8a7}")
                } else {
                    button("todo-widget", "桌面小窗", "\u{e8a7}")
                })
                .text_color(rgb(c.secondary))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(hwnd) = this.handle()
                        && let Err(e) = runtime::widget(hwnd)
                    {
                        this.fail(e, cx);
                    }
                })),
            )
            .child(
                button("todo-convert", "转为待办", "\u{e8d2}")
                    .bg(rgb(c.surface))
                    .border_color(rgb(c.divider))
                    .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Convert, cx))),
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

    fn tabs(&self, l: Layout, cx: &Context<Self>) -> Div {
        let c = colors();
        let mut bar = row()
            .flex_none()
            .gap(px(if l.narrow { 1. } else { 6. }))
            .border_b_1()
            .border_color(rgb(c.divider));
        for (i, view) in [View::Next, View::Today, View::Inbox, View::All]
            .into_iter()
            .enumerate()
        {
            let (name, mark) = view_label(view);
            let active = self.view == view
                || (view == View::All
                    && matches!(self.view, View::Wait | View::Done | View::Trash));
            let count = self.rows.counts.get(&view).copied().unwrap_or_default();
            let ink = rgb(if active { c.link } else { c.secondary });
            bar = bar.child(
                tap(("todo-tab", i), format!("{name} {count}"))
                    .flex_none()
                    .text_size(px(14.))
                    .h(px(if l.dense { 34. } else { 40. }))
                    .px(px(if l.narrow { 6. } else { 9. }))
                    .text_color(ink)
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(!l.narrow, |d| d.child(glyph(mark, 15., ink)))
                    .child(text(name))
                    .child(
                        text(count.to_string())
                            .text_size(px(11.))
                            .px(px(5.))
                            .rounded(edge(5.))
                            .bg(rgb(if active { c.selected } else { c.raised })),
                    )
                    .when(active, |d| {
                        d.font_weight(gpui::FontWeight::SEMIBOLD)
                            .border_b_2()
                            .border_color(ink)
                            .border_l_0()
                            .border_r_0()
                            .border_t_0()
                            .rounded_none()
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.switch(view, w, cx))),
            );
        }
        let filter = if l.narrow {
            small("todo-filter", "筛选", "\u{e71c}")
        } else {
            button("todo-filter", "筛选", "\u{e71c}")
        };
        let sort = if l.narrow {
            small("todo-sort", "排序", "\u{e8cb}")
        } else {
            button("todo-sort", "排序", "\u{e8cb}")
        };
        bar.child(fill())
            .child(
                small("todo-search", "搜索标题或备注", "\u{e721}")
                    .when(self.search.is_some(), |d| d.bg(rgb(c.selected)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_search(w, cx))),
            )
            .child(
                filter
                    .when(self.filter != Filter::default(), |d| d.bg(rgb(c.selected)))
                    .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Filter, cx))),
            )
            .child(
                sort.when(self.sort != Sort::Due, |d| d.bg(rgb(c.selected)))
                    .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Sort, cx))),
            )
            .child(
                small("todo-menu", "更多操作", "\u{e712}")
                    .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Options, cx))),
            )
    }

    fn filters(&self, cx: &Context<Self>) -> Div {
        let mut bar = row().mt(px(6.)).gap(px(8.)).flex_none();
        if let Some(search) = &self.search {
            bar = bar.child(div().flex_1().min_w(px(130.)).child(search.clone()));
        }
        if let Some(list) = self
            .board
            .smart_lists
            .iter()
            .find(|l| Some(l.id) == self.smart)
        {
            let id = list.id;
            bar = bar.child(
                tap("smart-active", tr("编辑智能清单"))
                    .bg(rgb(colors().selected))
                    .max_w(px(172.))
                    .child(text(list.name.clone()))
                    .child(muted(self.rows.smart.count(id).to_string()))
                    .child(glyph("\u{e70f}", 12., rgb(colors().link)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_dialog(Dialog::Smart(id), w, cx)
                    })),
            );
        }
        let mut terms = Vec::new();
        let f = &self.filter;
        if let Some(id) = f.list {
            terms.push(list_label(&self.board, id).0.to_owned());
        }
        if f.star {
            terms.push(tr("星标").to_owned());
        }
        if f.week {
            terms.push(platform_win::locale::pick("近 7 天", "Next 7 days", "近 7 天").to_owned());
        }
        if !f.tag.is_empty() {
            terms.push(format!("#{}", f.tag));
        }
        if self.search.is_none() && !f.query.is_empty() {
            terms.push(platform_win::tr_format!(
                "搜索「{}」",
                "Search “{}”",
                "搜尋「{}」",
                f.query
            ));
        }
        if !terms.is_empty() {
            bar = bar.child(
                muted(terms.join(" · "))
                    .max_w(px(320.))
                    .text_color(rgb(colors().link)),
            );
        }
        bar.child(fill()).child(
            button("todo-clear", "清除筛选", "\u{e711}").on_click(cx.listener(|this, _, w, cx| {
                this.reset_filters(cx);
                w.focus(&this.focus, cx);
            })),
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
                    if self.rows.folded.is_empty() {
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
                    this.multi = false;
                    this.checked.clear();
                    cx.notify();
                })),
            )
            .child(
                primary("todo-batch", "批量整理", "")
                    .when(n == 0, |d| d.opacity(0.5))
                    .on_click(cx.listener(|this, _, w, cx| {
                        if !this.checked.is_empty() {
                            this.open_dialog(Dialog::Batch, w, cx);
                        }
                    })),
            )
    }

    fn status(&self, l: Layout, cx: &Context<Self>) -> Div {
        let mut footer = row()
            .flex_none()
            .py(px(if l.dense { 3. } else { 6. }))
            .gap(px(3.))
            .text_size(px(12.));
        let c = colors();
        for (i, view) in [View::Wait, View::Done, View::Trash]
            .into_iter()
            .enumerate()
        {
            let (label, mark) = view_label(view);
            let n = self.rows.counts.get(&view).copied().unwrap_or_default();
            footer = footer.child(
                button(("todo-status", i), label, mark)
                    .h(px(27.))
                    .px(px(5.))
                    .text_color(rgb(c.secondary))
                    .when(!self.agenda.open && view == self.view, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .child(text(n.to_string()))
                    .on_click(cx.listener(move |this, _, w, cx| this.switch(view, w, cx))),
            );
        }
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
                    .on_click(
                        cx.listener(|this, _, w, cx| this.open_dialog(Dialog::Review, w, cx)),
                    ),
            )
            .child(fill())
            .when(self.undo.is_some(), |d| {
                d.child(
                    small("todo-undo", "撤销上次操作", "\u{e7a7}")
                        .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                )
            })
    }

    fn main_page(&self, w: &Window, cx: &mut Context<Self>) -> Div {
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
            .flex_1()
            .relative()
            .min_h_0()
            .gap(px(16.))
            .mt(px(if l.dense { 8. } else { 13. }))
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
        column()
            .size_full()
            .child(self.header(l, cx))
            .child(if self.agenda.open {
                self.agenda_bar(l, cx)
            } else {
                self.tabs(l, cx)
            })
            .when(
                self.search.is_some() || self.smart.is_some() || self.filter != Filter::default(),
                |d| d.child(self.filters(cx)),
            )
            .child(area)
            .child(self.status(l, cx))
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
            Surface::Widget => root.child(self.widget(cx)),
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
            && self.editor.is_none()
        {
            root = root.child(self.dialog_view(dialog, w, cx));
        }
        if self.menu != Some(Menu::Filter) {
            self.menu_tags = None;
        }
        if let Some(menu) = self.menu {
            root = root.child(self.menu_view(menu, w, cx));
        }
        if let Some(editor) = &self.editor {
            root = root.child(editor.clone());
        }
        if let Some(preview) = &self.source_preview {
            root = root.child(preview.clone());
        }
        if self.discard.is_some() {
            root = root.child(self.discard_box(cx));
        }
        if self.saving {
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
