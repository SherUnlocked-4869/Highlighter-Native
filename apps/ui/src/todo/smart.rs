use super::*;
use model::{Criterion, Rule, SmartList};
use platform_win::locale::tr;

pub(super) fn from_filter(f: &Filter) -> SmartList {
    let mut s = SmartList {
        list: f.list,
        tag: f.tag.clone(),
        query: f.query.clone(),
        ..Default::default()
    };
    if f.star {
        s.rules.push(Rule {
            kind: Criterion::Starred,
            exclude: false,
        });
    }
    if f.week {
        s.rules.push(Rule {
            kind: Criterion::DueSoon,
            exclude: false,
        });
    }
    s
}

impl Page {
    pub(super) fn smart_rail(&self, owner: &Entity<Self>) -> Div {
        let c = colors();
        let weak = owner.downgrade();
        let mut rail = column().pt(px(7.)).gap(px(2.)).child(
            row()
                .pl(px(13.))
                .pr(px(4.))
                .child(
                    muted(tr("智能清单"))
                        .flex_1()
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(
                    small("new-smart-list", "新建智能清单", "\u{e710}").on_click(timeline::click(
                        &weak,
                        |this, w, cx| {
                            cx.emit(Event::DismissDrawer);
                            this.open_dialog(Dialog::Smart(0), w, cx);
                        },
                    )),
                ),
        );
        for s in &self.board.smart_lists {
            let id = s.id;
            let active = self.smart == Some(id);
            rail = rail.child(
                row()
                    .w_full()
                    .rounded(edge(7.))
                    .when(active, |d| d.bg(rgb(c.selected)))
                    .child(
                        tap(("smart-open", id as usize), s.name.clone())
                            .flex_1()
                            .child(glyph("\u{e71c}", 14., rgb(c.link)))
                            .child(text(s.name.clone()).flex_1())
                            .child(muted(self.rows.smart.count(id).to_string()))
                            .on_click(timeline::click(&weak, move |this, w, cx| {
                                cx.emit(Event::DismissDrawer);
                                this.graph = None;
                                this.selected = None;
                                this.view = View::All;
                                this.menu = None;
                                this.search = None;
                                this.multi = false;
                                this.checked.clear();
                                this.rows.folded.clear();
                                this.filter = Filter::default();
                                this.smart = (!active).then_some(id);
                                this.refresh(false, cx);
                                w.focus(&this.focus, cx);
                            })),
                    )
                    .child(
                        small(("smart-edit", id as usize), "编辑智能清单", "\u{e712}")
                            .size(px(22.))
                            .on_click(timeline::click(&weak, move |this, w, cx| {
                                cx.emit(Event::DismissDrawer);
                                this.open_dialog(Dialog::Smart(id), w, cx);
                            })),
                    ),
            );
        }
        rail
    }

    pub(super) fn smart_editor(&self, cx: &Context<Self>) -> Div {
        use Criterion::*;
        let s = &self.form.smart;
        let c = colors();
        let mut mode = row()
            .gap(px(5.))
            .child(muted(tr("未完成任务")))
            .child(fill());
        for (any, key, label) in [
            (false, "smart-all", "满足全部"),
            (true, "smart-any", "满足任一"),
        ] {
            mode = mode.child(
                button(key, label, "")
                    .border_color(rgb(c.divider))
                    .when(s.any == any, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.form.smart.any = any;
                        this.mark(cx);
                        cx.notify();
                    })),
            );
        }
        let mut body = column()
            .gap(px(8.))
            .child(tag("智能清单名称", &self.form.title))
            .child(mode)
            .child(muted(tr("点击条件可依次切换为包含、排除和不限。")));
        let conditions = [
            [
                (Starred, "已星标"),
                (Ready, "可立即做"),
                (Waiting, "等待中"),
            ],
            [
                (PlannedToday, "计划今天"),
                (PastPlan, "计划已过"),
                (Unplanned, "未排期"),
            ],
            [
                (DueToday, "今天截止"),
                (DueSoon, "未来七天截止"),
                (Overdue, "已逾期"),
            ],
            [
                (NoDeadline, "无截止"),
                (HasReminder, "有提醒"),
                (Recurring, "重复任务"),
            ],
            [
                (HasSteps, "有步骤"),
                (HasDependencies, "有前置"),
                (HasSource, "有来源"),
            ],
        ];
        for (r, fields) in conditions.into_iter().enumerate() {
            let mut line = row().gap(px(5.));
            for (col, (kind, name)) in fields.into_iter().enumerate() {
                let state = s.rules.iter().find(|v| v.kind == kind).map(|v| v.exclude);
                let (ink, mark) = match state {
                    None => (c.secondary, "\u{e739}"),
                    Some(false) => (c.link, "\u{e73e}"),
                    Some(true) => (c.danger, "\u{e711}"),
                };
                line = line.child(
                    tap(("smart-rule", r * 3 + col), tr(name))
                        .flex_1()
                        .px(px(6.))
                        .border_color(rgb(c.divider))
                        .when(state.is_some(), |d| {
                            d.bg(rgb(ink).alpha(0.09)).text_color(rgb(ink))
                        })
                        .child(glyph(mark, 12., rgb(ink)))
                        .child(text(tr(name)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let rules = &mut this.form.smart.rules;
                            if let Some(i) = rules.iter().position(|v| v.kind == kind) {
                                if rules[i].exclude {
                                    rules.remove(i);
                                } else {
                                    rules[i].exclude = true;
                                }
                            } else {
                                rules.push(Rule {
                                    kind,
                                    exclude: false,
                                });
                            }
                            this.mark(cx);
                            cx.notify();
                        })),
                );
            }
            body = body.child(line);
        }
        body.child(
            row()
                .gap(px(8.))
                .child(tag("标签", &self.form.extra))
                .child(tag("关键词", &self.form.date)),
        )
        .child(muted(tr("所属清单")))
        .child(self.form_lists(true, cx).flex_none())
    }
}
