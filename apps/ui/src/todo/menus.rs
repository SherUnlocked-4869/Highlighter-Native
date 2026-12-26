//! Compact floating menus stay inside the workspace so they do not move
//! either the list or the selected task's scroll position.
use super::*;
use highlighter_host::home::{CLIPBOARD, REGION_TODO};
use platform_win::locale::tr;
use session::Then;

// Index tag locations only while the menu is open. A task can have many
// tags, so do not allocate a button or clone a string for every tag.
pub(super) struct Tags {
    board: Arc<Board>,
    slots: Arc<[(usize, usize)]>,
    pub scroll: gpui::UniformListScrollHandle,
}

impl Tags {
    fn new(board: &Arc<Board>) -> Self {
        let mut unique = std::collections::BTreeMap::new();
        for (row, t) in board
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.trash.is_none())
        {
            for (slot, tag) in t.tags.iter().enumerate() {
                unique.insert(tag, (row, slot));
            }
        }
        Self {
            board: board.clone(),
            slots: unique.into_values().collect(),
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }
}

const FIRST_TAG: usize = 7;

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

    fn filter_menu(&mut self, high: gpui::Pixels, cx: &Context<Self>) -> Div {
        if self
            .menu_tags
            .as_ref()
            .is_some_and(|t| !Arc::ptr_eq(&t.board, &self.board))
        {
            self.menu_tags = None;
        }
        let tags = self.menu_tags.get_or_insert_with(|| Tags::new(&self.board));
        let board = tags.board.clone();
        let slots = tags.slots.clone();
        let count = if slots.is_empty() {
            FIRST_TAG - 1
        } else {
            FIRST_TAG + slots.len()
        };
        let owner = cx.weak_entity();
        let height = px(if compact() { 28. } else { 32. });
        // Keep settings, clear action and tags in one scroll area, even at 680×450.
        div().w_full().child(
            gpui::uniform_list("filter-choices", count, move |range, _, cx| {
                owner
                    .update(cx, |this, cx| {
                        range
                            .map(|i| {
                                let tag = i.checked_sub(FIRST_TAG).map(|j| {
                                    let (row, slot) = slots[j];
                                    board.tasks[row].tags[slot].as_str()
                                });
                                this.filter_row(i, tag, cx).h(height).w_full()
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .track_scroll(&tags.scroll)
            .h((height * count as f32).min(high))
            .w_full(),
        )
    }

    fn filter_row(&self, i: usize, tag: Option<&str>, cx: &Context<Self>) -> Div {
        let b = match i {
            0 => choice("todo-star-filter", tr("只看星标"), self.filter.star).on_click(
                cx.listener(|this, _, _, cx| {
                    this.filter.star = !this.filter.star;
                    this.refresh(false, cx);
                }),
            ),
            1 => choice(
                "todo-week-filter",
                tr("近 7 天（含逾期）"),
                self.filter.week,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.filter.week = !this.filter.week;
                this.refresh(false, cx);
            })),
            2 => choice(
                "todo-choose-list",
                tr("按清单筛选"),
                self.filter.list.is_some(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::NewList, cx))),
            3 => choice("todo-saved", tr("常用筛选"), false)
                .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Saved, cx))),
            4 => self.menu_dialog("todo-save-filter", "保存当前筛选", Dialog::SaveFilter, cx),
            5 => choice("todo-filter-reset", tr("清除筛选"), false)
                .text_color(rgb(colors().link))
                .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
            _ => {
                let Some(tag) = tag.map(str::to_owned) else {
                    return row()
                        .border_t_1()
                        .border_color(rgb(colors().divider))
                        .child(muted(tr("标签")).mx(px(8.)));
                };
                let yes = self.filter.tag == tag;
                choice(("todo-filter-tag", i), format!("#{tag}"), yes).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.filter.tag = if yes { String::new() } else { tag.clone() };
                        this.refresh(false, cx);
                    },
                ))
            }
        };
        div().child(b)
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
        let mut d = column()
            .child(self.menu_dialog("todo-add-list", "新建清单", Dialog::List(0), cx))
            .child(self.menu_dialog("todo-add-smart", "新建智能清单", Dialog::Smart(0), cx));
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
            .child(
                choice("todo-all-graphs", tr("依赖关系图"), false)
                    .on_click(cx.listener(|this, _, w, cx| this.open_graph(None, w, cx))),
            )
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

    pub(super) fn menu_view(&mut self, menu: Menu, w: &Window, cx: &Context<Self>) -> Div {
        let (right, top) = match menu {
            Menu::Convert => (116., 49.),
            Menu::Filter | Menu::Saved | Menu::NewList => (102., 50.),
            Menu::Sort | Menu::Options => (104., 50.),
            Menu::Detail => (36., 141.),
            Menu::Move => (36., 177.),
            Menu::BatchList => (94., 104.),
        };
        let high = (w.viewport_size().height - px(top + 145.))
            .max(px(110.))
            .min(px(416.));
        let items = match menu {
            Menu::Convert => self.convert_menu(cx),
            Menu::Filter => self.filter_menu(high, cx),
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
