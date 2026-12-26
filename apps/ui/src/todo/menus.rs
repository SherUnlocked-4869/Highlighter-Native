//! Compact floating menus stay inside the workspace so they do not move
//! either the list or the selected task's scroll position.
use super::*;
use highlighter_host::home::{CLIPBOARD, REGION_TODO};
use platform_win::locale::tr;
use session::Then;

impl Page {
    fn menu_dialog(
        &self,
        id: &'static str,
        name: &'static str,
        dialog: Dialog,
        cx: &Context<Self>,
    ) -> Button {
        choice(id, tr(name), false)
            .on_click(cx.listener(move |this, _, w, cx| this.open_dialog(dialog, w, cx)))
    }

    fn filter_menu(&self, cx: &Context<Self>) -> Div {
        let mut d = column()
            .child(
                choice("todo-star-filter", tr("只看星标"), self.filter.star).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.filter.star = !this.filter.star;
                        this.refresh(false, cx);
                    },
                )),
            )
            .child(
                choice(
                    "todo-week-filter",
                    tr("近 7 天（含逾期）"),
                    self.filter.week,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.filter.week = !this.filter.week;
                    this.refresh(false, cx);
                })),
            )
            .child(
                choice(
                    "todo-choose-list",
                    tr("按清单筛选"),
                    self.filter.list.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::NewList, cx))),
            )
            .child(
                choice("todo-saved", tr("常用筛选"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Saved, cx))),
            )
            .child(self.menu_dialog("todo-save-filter", "保存当前筛选", Dialog::SaveFilter, cx));
        let tags = self
            .board
            .tasks
            .iter()
            .filter(|t| t.trash.is_none())
            .flat_map(|t| &t.tags)
            .collect::<std::collections::BTreeSet<_>>();
        if !tags.is_empty() {
            d = d
                .child(line())
                .child(muted(tr("标签")).mx(px(8.)).my(px(5.)));
        }
        for (i, tag) in tags.into_iter().enumerate() {
            let tag = tag.to_string();
            let yes = self.filter.tag == tag;
            d = d.child(
                choice(("todo-filter-tag", i), format!("#{tag}"), yes).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.filter.tag = if yes { String::new() } else { tag.clone() };
                        this.refresh(false, cx);
                    },
                )),
            );
        }
        d.child(line()).child(
            choice("todo-filter-reset", tr("清除筛选"), false)
                .text_color(rgb(colors().link))
                .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
        )
    }

    fn list_menu(&self, action: Menu, cx: &Context<Self>) -> Div {
        let mut d = column();
        if action == Menu::NewList {
            d = d.child(
                choice("all-lists", tr("全部清单"), self.filter.list.is_none()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.filter.list = None;
                        this.menu = None;
                        this.refresh(false, cx);
                    }),
                ),
            );
        }
        for (i, id) in std::iter::once(0)
            .chain(self.board.lists.iter().map(|l| l.id))
            .enumerate()
        {
            let active = match action {
                Menu::Move => self
                    .selected
                    .and_then(|n| self.board.get(n))
                    .is_some_and(|t| t.list == id),
                _ => self.filter.list == Some(id),
            };
            d = d.child(
                tap(
                    ("todo-pick-list", i),
                    list_label(&self.board, id).0.to_owned(),
                )
                .child(folder(&self.board, id))
                .child(fill())
                .when(active, |d| {
                    d.child(glyph("\u{e73e}", 12., rgb(colors().link)))
                })
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.menu = None;
                    match action {
                        Menu::Move => {
                            if let Some(task) = this.selected {
                                this.edit(task, |t| t.list = id, w, cx);
                            }
                        }
                        Menu::BatchList => {
                            this.open_dialog(Dialog::ConfirmBatch(Bulk::Move(id)), w, cx)
                        }
                        _ => {
                            this.filter.list = Some(id);
                            this.refresh(false, cx);
                        }
                    }
                })),
            );
        }
        d
    }

    fn saved_menu(&self, cx: &Context<Self>) -> Div {
        let mut d = column();
        if self.board.filters.is_empty() {
            d = d.child(muted(tr("还没有保存的筛选")).p(px(8.)));
        }
        for (i, filter) in self.board.filters.iter().enumerate() {
            let filter = filter.clone();
            d = d.child(
                row()
                    .child(
                        choice(
                            ("filter-saved", i),
                            filter.name.clone(),
                            self.filter == filter,
                        )
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filter = filter.clone();
                            this.search = None;
                            this.menu = None;
                            this.refresh(false, cx);
                        })),
                    )
                    .child(
                        small(("filter-delete", i), "删除筛选", "\u{e74d}").on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.save(Change::RemoveFilter(i), Then::Stay, w, cx)
                            },
                        )),
                    ),
            );
        }
        d.child(line()).child(self.menu_dialog(
            "todo-save-as",
            "保存当前筛选",
            Dialog::SaveFilter,
            cx,
        ))
    }

    fn detail_menu(&self, cx: &Context<Self>) -> Div {
        let Some(t) = self.selected.and_then(|id| self.board.get(id)) else {
            return div();
        };
        let id = t.id;
        let mut d = column()
            .child(self.menu_dialog("todo-edit", "编辑标题和备注", Dialog::Edit(id), cx))
            .child(self.menu_dialog("todo-tags", "编辑标签", Dialog::Tags(id), cx))
            .child(self.menu_dialog("todo-subtasks", "添加子步骤", Dialog::Steps(id), cx));
        if t.active() {
            d = d.child(self.menu_dialog(
                "todo-repeat-options",
                "设置重复",
                Dialog::Repeat(id),
                cx,
            ));
            if t.repeat.is_some() {
                d = d
                    .child(
                        choice("todo-skip", tr("跳过本次"), false).on_click(cx.listener(
                            move |this, _, w, cx| this.save(Change::Skip(id), Then::Stay, w, cx),
                        )),
                    )
                    .child(
                        choice("todo-stop", tr("结束重复"), false).on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.save(Change::Repeat(id, None), Then::Stay, w, cx)
                            },
                        )),
                    );
            }
        }
        d = d
            .child(line())
            .child(self.menu_dialog("todo-save-template", "存为模板", Dialog::Template, cx))
            .child(
                choice("todo-file", tr("关联文件"), false)
                    .on_click(cx.listener(move |this, _, w, cx| this.attach(id, w, cx))),
            );
        if t.reference.is_some() || !t.original.is_empty() {
            d = d.child(
                choice("todo-dissociate", tr("解除来源关联"), false).on_click(cx.listener(
                    move |this, _, w, cx| {
                        this.edit(
                            id,
                            |t| {
                                t.reference = None;
                                t.original.clear();
                            },
                            w,
                            cx,
                        )
                    },
                )),
            );
        }
        d
    }

    fn convert_menu(&self, cx: &Context<Self>) -> Div {
        let mut d = column().child(choice("paste-to-todo", tr("粘贴文本"), false).on_click(
            cx.listener(|this, _, w, cx| this.begin_import(runtime::Transfer::default(), w, cx)),
        ));
        for (i, (label, cmd)) in [("剪贴板历史", CLIPBOARD), ("截图识字", REGION_TODO)]
            .into_iter()
            .enumerate()
        {
            d = d.child(
                choice(("convert-action", i), tr(label), false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.menu = None;
                        cx.emit(Event::Command(cmd));
                        cx.notify();
                    },
                )),
            );
        }
        for (page, label) in [(6_usize, "截图历史"), (11, "录屏标记")] {
            d = d.child(
                choice(("convert-source", page), tr(label), false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.menu = None;
                        cx.emit(Event::Leave(Leave::Page(page, 0)));
                        cx.notify();
                    },
                )),
            );
        }
        d.child(line()).child(
            div()
                .p(px(8.))
                .text_size(px(12.))
                .text_color(rgb(colors().secondary))
                .child(tr("选中文字后，也可点划词栏的「待办」。")),
        )
    }

    fn option_menu(&self, cx: &Context<Self>) -> Div {
        let mut d =
            column().child(self.menu_dialog("todo-add-list", "新建清单", Dialog::List(0), cx));
        if !matches!(self.view, View::Done | View::Trash) {
            d = d.child(
                choice("todo-multi", tr("多选任务"), self.multi).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.menu = None;
                        this.selected = None;
                        this.multi = !this.multi;
                        this.checked.clear();
                        cx.notify();
                    },
                )),
            );
        }
        d = d
            .child(self.menu_dialog("todo-templates", "任务模板", Dialog::Templates, cx))
            .child(self.menu_dialog("todo-review", "回顾与导出", Dialog::Review, cx))
            .child(line());
        for (i, view) in [View::Wait, View::Done, View::Trash]
            .into_iter()
            .enumerate()
        {
            d = d.child(
                choice(("todo-state", i), view_label(view).0, self.view == view)
                    .on_click(cx.listener(move |this, _, w, cx| this.switch(view, w, cx))),
            );
        }
        d.child(line())
            .child(
                choice(
                    "todo-private",
                    tr("通知隐藏任务标题"),
                    self.board.hide_title,
                )
                .on_click(cx.listener(|this, _, w, cx| {
                    this.save(Change::HideTitle(!this.board.hide_title), Then::Stay, w, cx)
                })),
            )
            .child(
                choice("todo-refresh", tr("刷新"), false).on_click(cx.listener(
                    |this, _, w, cx| {
                        this.menu = None;
                        this.tick(w, cx);
                        this.load(w, cx);
                    },
                )),
            )
    }

    pub(super) fn menu_view(&self, menu: Menu, w: &Window, cx: &Context<Self>) -> Div {
        let items = match menu {
            Menu::Convert => self.convert_menu(cx),
            Menu::Filter => self.filter_menu(cx),
            Menu::NewList | Menu::Move | Menu::BatchList => self.list_menu(menu, cx),
            Menu::Saved => self.saved_menu(cx),
            Menu::Options => self.option_menu(cx),
            Menu::Detail => self.detail_menu(cx),
            Menu::Sort => {
                let mut d = column();
                for (i, (sort, title)) in [
                    (Sort::Due, "按截止时间"),
                    (Sort::List, "按清单"),
                    (Sort::Star, "星标优先"),
                    (Sort::Manual, "手动排序"),
                ]
                .into_iter()
                .enumerate()
                {
                    d = d.child(
                        choice(("todo-sort-option", i), tr(title), self.sort == sort).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.sort = sort;
                                this.menu = None;
                                this.rows.folded.clear();
                                this.refresh(false, cx);
                            }),
                        ),
                    );
                }
                d
            }
        };
        let (right, top) = match menu {
            Menu::Convert => (116., 49.),
            Menu::Filter | Menu::Saved | Menu::NewList => (58., 86.),
            Menu::Detail => (36., 141.),
            Menu::Move => (36., 177.),
            Menu::BatchList => (94., 104.),
            _ => (0., 87.),
        };
        let high = (w.viewport_size().height - px(top + 145.))
            .max(px(110.))
            .min(px(416.));
        div()
            .absolute()
            .inset_0()
            .child(veil().bg(gpui::transparent_black()).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.menu = None;
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                }),
            ))
            .child(
                card()
                    .absolute()
                    .occlude()
                    .top(px(top))
                    .right(px(right))
                    .w(px(219.))
                    .shadow_lg()
                    .p(px(5.))
                    .child(
                        div()
                            .id("todo-floating-menu")
                            .overflow_y_scroll()
                            .max_h(high)
                            .child(items),
                    ),
            )
    }
}
