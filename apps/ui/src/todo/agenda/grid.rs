use super::*;
use gpui::WeakEntity;
use timeline::click;

fn weekdays() -> [&'static str; 7] {
    let cn = ["一", "二", "三", "四", "五", "六", "日"];
    platform_win::locale::pick(cn, ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"], cn)
}

impl Page {
    pub(in crate::todo) fn agenda_view(&self, l: Layout, w: &Window, cx: &Context<Self>) -> Div {
        let mut calendar = card().h_full().flex_1().p(px(5.)).gap(px(2.));
        let a = &self.agenda;
        let mut start = monday(a.date);
        let narrow = l.width < 770.;
        if !a.week {
            start = monday(first_of_month(a.date));
            let mut header = row().h(px(21.)).flex_none();
            for wd in weekdays() {
                header = header.child(muted(wd).flex_1().text_center());
            }
            calendar = calendar.child(header);
        }
        // The full day list stays accessible even at the minimum window
        // height where only counts fit in each square.
        let extra =
            if self.search.is_some() || self.smart.is_some() || self.filter != Filter::default() {
                44.
            } else {
                0.
            };
        let chips = if a.week {
            if l.width > 970. {
                3
            } else if narrow {
                1
            } else {
                2
            }
        } else {
            let h: f32 = w.viewport_size().height.into();
            ((h - 250. - extra) / 6. - 24.)
                .div_euclid(20.)
                .clamp(0., 3.) as usize
        };
        for r in 0..if a.week { 7 } else { 6 } {
            let mut strip = row().flex_1().min_h_0().w_full().gap(px(2.));
            for col in 0..if a.week { 1 } else { 7 } {
                let date = start + if a.week { r } else { r * 7 + col };
                strip = if (MIN..=MAX).contains(&date) {
                    strip.child(self.agenda_cell(date, chips, narrow, cx))
                } else {
                    strip.child(fill())
                };
            }
            calendar = calendar.child(strip);
        }
        row()
            .flex_1()
            .min_h_0()
            .h_full()
            .gap(px(9.))
            .child(calendar)
            .child(
                self.agenda_list(cx)
                    .w(px((l.width * 0.29).clamp(182., 318.)))
                    .flex_none(),
            )
    }

    fn agenda_cell(&self, date: i64, limit: usize, narrow: bool, cx: &Context<Self>) -> Button {
        let a = &self.agenda;
        let ids = a.ids(Some(date));
        let c = colors();
        let full = format_day(date);
        let in_month = a.week || first_of_month(a.date) == first_of_month(date);
        let active = a.active() == Some(date);
        let today = date == day(self.at);
        let label = if a.week {
            format!(
                "{}  {}",
                weekdays()[(date - monday(date)) as usize],
                &full[5..]
            )
        } else {
            full[8..].trim_start_matches('0').to_string()
        };
        let mut caption = row().flex_none().gap(px(2.)).child(
            bold(label)
                .text_size(px(if narrow { 12. } else { 13. }))
                .text_color(rgb(if today || active {
                    c.link
                } else if in_month {
                    c.ink
                } else {
                    c.secondary
                })),
        );
        if !ids.is_empty() {
            caption = caption.child(fill()).child(
                text(if ids.len() > 99 && narrow && !a.week {
                    "99+".into()
                } else {
                    ids.len().to_string()
                })
                .text_size(px(11.))
                .text_color(rgb(c.link)),
            );
        }
        let mut cell = tap(("agenda-cell", (date - MIN) as usize), full)
            .flex_1()
            .h_full()
            .min_h_0()
            .items_start()
            .gap(px(1.))
            .px(px(if narrow { 3. } else { 5. }))
            .overflow_hidden()
            .when(!a.week, |d| d.flex_col().pt(px(1.)))
            .when(a.week, |d| d.items_center().gap(px(6.)))
            .bg(rgb(if active {
                c.selected
            } else if in_month {
                c.raised
            } else {
                c.canvas
            }))
            .when(active, |d| d.border_color(rgb(c.link)))
            .when(today && !active, |d| d.border_color(rgb(c.outline)))
            .child(if a.week {
                caption.w(px(96.))
            } else {
                caption.w_full()
            })
            .on_click(cx.listener(move |this, _, w, cx| {
                this.agenda.select(Some(date));
                w.focus(&this.focus, cx);
                cx.notify();
            }));
        for &id in ids.iter().take(limit) {
            if let Some(t) = self.rows.task(&self.board, id) {
                let ink = if t.due.is_some_and(|v| v < self.at) {
                    c.danger
                } else if t.star {
                    c.warning
                } else {
                    c.link
                };
                let chip = row()
                    .id(("agenda-chip", id as usize))
                    .debug_selector(move || format!("agenda-chip-{id}").into())
                    .cursor(gpui::CursorStyle::OpenHand)
                    .on_drag(self.agenda_drag(t), |v, _, _, cx| cx.new(|_| v.clone()))
                    .gap(px(3.))
                    .px(px(3.))
                    .h(px(19.))
                    .rounded(edge(4.))
                    .bg(rgb(ink).alpha(0.10))
                    .text_color(rgb(ink))
                    .when(a.week, |d| d.flex_1())
                    .when(!a.week, |d| d.w_full().flex_none())
                    .child(text(t.title.clone()).text_size(px(12.)))
                    .on_click(click(&cx.weak_entity(), move |this, w, cx| {
                        this.open_task(id, w, cx)
                    }));
                cell = cell.child(chip);
            }
        }
        self.agenda_target(cell, Some(date), cx)
    }

    fn agenda_list(&self, cx: &Context<Self>) -> Div {
        let a = &self.agenda;
        let c = colors();
        let date = format_day(a.date);
        let owner = cx.weak_entity();
        let count = a.ids(a.active()).len();
        let mut panel = card()
            .h_full()
            .p(px(6.))
            .gap(px(4.))
            .child(
                row()
                    .gap(px(4.))
                    .flex_none()
                    .child(
                        tap("agenda-current", tr("选中日期"))
                            .flex_1()
                            .px(px(4.))
                            .when(!a.backlog, |d| {
                                d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                            })
                            .child(bold(date[5..].to_owned()))
                            .child(muted(a.ids(Some(a.date)).len().to_string()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agenda.select(Some(this.agenda.date));
                                cx.notify();
                            })),
                    )
                    .child(
                        self.agenda_target(button("agenda-backlog", a.axis.empty(), ""), None, cx)
                            .px(px(4.))
                            .when(a.backlog, |d| {
                                d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                            })
                            .child(muted(a.ids(None).len().to_string()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agenda.select(None);
                                cx.notify();
                            })),
                    ),
            )
            .child(line());
        if count == 0 {
            let why = if !a.backlog {
                "此日暂无任务"
            } else if a.axis == Axis::Plan {
                "没有未排期任务"
            } else {
                "所有任务都有截止时间"
            };
            panel = panel.child(
                column()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap(px(8.))
                    .child(muted(tr(why)))
                    .child(
                        button("agenda-create", "新建待办", "\u{e710}")
                            .text_color(rgb(c.link))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.open_dialog(Dialog::Compose, w, cx)
                            })),
                    ),
            );
        } else {
            panel = panel.child(
                gpui::uniform_list("agenda-items", count, move |range, _, cx| {
                    owner
                        .update(cx, |this, _| {
                            let ids = this.agenda.ids(this.agenda.active());
                            range
                                .filter_map(|i| {
                                    let task = this.rows.task(&this.board, *ids.get(i)?)?;
                                    Some(this.agenda_item(task, &owner))
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                })
                .track_scroll(&a.scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            );
        }
        panel.when(count > 0, |d| {
            d.child(muted(tr("拖动任务到日期上")).text_center().flex_none())
        })
    }

    fn agenda_item(&self, t: &Task, owner: &WeakEntity<Page>) -> Div {
        let id = t.id;
        let c = colors();
        let slot = self.agenda.axis.picker(id);
        let subtitle = if !self.rows.status(id).ready {
            self.rows.waiting(&self.board, t)
        } else if let Some(due) = t.due {
            time_label(due, self.at)
        } else {
            list_label(&self.board, t.list).0.to_owned()
        };
        row()
            .w_full()
            .h(px(49.))
            .gap(px(3.))
            .child(
                self.checkbox(t, ("agenda-done", id as usize))
                    .on_click(click(owner, move |this, w, cx| this.check(id, w, cx))),
            )
            .child(
                tap(("agenda-open", id as usize), t.title.clone())
                    .cursor(gpui::CursorStyle::OpenHand)
                    .on_drag(self.agenda_drag(t), |v, _, _, cx| cx.new(|_| v.clone()))
                    .flex_1()
                    .h_full()
                    .px(px(1.))
                    .child(
                        column()
                            .flex_1()
                            .child(text(t.title.clone()))
                            .child(muted(subtitle)),
                    )
                    .on_click(click(owner, move |this, w, cx| this.open_task(id, w, cx))),
            )
            .child(
                small(("agenda-move", id as usize), "调整日期", "\u{e787}")
                    .text_color(rgb(c.secondary))
                    .on_click(click(owner, move |this, w, cx| {
                        this.open_dialog(Dialog::When(slot), w, cx)
                    })),
            )
    }
}
