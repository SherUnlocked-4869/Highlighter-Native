//! Calendar days are local civil days, the same unit used by task plans.
//! A date-only due date ends at 23:59, never at the beginning of the day.
use super::*;
use platform_win::locale::tr;

pub(super) fn first_of_month(d: i64) -> i64 {
    let date = format_day(d);
    let n = date
        .rsplit('-')
        .next()
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(1);
    d - n + 1
}

pub(super) fn month_step(first: i64, forward: bool) -> Option<i64> {
    let candidate = if forward {
        first_of_month(first + 32)
    } else {
        first_of_month(first - 1)
    };
    (-25_567..=2_932_896)
        .contains(&candidate)
        .then_some(candidate)
}

pub(super) fn monday(d: i64) -> i64 {
    d - (d + 3).rem_euclid(7)
}

impl Page {
    fn choose_day(&mut self, date: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.form.month = first_of_month(date);
        input::sync_text(&self.form.date, &format_day(date), w, cx);
        if matches!(
            self.dialog,
            Some(Dialog::When(DateSlot::Reminder(_) | DateSlot::Extra(..)))
        ) && self.form.time.read(cx).query().is_empty()
        {
            input::sync_text(&self.form.time, "09:00", w, cx);
        }
        self.error = None;
        cx.notify();
    }

    pub(super) fn calendar(&self, slot: DateSlot, cx: &Context<Self>) -> Div {
        let c = colors();
        let today = day(self.at);
        let first = self.form.month;
        let start = monday(first);
        let label = format_day(first);
        let selected = parse_time(self.form.date.read(cx).query(), false)
            .ok()
            .flatten()
            .map(day);
        let mut d = column().gap(px(6.));
        let mut shortcuts = row().gap(px(4.));
        for (i, (name, date)) in [
            ("今天", today),
            ("明天", today + 1),
            ("下周一", monday(today) + 7),
        ]
        .into_iter()
        .enumerate()
        {
            shortcuts = shortcuts.child(
                button(("todo-preset", i), name, "")
                    .bg(rgb(c.raised))
                    .flex_1()
                    .on_click(cx.listener(move |this, _, w, cx| this.choose_day(date, w, cx))),
            );
        }
        if matches!(slot, DateSlot::Reminder(_) | DateSlot::Extra(..)) {
            shortcuts = shortcuts.child(
                button("in-ten", "10 分钟后", "")
                    .bg(rgb(c.raised))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let t = now() + 10;
                        this.choose_day(day(t), w, cx);
                        input::sync_text(&this.form.time, &format_time(t)[11..], w, cx);
                    })),
            );
        }
        let nav = |forward: bool| {
            let value = month_step(first, forward);
            small(
                if forward {
                    "todo-next-month"
                } else {
                    "todo-prev-month"
                },
                if forward { "下个月" } else { "上个月" },
                if forward { "\u{e76c}" } else { "\u{e76b}" },
            )
            .when(value.is_none(), |d| d.opacity(0.35))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(first) = value {
                    this.form.month = first;
                    cx.notify();
                }
            }))
        };
        d = d.child(shortcuts).child(
            row()
                .justify_between()
                .child(nav(false))
                .child(bold(platform_win::tr_format!(
                    "{} 年 {} 月",
                    "{}-{}",
                    "{} 年 {} 月",
                    &label[..4],
                    &label[5..7]
                )))
                .child(nav(true)),
        );
        let mut days = row();
        let weekdays = ["一", "二", "三", "四", "五", "六", "日"];
        for name in platform_win::locale::pick(
            weekdays,
            ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
            weekdays,
        ) {
            days = days.child(muted(name).flex_1().text_center());
        }
        let mut grid = column().gap(px(2.)).child(days);
        for week in 0..6 {
            let mut dates = row().gap(px(2.));
            for i in 0..7 {
                let index = week * 7 + i;
                let date = start + index as i64;
                let label = format_day(date);
                let selectable = (-25_567..=2_932_896).contains(&date);
                let active = Some(date) == selected;
                let same = first_of_month(date) == first;
                let caption = label
                    .rsplit('-')
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('0')
                    .to_owned();
                let key = ("todo-day", index as usize);
                let cell = if active {
                    accent(key, label, false)
                } else {
                    tap(key, label)
                };
                dates = dates.child(
                    cell.flex_1()
                        .px_0()
                        .justify_center()
                        .h(px(27.))
                        .child(text(caption))
                        .when(!same && !active, |d| d.text_color(rgb(c.secondary)))
                        .when(!selectable, |d| d.opacity(0.25))
                        .when(date == today, |d| d.border_color(rgb(c.link)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if selectable {
                                this.choose_day(date, w, cx);
                            }
                        })),
                );
            }
            grid = grid.child(dates);
        }
        d.child(grid)
            .child(
                row()
                    .gap(px(10.))
                    .child(tag("日期", &self.form.date))
                    .when(!matches!(slot, DateSlot::Plan(_)), |d| {
                        d.child(tag("时间", &self.form.time))
                    })
                    .child(
                        button("clear-date", "清除", "")
                            .mt(px(19.))
                            .on_click(cx.listener(|this, _, w, cx| {
                                input::sync_text(&this.form.date, "", w, cx);
                                input::sync_text(&this.form.time, "", w, cx);
                                this.error = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(muted(tr(match slot {
                DateSlot::Plan(_) => "计划日期用来安排工作，不改变截止时间。",
                DateSlot::Start(_) => "可做时间控制何时出现在「接下来」。",
                DateSlot::Reminder(_) => "此处只设置单次提醒，其他提醒可在多次提醒中管理。",
                DateSlot::Extra(..) => "固定时间不会随截止时间改变。",
                _ => "只选日期时，当天结束后才会逾期。",
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(s: &str) -> i64 {
        day(parse_time(s, false).unwrap().unwrap())
    }
    #[test]
    fn calendar_clamps_extremes_and_crosses_leap_days() {
        assert_eq!(monday(date("2026-12-26")), date("2026-12-21"));
        assert_eq!(first_of_month(date("2024-02-29")), date("2024-02-01"));
        assert_eq!(
            month_step(date("2024-02-01"), true),
            Some(date("2024-03-01"))
        );
        assert_eq!(month_step(date("1900-01-01"), false), None);
        assert_eq!(month_step(date("9999-12-01"), true), None);
        assert_eq!(
            month_step(date("2027-01-01"), false),
            Some(date("2026-12-01"))
        );
    }
}
