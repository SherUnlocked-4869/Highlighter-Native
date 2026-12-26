use super::*;
use platform_win::locale::tr;
use session::Then;

pub(super) fn caption(dialog: Dialog) -> (&'static str, &'static str) {
    match dialog {
        Dialog::Compose => ("新建待办", "创建待办"),
        Dialog::Edit(_) => ("编辑待办", "保存"),
        Dialog::List(0) => ("新建清单", "创建清单"),
        Dialog::List(_) => ("编辑清单", "保存"),
        Dialog::DeleteList(_) => ("删除清单", "移到未分类并删除清单"),
        Dialog::Trash(_) => ("解除先后关系？", "解除关系并删除此项"),
        Dialog::Erase(_) => ("永久删除任务？", "永久删除"),
        Dialog::Relation(_) => ("选择前置任务", "保存关系"),
        Dialog::When(DateSlot::Plan(_)) => ("计划日期", "确定"),
        Dialog::When(DateSlot::Start(_)) => ("可做时间", "确定"),
        Dialog::When(DateSlot::Due(_)) => ("截止时间", "确定"),
        Dialog::When(DateSlot::Reminder(_)) => ("设置提醒", "确定"),
        Dialog::When(DateSlot::Extra(..)) => ("定时提醒", "保存"),
        Dialog::Advance(..) => ("提前提醒", "保存"),
        Dialog::Alarms(_) => ("多次提醒", ""),
        Dialog::When(DateSlot::Batch) => ("批量改期", "预览改动"),
        Dialog::Repeat(_) => ("设置重复", "保存"),
        Dialog::Steps(_) => ("添加子步骤", "添加"),
        Dialog::Tags(_) => ("编辑标签", "保存"),
        Dialog::Smart(0) => ("新建智能清单", "创建智能清单"),
        Dialog::Smart(_) => ("编辑智能清单", "保存"),
        Dialog::DeleteSmart(_) => ("删除智能清单", "确认删除"),
        Dialog::SaveFilter => ("保存当前筛选", "保存"),
        Dialog::Batch => ("批量整理", ""),
        Dialog::ConfirmBatch(_) => ("确认批量改动", "确认改动"),
        Dialog::Template => ("存为模板", "保存模板"),
        Dialog::Templates => ("任务模板", ""),
        Dialog::Review => ("回顾与导出", ""),
        Dialog::Alerts => ("待办提醒", ""),
    }
}

