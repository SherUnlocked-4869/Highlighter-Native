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
    fn new(board: &Arc<Board>, trash: bool) -> Self {
        let mut unique = std::collections::BTreeMap::new();
        for (row, t) in board
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.trash.is_some() == trash)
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

const FIRST_TAG: usize = 1;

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

    fn tag_menu(&mut self, high: gpui::Pixels, cx: &Context<Self>) -> Div {
        if self
            .menu_tags
            .as_ref()
            .is_some_and(|t| !Arc::ptr_eq(&t.board, &self.board))
        {
            self.menu_tags = None;
        }
        let trash = self.view == View::Trash && !self.agenda.open;
        let tags = self
            .menu_tags
            .get_or_insert_with(|| Tags::new(&self.board, trash));
        let board = tags.board.clone();
        let slots = tags.slots.clone();
        let count = FIRST_TAG + slots.len();
        let owner = cx.weak_entity();
        let height = px(if compact() { 28. } else { 32. });
        // Only build the currently visible tag rows.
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
        let current = tag.unwrap_or_default().to_owned();
        let label = if tag.is_none() {
            tr("所有标签").to_owned()
        } else {
            format!("#{current}")
        };
        let chosen = self.filter.tag == current;
        div().child(
            choice(("todo-filter-tag", i), label, chosen).on_click(cx.listener(
                move |this, _, w, cx| {
                    this.filter.tag = if chosen {
                        String::new()
                    } else {
                        current.clone()
                    };
                    this.menu = None;
                    this.refresh(false, cx);
                    w.focus(&this.focus, cx);
                },
            )),
        )
    }

    fn list_menu(&self, action: Menu, cx: &Context<Self>) -> Div {
        let mut d = column();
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
                        _ => {}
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
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.smart = None;
                            this.view = View::All;
                            this.set_filter(filter.clone(), w, cx);
                            w.focus(&this.focus, cx);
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
        let mut d = column()
            .child(choice("paste-to-todo", tr("粘贴文本"), false).on_click(
                cx.listener(|this, _, w, cx| {
                    this.begin_import(runtime::Transfer::default(), w, cx)
                }),
            ))
            .child(
                choice("import-todo-file", tr("导入文件"), false)
                    .on_click(cx.listener(|this, _, w, cx| this.choose_file(w, cx))),
            );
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
        d = d
            .child(
                choice("todo-saved", tr("常用筛选"), false).on_click(cx.listener(
                    |this, _, w, cx| {
                        w.focus(&this.focus, cx);
                        this.menu(Menu::Saved, cx)
                    },
                )),
            )
            .child(self.menu_dialog("todo-save-filter", "保存当前筛选", Dialog::SaveFilter, cx));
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

    pub(super) fn menu_trigger(&self, button: Button, menu: Menu, cx: &Context<Self>) -> Div {
        dates::anchored_button(button, cx, move |this, anchor, w, cx| {
            w.focus(&this.focus, cx);
            this.menu_anchor = anchor;
            this.menu(menu, cx);
        })
        .flex_none()
    }

    pub(super) fn menu_view(&mut self, menu: Menu, w: &Window, cx: &Context<Self>) -> Div {
        let anchor = self.menu_anchor;
        let space = anchor.top().max(w.viewport_size().height - anchor.bottom());
        let high = (space - px(26.)).clamp(px(110.), px(416.));
        let items = match menu {
            Menu::Convert => self.convert_menu(cx),
            Menu::Tags => {
                let mut contents = self.tag_menu(high, cx);
                if self.menu_tags.as_ref().is_some_and(|t| t.slots.is_empty()) {
                    contents = contents.child(muted(tr("暂无标签")).px(px(8.)).py(px(6.)));
                }
                contents
            }
            Menu::Range(field) => self.range_menu(field, cx),
            Menu::Move | Menu::BatchList => self.list_menu(menu, cx),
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
        let outside =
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
                ));
        let (width, items) = match menu {
            Menu::Tags => (208., items),
            Menu::Range(_) => (478., items),
            _ => (
                219.,
                div().child(
                    div()
                        .id("todo-floating-menu")
                        .overflow_y_scroll()
                        .max_h(high)
                        .child(items),
                ),
            ),
        };
        let panel = card()
            .debug_selector(|| "todo-menu-panel".into())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, e: &gpui::MouseDownEvent, w, cx| {
                if e.button == MouseButton::Left {
                    this.menu = None;
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .w(px(width))
            .shadow_lg()
            .p(px(4.))
            .child(items);
        let right = matches!(menu, Menu::Detail | Menu::Move | Menu::Convert);
        outside.child(dates::aligned(anchor, right, panel))
    }
}
