//! Reminder manager. Each add, edit or removal uses the existing guarded
//! single-task transaction. Returning from a picker refreshes its source.
use super::*;
use model::{Alarm, AlarmTime, MAX_ADVANCE, MAX_REMINDERS};
use platform_win::locale::tr;
use session::Then;

pub(super) fn duration_parts(minutes: u32) -> (u32, u32) {
    let unit = if minutes > 0 && minutes.is_multiple_of(1440) {
        1440
    } else if minutes > 0 && minutes.is_multiple_of(60) {
        60
    } else {
        1
    };
    (minutes / unit, unit)
}

fn duration(minutes: u32) -> String {
    let (n, unit) = duration_parts(minutes);
    match unit {
        _ if n == 0 => tr("截止时").into(),
        1440 => platform_win::tr_format!("提前 {n} 天", "{n} d before", "提前 {n} 天"),
        60 => platform_win::tr_format!("提前 {n} 小时", "{n} h before", "提前 {n} 小時"),
        _ => platform_win::tr_format!("提前 {n} 分钟", "{n} min before", "提前 {n} 分鐘"),
    }
}

pub(super) fn offset(f: &Form, cx: &App) -> Result<u32, String> {
    f.extra
        .read(cx)
        .query()
        .trim()
        .parse::<u32>()
        .ok()
        .and_then(|n| n.checked_mul(f.alarm_unit))
        .filter(|&n| n <= MAX_ADVANCE)
        .ok_or_else(|| "请输入非负整数，最多提前 365 天。".into())
}

pub(super) fn update(t: &mut Task, index: Option<usize>, when: AlarmTime) -> Result<(), String> {
    let a = Alarm::new(when);
    if let Some(i) = index {
        *t.alarms.get_mut(i).ok_or("提醒已更改，请重新打开。")? = a;
    } else {
        t.alarms.push(a);
    }
    Ok(())
}

impl Page {
    fn open_alarm_picker(
        &mut self,
        id: u64,
        dialog: Dialog,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.form_task(id) {
            self.fail(e, cx);
            return;
        }
        self.open_dialog(dialog, w, cx);
        self.form.alarm_parent = Some(id);
    }
    fn remove_alarm(
        &mut self,
        id: u64,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut t = match self.form_task(id) {
            Ok(t) => t,
            Err(e) => {
                self.fail(e, cx);
                return;
            }
        };
        if let Some(i) = index {
            if i >= t.alarms.len() {
                return;
            }
            t.alarms.remove(i);
        } else {
            t.set_reminder(None);
        }
        self.save(Change::Edit(t), Then::Reopen(Dialog::Alarms(id)), w, cx);
    }