impl Page {
    pub(super) fn form_lists(&self, all: bool, cx: &Context<Self>) -> Div {
        let c = colors();
        let f = &self.form;
        let label = if all && f.all_lists {
            text(tr("全部清单"))
        } else {
            folder(&self.board, f.list)
        };
        let button = tap("todo-composer-list", tr("所属清单"))
            .w_full()
            .bg(rgb(c.canvas))
            .border_color(rgb(c.divider))
            .child(label)
            .child(fill())
            .child(glyph("\u{e70d}", 10., rgb(c.secondary)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.form.list_open = !this.form.list_open;
                cx.notify();
            }));
        let mut picker = column().gap(px(4.)).flex_1().child(button);
        if f.list_open {
            let mut options = column();
            if all {
                options =
                    options.child(choice("review-all", tr("全部清单"), f.all_lists).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.form.all_lists = true;
                            this.form.list_open = false;
                            this.mark(cx);
                            cx.notify();
                        }),
                    ));
            }
            for (i, id) in std::iter::once(0)
                .chain(self.board.lists.iter().map(|l| l.id))
                .enumerate()
            {
                let name = list_label(&self.board, id).0.to_owned();
                options = options.child(
                    choice(
                        ("composer-list", i),
                        name,
                        (!all || !f.all_lists) && f.list == id,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.form.list = id;
                        this.form.list_open = false;
                        this.form.all_lists = false;
                        this.mark(cx);
                        cx.notify();
                    })),
                );
            }
            picker = picker.child(
                div()
                    .id("todo-composer-pick")
                    .max_h(px(132.))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(rgb(c.divider))
                    .rounded(edge(7.))
                    .p(px(3.))
                    .child(options),
            );
        }
        picker
    }

    fn composer(&self, editing: bool, cx: &Context<Self>) -> Div {
        let f = &self.form;
        let preview = if editing {
            None
        } else {
            f.preview.current(f.title.read(cx).query())
        };
        let body = column()
            .gap(px(9.))
            .child(tag("任务标题", &f.title))
            .when(
                !editing
                    && editor::needs_review(f.title.read(cx).query())
                    && !f.notes.read(cx).query().trim().is_empty(),
                |d| d.child(muted(tr("已填写的备注会附在每一项后。"))),
            )
            .when_some(preview, |d, p| {
                let mut label = editor::suggestion_label(p, now());
                if let editor::Deadline::Chosen(value) = f.due
                    && p.due.is_some()
                    && value != p.due
                {
                    label.push_str(tr(if value.is_some() {
                        " · 以所选截止为准"
                    } else {
                        " · 已清除截止时间"
                    }));
                }
                d.child(
                    row()
                        .gap(px(5.))
                        .child(muted(label).flex_1().text_color(rgb(colors().link)))
                        .child(button("todo-verbatim", "保留原文", "\u{e711}").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.form.preview.dismiss();
                                cx.notify();
                            }),
                        )),
                )
            })
            .child(tag("备注", &f.notes))
            .child(
                row()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        column()
                            .flex_1()
                            .gap(px(5.))
                            .child(muted(tr("所属清单")))
                            .child(self.form_lists(false, cx)),
                    )
                    .child(planner::due_field(
                        f.due.resolve(preview.and_then(|p| p.due)),
                        f.picker.is_some(),
                        cx,
                    ))
                    .when(!editing, |d| d.child(self.relation_field(cx))),
            );
        body.child(
            row()
                .items_end()
                .gap(px(6.))
                .child(
                    row()
                        .debug_selector(|| "compose-tags".into())
                        .flex_1()
                        .gap(px(4.))
                        .pl(px(8.))
                        .border_1()
                        .border_color(rgb(colors().divider))
                        .rounded(edge(6.))
                        .child(muted(tr("标签")).flex_none())
                        .child(div().flex_1().min_w_0().child(f.extra.clone())),
                )
                .child(
                    check_button(
                        "todo-compose-plan",
                        &agenda::plan_caption(f.plan_day),
                        f.plan,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.form.plan = !this.form.plan;
                        this.mark(cx);
                        cx.notify();
                    })),
                )
                .child(
                    check_button("todo-compose-star", "标星", f.star).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form.star = !this.form.star;
                            this.mark(cx);
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    fn relation_field(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let value = match self.form.related.as_slice() {
            [] => tr("选择前置任务").to_owned(),
            [id] => self
                .board
                .get(*id)
                .map(|t| t.title.clone())
                .unwrap_or_else(|| tr("前置任务已不存在。").into()),
            ids => platform_win::tr_format!("已选 {} 项", "{} selected", "已選 {} 項", ids.len()),
        };
        column()
            .w(px(118.))
            .flex_none()
            .gap(px(5.))
            .child(muted(tr("添加关系")))
            .child(
                tap("compose-relations", tr("添加关系"))
                    .w_full()
                    .bg(rgb(c.canvas))
                    .border_color(rgb(c.divider))
                    .child(
                        text(value)
                            .flex_1()
                            .text_color(rgb(if self.form.related.is_empty() {
                                c.secondary
                            } else {
                                c.link
                            })),
                    )
                    .child(glyph("\u{e76c}", 10., rgb(c.secondary)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let f = &mut this.form;
                        f.list_open = false;
                        f.relation_draft = Some(
                            f.related
                                .iter()
                                .copied()
                                .filter(|&id| {
                                    this.rows
                                        .task(&this.board, id)
                                        .is_some_and(|t| t.trash.is_none())
                                })
                                .collect(),
                        );
                        w.focus(&f.date.focus_handle(cx), cx);
                        cx.notify();
                    })),
            )
    }

    fn relation_picker(&self, id: Option<u64>, cx: &Context<Self>) -> Div {
        let filter = if id.is_some() {
            &self.form.title
        } else {
            &self.form.date
        };

        let query = filter.read(cx).query().trim().to_lowercase();
        let candidates = self
            .board
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                (Some(t.id) != id
                    && t.trash.is_none()
                    && (query.is_empty() || t.title.to_lowercase().contains(&query)))
                .then_some(i)
            })
            .collect::<Vec<_>>();
        let n = candidates.len();
        let board = self.board.clone();
        let selected = self
            .form
            .relation_draft
            .as_ref()
            .unwrap_or(&self.form.related)
            .iter()
            .copied()
            .collect::<HashSet<_>>();
        let owner = cx.weak_entity();
        let c = colors();
        column()
            .gap(px(9.))
            .child(tag("搜索其他任务", filter))
            .child(muted(platform_win::tr_format!(
                "已选 {} 项 · 全部完成后才可开始",
                "{} selected · Finish all prerequisites before starting",
                "已選 {} 項 · 全部完成後才可開始",
                selected.len()
            )))
            .when(n == 0, |d| d.child(muted(tr("没有匹配的任务"))))
            .when(n > 0, |d| {
                d.child(
                    gpui::uniform_list("todo-relations", n, move |range, _, _| {
                        range
                            .map(|i| {
                                let t = &board.tasks[candidates[i]];
                                let id = t.id;
                                let active = selected.contains(&id);
                                let owner = owner.clone();
                                choice(("todo-precursor", id as usize), t.title.clone(), active)
                                    .h(px(33.))
                                    .when(t.done.is_some(), |d| {
                                        d.child(muted(tr("已完成")).text_color(rgb(c.success)))
                                    })
                                    .on_click(move |_, _, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            if this.saving {
                                                return;
                                            }
                                            let f = &mut this.form;
                                            let deps =
                                                f.relation_draft.as_mut().unwrap_or(&mut f.related);
                                            if let Some(pos) = deps.iter().position(|n| *n == id) {
                                                deps.remove(pos);
                                            } else if deps.len() >= 500 {
                                                this.fail("最多选择 500 项前置任务。", cx);
                                                return;
                                            } else {
                                                deps.push(id);
                                            }
                                            this.error = None;
                                            this.mark(cx);
                                            cx.notify();
                                        });
                                    })
                            })
                            .collect::<Vec<_>>()
                    })
                    .w_full()
                    .h(px((n.min(8) * 33) as f32)),
                )
            })
    }

    fn repeat_picker(&self, cx: &Context<Self>) -> Div {
        let mut d = column().gap(px(5.));
        for (i, value) in [
            None,
            Some(Repeat::Daily),
            Some(Repeat::Weekdays),
            Some(Repeat::Weekly),
            Some(Repeat::Monthly),
            Some(Repeat::After(1)),
        ]
        .into_iter()
        .enumerate()
        {
            let after = matches!(value, Some(Repeat::After(_)));
            let label = if after {
                tr("完成后按间隔重复").into()
            } else {
                detail::repeat_label(value)
            };
            let yes = self.form.repeat == value
                || after && matches!(self.form.repeat, Some(Repeat::After(_)));
            d = d.child(choice(("rule", i), label, yes).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form.repeat = value;
                    this.mark(cx);
                    cx.notify();
                },
            )));
        }
        if matches!(self.form.repeat, Some(Repeat::After(_))) {
            d = d.child(tag("间隔天数", &self.form.extra));
        }
        d.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(colors().secondary))
                .child(tr("固定日历沿用原定时间。按间隔重复从本次完成时计算。改动适用于当前和以后各次。"))
                .when(self.form.original.as_ref().is_some_and(|t| self.board.tasks.iter().any(|child| child.previous == Some(t.id))), |d| {
                    d.child(platform_win::locale::pick(
                        "已生成的后续待办会保留日期和内容，只更新未完成任务的重复规则。",
                        "Existing occurrences keep their dates and content. Only open tasks get the new rule.",
                        "已產生的後續待辦會保留日期和內容，只更新未完成任務的重複規則。"
                    ))
                }),
        )
    }

    fn edit_list(&self, id: u64, cx: &Context<Self>) -> Div {
        let mut palette = row().gap(px(7.));
        for i in 0..6u8 {
            palette = palette.child(
                tap(
                    ("todo-color", i as usize),
                    platform_win::tr_format!("颜色 {}", "Color {}", "顏色 {}", i + 1),
                )
                .size(px(32.))
                .justify_center()
                .px_0()
                .when(self.form.color == i, |d| {
                    d.border_color(tool_ink(i as usize))
                })
                .child(glyph("\u{e8b7}", 17., tool_ink(i as usize)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.form.color = i;
                    this.mark(cx);
                    cx.notify();
                })),
            );
        }
        column()
            .gap(px(10.))
            .child(tag("清单名称", &self.form.title))
            .child(muted(tr("清单颜色")))
            .child(palette)
            .when_some(self.board.lists.iter().find(|l| l.id == id), |d, list| {
                d.child(creation_stamp(list.created))
            })
    }

    fn batch_actions(&self, cx: &Context<Self>) -> Div {
        let mut d = column().gap(px(4.)).child(muted(platform_win::tr_format!(
            "对所选 {} 项执行操作",
            "Apply to {} selected",
            "對所選 {} 項執行操作",
            self.checked.len()
        )));
        for (name, dialog) in [
            ("修改截止时间", Dialog::When(DateSlot::Batch)),
            ("加入今天", Dialog::ConfirmBatch(Bulk::Plan)),
            ("全部完成", Dialog::ConfirmBatch(Bulk::Finish)),
            ("存为模板", Dialog::Template),
        ] {
            d = d.child(
                choice(name, tr(name), false)
                    .on_click(cx.listener(move |this, _, w, cx| this.open_dialog(dialog, w, cx))),
            );
        }
        d.child(self.menu_trigger(
            choice("batch-list", tr("移动到清单"), false),
            Menu::BatchList,
            cx,
        ))
    }

    fn task_preview(&self, ids: Vec<u64>) -> Div {
        let positions = self.rows.positions(ids);
        let n = positions.len();
        let board = self.board.clone();
        column()
            .gap(px(6.))
            .child(muted(platform_win::tr_format!(
                "涉及 {n} 项任务",
                "{n} tasks affected",
                "涉及 {n} 項任務"
            )))
            .when(n > 0, |d| {
                d.child(
                    gpui::uniform_list("todo-targets", n, move |range, _, _| {
                        range
                            .map(|i| {
                                let task = &board.tasks[positions[i]];
                                text(if task.trash.is_some() {
                                    format!("{} · {}", tr("回收站"), task.title)
                                } else {
                                    task.title.clone()
                                })
                                .h(px(25.))
                            })
                            .collect::<Vec<_>>()
                    })
                    .w_full()
                    .h(px((n.min(7) * 25) as f32)),
                )
            })
    }

    fn templates(&self, cx: &Context<Self>) -> Div {
        let mut d = column().gap(px(5.));
        if self.board.templates.is_empty() {
            d = d.child(div().child(tr(
                "在任务详情或批量整理中选择「存为模板」，下次即可重用步骤和先后关系。",
            )));
        }
        for (i, t) in self.board.templates.iter().enumerate() {
            let id = t.id;
            d = d.child(
                row()
                    .gap(px(5.))
                    .child(text(t.name.clone()).flex_1())
                    .child(muted(platform_win::tr_format!(
                        "{} 项",
                        "{} tasks",
                        "{} 項",
                        t.tasks.len()
                    )))
                    .child(
                        button(("from-template", i), "创建待办", "")
                            .text_color(rgb(colors().link))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.save(Change::UseTemplate(id), Then::Stay, w, cx)
                            })),
                    )
                    .child(
                        small(("drop-template", i), "删除模板", "\u{e74d}").on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.save(
                                    Change::RemoveTemplate(id),
                                    Then::Reopen(Dialog::Templates),
                                    w,
                                    cx,
                                )
                            },
                        )),
                    ),
            );
        }
        d
    }

    fn alerts(&self, cx: &Context<Self>) -> Div {
        let mut items = column().gap(px(8.));
        let count = self.alert_ids.len();
        if count == 0 {
            return items.child(muted(tr("此任务已处理或已被移除")));
        }
        const PAGE_SIZE: usize = 20;
        let last = (count - 1) / PAGE_SIZE * PAGE_SIZE;
        let offset = self.alert_offset.min(last);
        if count > PAGE_SIZE {
            items = items.child(
                row()
                    .gap(px(8.))
                    .justify_between()
                    .child(
                        button("alerts-prev", "上一页", "")
                            .when(offset == 0, |d| d.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.alert_offset = offset.saturating_sub(PAGE_SIZE);
                                cx.notify();
                            })),
                    )
                    .child(muted(format!(
                        "{}–{} / {count}",
                        offset + 1,
                        (offset + PAGE_SIZE).min(count)
                    )))
                    .child(
                        button("alerts-next", "下一页", "")
                            .when(offset == last, |d| d.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.alert_offset = (offset + PAGE_SIZE).min(last);
                                cx.notify();
                            })),
                    ),
            );
        }
        for &id in self.alert_ids.iter().skip(offset).take(PAGE_SIZE) {
            let i = id as usize;
            let Some(t) = self.rows.task(&self.board, id).filter(|t| t.active()) else {
                continue;
            };
            let waiting = self.rows.waiting(&self.board, t);
            let blocked = !waiting.is_empty();
            let target = self.rows.status(id).first.unwrap_or(id);
            items = items.child(
                column()
                    .gap(px(4.))
                    .p(px(9.))
                    .rounded(edge(7.))
                    .bg(rgb(colors().canvas))
                    .child(
                        tap(("jump-reminder", i), t.title.clone())
                            .w_full()
                            .child(bold(t.title.clone()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.dialog = None;
                                this.open_task(id, w, cx);
                                this.show_request(w, cx);
                            })),
                    )
                    .when(blocked, |d| {
                        d.child(muted(waiting).text_color(rgb(colors().warning)))
                    })
                    .child(
                        row()
                            .gap(px(5.))
                            .child(
                                button(
                                    ("view-alert", i),
                                    if target == id {
                                        "查看任务"
                                    } else {
                                        "查看前置"
                                    },
                                    "",
                                )
                                .on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        this.dialog = None;
                                        this.open_task(target, w, cx);
                                        this.show_request(w, cx);
                                    },
                                )),
                            )
                            .child(fill())
                            .child(button(("snooze", i), "10 分钟后提醒", "\u{e823}").on_click(
                                cx.listener(move |this, _, w, cx| {
                                    if let Some(mut task) = this.board.get(id).cloned() {
                                        task.snooze(now());
                                        this.save(Change::Edit(task), Then::Alert(id), w, cx);
                                    }
                                }),
                            ))
                            .when(!blocked, |d| {
                                d.child(
                                    primary(("finish-reminder", i), "完成", "\u{e73e}").on_click(
                                        cx.listener(move |this, _, w, cx| {
                                            this.save(Change::Complete(id), Then::Alert(id), w, cx)
                                        }),
                                    ),
                                )
                            }),
                    ),
            );
        }
        items
    }

    fn dialog_body(&mut self, dialog: Dialog, cx: &Context<Self>) -> Div {
        match dialog {
            Dialog::Compose | Dialog::Edit(_) => self.composer(dialog != Dialog::Compose, cx),
            Dialog::Smart(_) => self.smart_editor(cx),
            Dialog::DeleteSmart(_) => column()
                .gap(px(8.))
                .child(bold(self.form.smart.name.clone()))
                .child(muted(tr("仅移除这组规则，保留所有任务。"))),
            Dialog::List(id) => self.edit_list(id, cx),
            Dialog::DeleteList(id) => column()
                .gap(px(9.))
                .child(div().child(platform_win::tr_format!(
                    "删除「{}」后，清单内任务将移到未分类。",
                    "Deleting “{}” will move its tasks to Uncategorized.",
                    "刪除「{}」後，清單內的任務會移至未分類。",
                    list_label(&self.board, id).0
                )))
                .child(
                    self.task_preview(
                        self.board
                            .tasks
                            .iter()
                            .filter(|t| t.list == id)
                            .map(|t| t.id)
                            .collect(),
                    ),
                ),
            Dialog::Trash(id) => column()
                .gap(px(10.))
                .child(div().child(tr("以下后续任务会保留，只解除它们与此项的先后关系。")))
                .child(self.task_preview(self.board.deletion_dependents(id))),
            Dialog::Erase(id) => column()
                .gap(px(8.))
                .child(div().child(tr("永久删除后不能撤销。")))
                .child(self.task_preview(vec![id])),
            Dialog::Relation(id) => self.relation_picker(Some(id), cx),
            Dialog::Alarms(_) => self.alarms(cx),
            Dialog::Advance(..) => self.advance_picker(cx),
            Dialog::When(_) => unreachable!("date fields have their own anchored picker"),
            Dialog::Repeat(_) => self.repeat_picker(cx),
            Dialog::Tags(_) => tag("标签，用空格分隔", &self.form.title),
            Dialog::Steps(id) => column()
                .gap(px(9.))
                .child(tag("子步骤", &self.form.title))
                .when_some(self.board.get(id), |d, t| {
                    d.child(muted(platform_win::tr_format!(
                        "已有 {} 项，回车可连续添加",
                        "{} steps · Press Enter to add another",
                        "已有 {} 項，按 Enter 可連續新增",
                        t.steps.len()
                    )))
                }),
            Dialog::SaveFilter => tag("筛选名称", &self.form.title),
            Dialog::Batch => self.batch_actions(cx),
            Dialog::ConfirmBatch(action) => {
                let summary = match action {
                    Bulk::Move(id) => platform_win::tr_format!(
                        "移动到「{}」",
                        "Move to “{}”",
                        "移動到「{}」",
                        list_label(&self.board, id).0
                    ),
                    Bulk::Plan => tr("加入今天，保留原截止时间").into(),
                    Bulk::Finish => tr("标记为已完成").into(),
                    Bulk::Due(None) => tr("清除截止时间").into(),
                    Bulk::Due(Some(t)) => platform_win::tr_format!(
                        "截止时间改为 {}",
                        "Set due date to {}",
                        "截止時間改為 {}",
                        time_label(t, self.at)
                    ),
                };
                column()
                    .gap(px(10.))
                    .child(bold(summary))
                    .child(self.task_preview(self.chosen()))
            }
            Dialog::Template => column()
                .gap(px(10.))
                .child(tag("模板名称", &self.form.title))
                .child(muted(tr("仅保留选中任务之间的先后关系，不复制完成状态。")))
                .child(self.task_preview(self.chosen())),
            Dialog::Templates => self.templates(cx),
            Dialog::Review => self.report(cx),
            Dialog::Alerts => self.alerts(cx),
        }
    }

    pub(super) fn dialog_view(&mut self, dialog: Dialog, w: &Window, cx: &Context<Self>) -> Div {
        let c = colors();
        let linking = dialog == Dialog::Compose && self.form.relation_draft.is_some();
        let (label, submit) = if linking {
            ("选择前置任务", "确定")
        } else {
            caption(dialog)
        };
        let review = !linking
            && dialog == Dialog::Compose
            && editor::needs_review(self.form.title.read(cx).query());
        let submit = if review { "整理后创建" } else { submit };
        let quick = matches!(self.surface, Surface::Quick(_));
        let destructive = matches!(
            dialog,
            Dialog::DeleteList(_) | Dialog::DeleteSmart(_) | Dialog::Trash(_) | Dialog::Erase(_)
        );
        let width = if matches!(
            dialog,
            Dialog::Compose | Dialog::Review | Dialog::Alerts | Dialog::Templates
        ) {
            534.
        } else {
            464.
        };
        let header = if quick {
            self.bar(if linking { label } else { "快记待办" }, cx)
        } else {
            row()
                .px(px(17.))
                .h(px(49.))
                .flex_none()
                .border_b_1()
                .border_color(rgb(c.divider))
                .child(bold(tr(label)).text_size(px(16.)))
                .child(fill())
                .child(
                    small("todo-dismiss", "关闭", "\u{e711}")
                        .track_focus(&self.dialog_first)
                        .on_click(cx.listener(|this, _, w, cx| this.cancel_dialog(w, cx))),
                )
        };
        let mut buttons = row().gap(px(7.)).w_full();
        if let Dialog::Smart(id) = dialog
            && id != 0
        {
            buttons = buttons.child(
                button("smart-delete", "删除智能清单", "\u{e74d}")
                    .text_color(rgb(c.danger))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.dialog = Some(Dialog::DeleteSmart(id));
                        this.error = None;
                        w.focus(&this.dialog_first, cx);
                        cx.notify();
                    })),
            );
        }
        if let Dialog::List(id) = dialog
            && id != 0
        {
            buttons = buttons.child(
                button("delete-list", "删除清单", "\u{e74d}")
                    .text_color(rgb(c.danger))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_dialog(Dialog::DeleteList(id), w, cx)
                    })),
            );
        }
        if dialog == Dialog::Compose && !linking {
            if self.undo.is_some() && !self.form.changed(self.dialog, cx) {
                buttons = buttons.child(
                    small("compose-undo", "撤销上次操作", "\u{e7a7}")
                        .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                );
            }
            buttons = buttons.child(
                button(
                    "todo-continuous",
                    if review {
                        "整理并继续"
                    } else {
                        "保存并继续"
                    },
                    "",
                )
                .text_color(rgb(c.link))
                .on_click(cx.listener(|this, _, w, cx| this.submit(true, w, cx))),
            );
        }
        buttons = buttons.child(fill()).child(
            button(
                "todo-cancel",
                if submit.is_empty() {
                    "关闭"
                } else {
                    "取消"
                },
                "",
            )
            .when(submit.is_empty() && dialog != Dialog::Review, |d| {
                d.track_focus(&self.dialog_last)
            })
            .on_click(cx.listener(|this, _, w, cx| this.cancel_dialog(w, cx))),
        );
        if dialog == Dialog::Review {
            buttons = buttons.child(self.report_buttons(cx));
        }
        if !submit.is_empty() {
            buttons = buttons.child(
                action_button("todo-confirm", submit, "", destructive)
                    .track_focus(&self.dialog_last)
                    .on_click(cx.listener(|this, _, w, cx| this.submit(false, w, cx))),
            );
        }
        let max = if quick {
            w.viewport_size().height
        } else {
            (w.viewport_size().height - px(139.)).max(px(215.))
        };
        let body = if linking {
            self.relation_picker(None, cx)
        } else {
            self.dialog_body(dialog, cx)
        };
        let panel = column()
            .occlude()
            .bg(rgb(c.surface))
            .overflow_hidden()
            .max_h(max)
            .when(quick, |d| d.size_full())
            .when(!quick, |d| {
                d.w(px(width))
                    .max_w_full()
                    .rounded(edge(12.))
                    .border_1()
                    .border_color(rgb(c.divider))
                    .shadow_lg()
            })
            .child(header)
            .child(
                div()
                    .id(if linking {
                        "todo-pick-relations"
                    } else {
                        "todo-dialog-body"
                    })
                    .debug_selector(|| "todo-dialog-body".into())
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(18.))
                    .py(px(14.))
                    .when(quick, |d| d.flex_1())
                    .child(body),
            )
            .child(
                column()
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(c.divider))
                    .px(px(15.))
                    .py(px(10.))
                    .gap(px(6.))
                    .when(self.error.is_some(), |d| d.child(self.error_bar(cx)))
                    .when(
                        self.error.is_none()
                            && matches!(
                                dialog,
                                Dialog::Compose | Dialog::Steps(_) | Dialog::Templates
                            )
                            && self.message.is_some(),
                        |d| {
                            d.child(
                                muted(platform_win::locale::tr_error(
                                    self.message.as_deref().unwrap(),
                                ))
                                .text_color(rgb(c.success)),
                            )
                        },
                    )
                    .child(buttons),
            );
        let back = if quick {
            div().size_full()
        } else {
            veil().p(px(8.))
        };
        div().absolute().inset_0().child(
            back.id("todo-modal")
                .role(Role::Dialog)
                .aria_label(tr(label))
                .tab_group()
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
    }
}
