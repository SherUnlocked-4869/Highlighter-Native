use super::*;
use platform_win::locale::tr;
use session::Then;

pub(super) fn repeat_label(value: Option<Repeat>) -> String {
    match value {
        None => tr("不重复").into(),
        Some(Repeat::Daily) => tr("每天").into(),
        Some(Repeat::Weekdays) => tr("周一至周五").into(),
        Some(Repeat::Weekly) => tr("每周").into(),
        Some(Repeat::Monthly) => tr("每月").into(),
        Some(Repeat::After(days)) => platform_win::tr_format!(
            "完成 {days} 天后",
            "{days} days after completion",
            "完成 {days} 天後"
        ),
    }
}

fn setting(id: &'static str, name: &'static str, mark: &'static str, value: Div) -> Button {
    let c = colors();
    tap(id, platform_win::locale::tr(name))
        .w_full()
        .flex_none()
        .px(px(5.))
        .h(px(if compact() { 29. } else { 35. }))
        .gap(px(7.))
        .child(glyph(mark, 14., rgb(c.secondary)))
        .child(
            text(platform_win::locale::tr(name))
                .flex_none()
                .text_color(rgb(c.secondary)),
        )
        .child(fill())
        .child(value)
}

impl Page {
    fn time_setting(&self, slot: DateSlot, value: Option<i64>, cx: &Context<Self>) -> Div {
        let (key, label, g, empty) = match slot {
            DateSlot::Plan(_) => ("todo-plan-day", "计划日期", "\u{e787}", "未排期"),
            DateSlot::Start(_) => ("todo-start", "可做时间", "\u{e823}", "随时"),
            DateSlot::Due(_) => ("todo-due", "截止时间", "\u{e787}", "无截止"),
            _ => ("todo-remind", "提醒", "\u{ea8f}", "未设置"),
        };
        let c = colors();
        let ink = if value.is_none() {
            c.secondary
        } else if matches!(slot, DateSlot::Due(_)) && value.is_some_and(|d| d < self.at) {
            c.danger
        } else {
            c.link
        };
        let title = value.map_or_else(
            || tr(empty).into(),
            |t| {
                if matches!(slot, DateSlot::Plan(_)) {
                    format_day(t)
                } else if matches!(slot, DateSlot::Due(_) | DateSlot::Batch) {
                    time_label(t, self.at)
                } else {
                    model::minute_label(t, self.at)
                }
            },
        );
        dates::trigger(
            setting(key, label, g, text(title).text_color(rgb(ink))).child(glyph(
                "\u{e70d}",
                10.,
                rgb(c.outline),
            )),
            cx,
            move |this, anchor, w, cx| {
                this.open_dialog(Dialog::When(slot), w, cx);
                if let Some(picker) = &mut this.form.picker {
                    picker.anchor = anchor;
                }
            },
        )
    }