    pub(super) fn advance_picker(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let f = &self.form;
        let mut presets = row().gap(px(4.));
        for (i, n) in [0, 15, 30, 60, 1440].into_iter().enumerate() {
            let name = duration(n);
            presets = presets.child(
                tap(("alarm-preset", i), name.clone())
                    .flex_1()
                    .px(px(3.))
                    .justify_center()
                    .bg(rgb(c.raised))
                    .child(text(name).text_size(px(12.)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let (m, unit) = duration_parts(n);
                        this.form.alarm_unit = unit;
                        input::sync_text(&this.form.extra, &m.to_string(), w, cx);
                        this.error = None;
                        this.mark(cx);
                        cx.notify();
                    })),
            );
        }
        let mut form = row().gap(px(5.)).child(tag("提前时间", &f.extra));
        for (i, (n, key)) in [(1, "分钟"), (60, "小时"), (1440, "天")]
            .into_iter()
            .enumerate()
        {
            form = form.child(
                button(("alarm-unit", i), key, "")
                    .mt(px(20.))
                    .when(f.alarm_unit == n, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.form.alarm_unit = n;
                        this.error = None;
                        this.mark(cx);
                        cx.notify();
                    })),
            );
        }
        let due = f.original.as_ref().and_then(|t| t.due);
        let mut d = column().gap(px(10.)).child(presets).child(form);
        if let Some(at) = due {
            d = d.child(muted(platform_win::tr_format!(
                "截止于 {}",
                "Due {}",
                "截止於 {}",
                format_time(at)
            )));
            if let Ok(n) = offset(f, cx) {
                let m = at - i64::from(n);
                d = d.child(
                    bold(platform_win::tr_format!(
                        "将在 {} 提醒",
                        "Notify at {}",
                        "將在 {} 提醒",
                        format_time(m)
                    ))
                    .text_color(rgb(if m <= self.at {
                        c.warning
                    } else {
                        c.link
                    })),
                );
                if m <= self.at {
                    d = d.child(muted(tr("这个时间已过，保存后会尽快提醒。")));
                }
            }
        } else {
            d = d.child(muted(tr("暂无截止时间，规则将暂停。")));
        }
        d
    }

    pub(super) fn alarms(&self, cx: &Context<Self>) -> Div {
        let Some(t) = self.form.original.as_ref() else {
            return column().child(muted(tr("找不到此任务")));
        };
        let c = colors();
        let id = t.id;
        let mut d = column().gap(px(8.)).child(bold(t.title.clone())).child(
            row()
                .gap(px(4.))
                .child(muted(tr("截止时间")))
                .child(fill())
                .child(
                    tap("alarm-deadline", tr("设置截止时间"))
                        .text_color(rgb(c.link))
                        .child(text(
                            t.due
                                .map(format_time)
                                .unwrap_or_else(|| tr("设置截止时间").into()),
                        ))
                        .child(glyph("\u{e70f}", 12., rgb(c.link)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_alarm_picker(id, Dialog::When(DateSlot::Due(id)), w, cx)
                        })),
                ),
        );
        let count = t.alarm_count();
        d = d
            .child(
                row()
                    .gap(px(8.))
                    .child(muted(format!("{count} / {MAX_REMINDERS}")))
                    .child(fill())
                    .when(count < MAX_REMINDERS, |d| {
                        d.child(
                            button("alarm-new-at", "定时提醒", "\u{e710}")
                                .bg(rgb(c.raised))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.open_alarm_picker(
                                        id,
                                        Dialog::When(DateSlot::Extra(id, None)),
                                        w,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            button("alarm-new-before", "提前提醒", "\u{e710}")
                                .bg(rgb(c.selected))
                                .text_color(rgb(c.link))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.open_alarm_picker(id, Dialog::Advance(id, None), w, cx)
                                })),
                        )
                    }),
            )
            .child(muted(tr("提前提醒随截止时间调整。相同时间只提醒一次。")));
        let mut entries = Vec::new();
        if let Some(m) = t.remind {
            entries.push((
                Some(m),
                None,
                tr("提醒").to_owned(),
                Dialog::When(DateSlot::Reminder(id)),
                t.notified == Some(m),
                t.snoozed_from.is_some(),
            ));
        }
        for (i, a) in t.alarms.iter().enumerate() {
            let edit = Some(i);
            let (label, picker) = match a.when {
                AlarmTime::Fixed(_) => (
                    tr("定时提醒").to_owned(),
                    Dialog::When(DateSlot::Extra(id, edit)),
                ),
                AlarmTime::BeforeDue(n) => (duration(n), Dialog::Advance(id, edit)),
            };
            entries.push((
                a.effective(t.due),
                edit,
                label,
                picker,
                a.delivered().is_some(),
                a.postponed(),
            ));
        }
        entries.sort_by_key(|e| e.0.unwrap_or(i64::MAX));
        for (m, index, label, dialog, done, postponed) in entries {
            let key = index.map_or(0, |i| i + 1);
            let status = if m.is_none() {
                tr("等待截止时间")
            } else if done {
                tr("已提醒")
            } else if postponed {
                tr("已推迟")
            } else {
                ""
            };
            let when = m.map(format_time).unwrap_or_default();
            d = d.child(
                row()
                    .gap(px(4.))
                    .rounded(edge(7.))
                    .bg(rgb(c.canvas))
                    .child(
                        tap(("edit-alarm", key), format!("{label} {when}"))
                            .flex_1()
                            .h(px(40.))
                            .child(text(label))
                            .child(muted(status))
                            .child(fill())
                            .child(text(when))
                            .child(glyph("\u{e70f}", 12., rgb(c.link)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_alarm_picker(id, dialog, w, cx)
                            })),
                    )
                    .child(
                        small(("delete-alarm", key), "移除提醒", "\u{e74d}").on_click(
                            cx.listener(move |this, _, w, cx| this.remove_alarm(id, index, w, cx)),
                        ),
                    ),
            );
        }
        d
    }
}