    fn relation_rows(&self, t: &Task, cx: &Context<Self>) -> Div {
        let id = t.id;
        let c = colors();
        let prev = t
            .deps
            .iter()
            .copied()
            .filter(|&id| {
                self.rows
                    .task(&self.board, id)
                    .is_some_and(|p| p.trash.is_none())
            })
            .collect::<Vec<_>>();
        let after = self.rows.following(&self.board, id);
        let done = prev
            .iter()
            .filter(|&&p| {
                self.rows
                    .task(&self.board, p)
                    .is_some_and(|t| t.done.is_some())
            })
            .count();
        let mut links = column().gap(px(4.)).child(
            row()
                .child(glyph("\u{e8f1}", 14., rgb(c.secondary)))
                .child(bold(tr("先后关系")).ml(px(7.)))
                .child(fill())
                .child(
                    button("todo-graph", "关系图", "\u{e8f1}")
                        .px(px(4.))
                        .text_size(px(12.))
                        .text_color(rgb(c.link))
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.open_graph(Some(id), w, cx)),
                        ),
                )
                .child(
                    button("todo-link", "添加关系", "\u{e710}")
                        .text_color(rgb(c.link))
                        .text_size(px(12.))
                        .px(px(4.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_dialog(Dialog::Relation(id), w, cx)
                        })),
                ),
        );
        if prev.is_empty() && after.is_empty() {
            return links.child(muted(tr("可直接开始，或为任务指定前置")).pl(px(3.)));
        }
        for (pre, ids) in [(true, Arc::<[u64]>::from(prev)), (false, after)] {
            if ids.is_empty() {
                continue;
            }
            let label = if pre {
                platform_win::tr_format!(
                    "前置任务 · 已完成 {done}/{}",
                    "Prerequisites · {done}/{} done",
                    "前置任務 · 已完成 {done}/{}",
                    ids.len()
                )
            } else {
                platform_win::tr_format!(
                    "后续任务 · {} 项",
                    "Following tasks · {}",
                    "後續任務 · {} 項",
                    ids.len()
                )
            };
            links = links.child(muted(label).mt(px(3.)));
            let owner = cx.weak_entity();
            let n = ids.len();
            let key = if pre {
                "todo-prerequisites"
            } else {
                "todo-following"
            };
            let list = div()
                .ml(px(6.))
                .pl(px(6.))
                .border_l_1()
                .border_color(rgb(c.divider))
                .child(
                    gpui::uniform_list((key, id as usize), n, move |range, _, cx| {
                        let Some(page) = owner.upgrade() else {
                            return Vec::new();
                        };
                        let page = page.read(cx);
                        range
                            .map(|index| {
                                let other = ids[index];
                                let Some(target) = page.rows.task(&page.board, other) else {
                                    return div().h(px(28.));
                                };
                                let finished = target.done.is_some();
                                let mark = if finished {
                                    "\u{e930}"
                                } else if page.rows.status(other).ready {
                                    "\u{ea3b}"
                                } else {
                                    "\u{e72e}"
                                };
                                let (task, dependency) =
                                    if pre { (id, other) } else { (other, id) };
                                row()
                                    .w_full()
                                    .h(px(28.))
                                    .child(
                                        tap(
                                            (
                                                if pre { "todo-pre" } else { "todo-post" },
                                                other as usize,
                                            ),
                                            target.title.clone(),
                                        )
                                        .flex_1()
                                        .px(px(4.))
                                        .gap(px(7.))
                                        .h(px(28.))
                                        .child(glyph(
                                            mark,
                                            12.,
                                            rgb(if finished { c.success } else { c.secondary }),
                                        ))
                                        .child(text(target.title.clone()).when(finished, |d| {
                                            d.line_through().text_color(rgb(c.secondary))
                                        }))
                                        .on_click(
                                            timeline::click(&owner, move |this, w, cx| {
                                                this.open_task(other, w, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        small(
                                            (
                                                if pre { "remove-pre" } else { "remove-post" },
                                                other as usize,
                                            ),
                                            "解除关系",
                                            "\u{e711}",
                                        )
                                        .size(px(24.))
                                        .on_click(
                                            timeline::click(&owner, move |this, w, cx| {
                                                this.save(
                                                    Change::Relate(task, dependency, false),
                                                    Then::Stay,
                                                    w,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    )
                            })
                            .collect::<Vec<_>>()
                    })
                    .w_full()
                    .h(px(n.min(7) as f32 * 28.)),
                );
            links = links.child(list);
        }
        links
    }

    fn steps(&self, t: &Task, cx: &Context<Self>) -> Div {
        let c = colors();
        let id = t.id;
        let mut steps = column().gap(px(4.)).child(
            row()
                .child(bold(tr("子步骤")))
                .child(
                    muted(format!(
                        "{}/{}",
                        t.steps.iter().filter(|s| s.done).count(),
                        t.steps.len()
                    ))
                    .ml(px(7.)),
                )
                .child(fill())
                .child(
                    small("todo-step-add", "新增子步骤", "\u{e710}").on_click(cx.listener(
                        move |this, _, w, cx| {
                            this.open_dialog(Dialog::Steps(id), w, cx);
                        },
                    )),
                ),
        );
        for (i, s) in t.steps.iter().enumerate() {
            steps = steps.child(
                row()
                    .child(
                        tap(("todo-step", i), s.title.clone())
                            .flex_1()
                            .px(px(3.))
                            .child(glyph(
                                if s.done { "\u{e73a}" } else { "\u{e739}" },
                                14.,
                                rgb(if s.done { c.success } else { c.secondary }),
                            ))
                            .child(text(s.title.clone()).when(s.done, |d| d.line_through()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.edit(
                                    id,
                                    move |task| {
                                        if let Some(step) = task.steps.get_mut(i) {
                                            step.done = !step.done;
                                        }
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    )
                    .when(t.active(), |row| {
                        row.child(
                            small(("todo-step-promote", i), "转为独立任务", "\u{e8a7}").on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.save(Change::Promote(id, i), Then::Stay, w, cx);
                                }),
                            ),
                        )
                    })
                    .child(
                        small(("todo-step-drop", i), "删除步骤", "\u{e711}").on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.edit(
                                    id,
                                    move |task| {
                                        if i < task.steps.len() {
                                            task.steps.remove(i);
                                        }
                                    },
                                    w,
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        }
        steps
    }

    pub(super) fn locate_source(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(reference) = self.board.get(id).and_then(|t| {
            t.reference.clone().or_else(|| {
                (!t.original.is_empty()).then(|| model::Reference {
                    kind: "网址".into(),
                    target: t.original.clone(),
                    offset_ms: None,
                })
            })
        }) {
            self.open_reference(&reference, w, cx);
        }
        cx.notify();
    }

    fn detail_actions(&self, t: &Task, cx: &Context<Self>) -> Div {
        let c = colors();
        let id = t.id;
        let mut bar = row()
            .flex_none()
            .h(px(45.))
            .px(px(10.))
            .gap(px(4.))
            .border_t_1()
            .border_color(rgb(c.divider));
        if t.trash.is_some() {
            return bar
                .child(
                    button("todo-restore", "恢复任务", "\u{e7a7}")
                        .text_color(rgb(c.link))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.save(Change::Restore(id), Then::Stay, w, cx)
                        })),
                )
                .child(fill())
                .child(
                    button("todo-erase", "永久删除", "\u{e74d}")
                        .text_color(rgb(c.danger))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_dialog(Dialog::Erase(id), w, cx)
                        })),
                );
        }
        if let Some(r) = &t.reference {
            bar = bar.child(
                tap("todo-source", tr("回到来源"))
                    .flex_1()
                    .px(px(4.))
                    .text_color(rgb(c.link))
                    .child(glyph("\u{e71b}", 13., rgb(c.link)))
                    .child(text(platform_win::tr_format!(
                        "打开{}",
                        "Open {}",
                        "開啟{}",
                        tr(&r.kind)
                    )))
                    .on_click(cx.listener(move |this, _, w, cx| this.locate_source(id, w, cx))),
            );
        } else if !t.original.is_empty() {
            bar = bar.child(
                button("todo-url", "打开原链接", "\u{e71b}")
                    .text_color(rgb(c.link))
                    .on_click(cx.listener(move |this, _, w, cx| this.locate_source(id, w, cx))),
            );
        } else if !t.source.is_empty() {
            bar = bar.child(
                muted(platform_win::tr_format!(
                    "来自{}",
                    "From {}",
                    "來自{}",
                    tr(&t.source)
                ))
                .flex_1(),
            );
        } else {
            bar = bar.child(
                button("todo-attach", "关联文件", "\u{e723}")
                    .text_color(rgb(c.secondary))
                    .on_click(cx.listener(move |this, _, w, cx| this.attach(id, w, cx))),
            );
        }
        bar.child(fill())
            .child(
                small("todo-copy", "复制任务", "\u{e8c8}").on_click(cx.listener(
                    move |this, _, w, cx| {
                        this.save(Change::Duplicate(id), Then::Stay, w, cx);
                    },
                )),
            )
            .child(
                small("todo-delete", "删除任务", "\u{e74d}").on_click(cx.listener(
                    move |this, _, w, cx| {
                        if this.board.deletion_dependents(id).is_empty() {
                            this.save(Change::Trash(id, false), Then::Stay, w, cx);
                        } else {
                            this.open_dialog(Dialog::Trash(id), w, cx);
                        }
                    },
                )),
            )
    }

    pub(super) fn attach(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match source::pick_file(w) {
            Ok(Some(r)) => self.edit(id, |t| t.reference = Some(r), w, cx),
            Err(e) => self.fail(e, cx),
            _ => cx.notify(),
        }
    }

    pub(super) fn detail(&self, t: &Task, cx: &Context<Self>) -> Div {
        let id = t.id;
        let c = colors();
        let editable = t.trash.is_none();
        let plan = t.plan == Some(day(self.at));
        let ready = self.rows.status(id).ready;
        let header = row()
            .flex_none()
            .h(px(44.))
            .border_b_1()
            .border_color(rgb(c.divider))
            .px(px(12.))
            .gap(px(4.))
            .child(bold(tr("任务详情")))
            .child(fill())
            .when(editable, |d| {
                d.child(self.menu_trigger(
                    small("task-more", "更多任务操作", "\u{e712}"),
                    Menu::Detail,
                    cx,
                ))
            })
            .child(
                small("close-inspector", "关闭详情", "\u{e711}").on_click(cx.listener(
                    |this, _, w, cx| {
                        this.selected = None;
                        this.menu = None;
                        w.focus(&this.focus, cx);
                        cx.notify();
                    },
                )),
            );
        let mut body = column()
            .flex_none()
            .px(px(13.))
            .py(px(10.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(4.))
                    .items_start()
                    .child(
                        self.checkbox(t, "inspector-check")
                            .on_click(cx.listener(move |this, _, w, cx| this.check(id, w, cx))),
                    )
                    .child(
                        div()
                            .id("inspector-title")
                            .flex_1()
                            .min_w_0()
                            .pt(px(4.))
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(t.title.clone())
                            .when(editable, |d| {
                                d.role(Role::Button)
                                    .tab_index(0)
                                    .aria_label(tr("编辑标题和备注"))
                                    .cursor_pointer()
                                    .hover(move |d| d.text_color(rgb(c.link)))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.open_dialog(Dialog::Edit(id), w, cx)
                                    }))
                            }),
                    )
                    .when(editable, |d| {
                        d.child(timeline::star_button("task-star-detail", t.star).on_click(
                            cx.listener(move |this, _, w, cx| {
                                this.edit(id, |t| t.star = !t.star, w, cx)
                            }),
                        ))
                    }),
            )
            .child(creation_stamp(t.created).pl(px(5.)))
            .child(
                div()
                    .id("inspector-notes")
                    .px(px(5.))
                    .py(px(5.))
                    .text_color(rgb(c.secondary))
                    .child(if t.notes.is_empty() {
                        tr("添加备注…").to_owned()
                    } else {
                        t.notes.clone()
                    })
                    .when(editable, |d| {
                        d.cursor_pointer()
                            .rounded(edge(5.))
                            .hover(move |d| d.bg(rgb(c.hover)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_dialog(Dialog::Edit(id), w, cx)
                            }))
                    }),
            );
        if editable {
            if t.active() && !ready {
                body = body.child(
                    div()
                        .bg(rgb(c.raised))
                        .text_color(rgb(c.warning))
                        .p(px(8.))
                        .rounded(edge(6.))
                        .child(self.rows.waiting(&self.board, t)),
                );
            }
            let mut fields = column().flex_none().child(
                self.menu_trigger(
                    setting(
                        "todo-move",
                        "所属清单",
                        "\u{e8b7}",
                        folder(&self.board, t.list),
                    )
                    .child(glyph("\u{e76c}", 10., rgb(c.outline))),
                    Menu::Move,
                    cx,
                ),
            );
            if t.active() {
                fields = fields
                    .child(
                        setting(
                            "todo-plan",
                            "加入今天",
                            "\u{e706}",
                            row()
                                .w(px(30.))
                                .h(px(17.))
                                .p(px(3.))
                                .rounded(px(9.))
                                .bg(rgb(if plan { c.primary } else { c.outline }))
                                .when(plan, |d| d.justify_end())
                                .child(div().size(px(11.)).rounded(px(6.)).bg(rgb(c.on_primary))),
                        )
                        .aria_toggled(if plan { Toggled::True } else { Toggled::False })
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.edit(id, |t| t.plan = (!plan).then(|| day(now())), w, cx)
                        })),
                    )
                    .child(self.time_setting(DateSlot::Plan(id), t.plan, cx))
                    .child(self.time_setting(DateSlot::Start(id), t.start, cx))
                    .child(self.time_setting(DateSlot::Due(id), t.due, cx))
                    .child(self.time_setting(DateSlot::Reminder(id), t.remind, cx))
                    .child(
                        setting(
                            "todo-alarms",
                            "多次提醒",
                            "\u{e823}",
                            text(if t.alarm_count() == 0 {
                                tr("添加提醒").into()
                            } else {
                                platform_win::tr_format!(
                                    "{} 个提醒",
                                    "{} reminders",
                                    "{} 個提醒",
                                    t.alarm_count()
                                )
                            })
                            .text_color(rgb(colors().link)),
                        )
                        .child(glyph("\u{e76c}", 10., rgb(colors().outline)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_dialog(Dialog::Alarms(id), w, cx)
                        })),
                    )
                    .when(t.repeat.is_some(), |d| {
                        d.child(
                            setting(
                                "todo-repeat",
                                "重复",
                                "\u{e8ee}",
                                text(repeat_label(t.repeat)),
                            )
                            .on_click(cx.listener(
                                move |this, _, w, cx| this.open_dialog(Dialog::Repeat(id), w, cx),
                            )),
                        )
                    });
            } else if let Some(done) = t.done {
                fields = fields.child(
                    muted(format!(
                        "{} · {}",
                        tr(if t.skipped { "已跳过" } else { "已完成" }),
                        format_time(done)
                    ))
                    .px(px(6.))
                    .py(px(5.)),
                );
            }
            body = body
                .child(line())
                .child(fields)
                .child(line())
                .child(self.relation_rows(t, cx));
            if !t.tags.is_empty() {
                body = body.child(
                    button("edit-tags", "标签", "\u{e8ec}")
                        .flex_none()
                        .justify_start()
                        .child(text(editor::tags_text(t)).text_color(rgb(c.link)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_dialog(Dialog::Tags(id), w, cx)
                        })),
                );
            }
            if !t.steps.is_empty() {
                body = body.child(line()).child(self.steps(t, cx));
            }
            if !t.original.is_empty() {
                body = body
                    .child(line())
                    .child(muted(tr("原链接")))
                    .child(text(t.original.clone()));
            }
            if let Some(r) = &t.reference {
                body = body.child(muted(platform_win::tr_format!(
                    "已关联 · {}",
                    "Linked · {}",
                    "已關聯 · {}",
                    tr(&r.kind)
                )));
                if let Some(ms) = r.offset_ms {
                    body = body.child(muted(format!(
                        "标记位置  {:02}:{:02}:{:02}",
                        ms / 3600000,
                        ms / 60000 % 60,
                        ms / 1000 % 60
                    )));
                } else if matches!(r.kind.as_str(), "文件" | "网址") {
                    body = body.child(text(r.target.clone()));
                }
            }
        }
        card()
            .child(header)
            .child(
                div()
                    .id("task-detail-scroll")
                    .debug_selector(|| "task-detail-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_scroll)
                    .child(body),
            )
            .child(self.detail_actions(t, cx))
    }
}
