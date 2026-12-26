//! The calendar shows open tasks, including tasks waiting on a prerequisite.
//! Index by civil day only when the page is open. Navigating a month or
//! scrolling a busy day does not require rescanning the board.
use super::*;
use planner::{first_of_month, monday, month_step};
use platform_win::locale::tr;
use std::collections::HashMap;

mod drag;
mod grid;

const MIN: i64 = -25_567;
const MAX: i64 = 2_932_896;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Axis {
    #[default]
    Plan,
    Due,
}

impl Axis {
    fn date(self, t: &Task) -> Option<i64> {
        match self {
            Self::Plan => t.plan,
            Self::Due => t.due.map(day),
        }
    }

    fn picker(self, id: u64) -> DateSlot {
        match self {
            Self::Plan => DateSlot::Plan(id),
            Self::Due => DateSlot::Due(id),
        }
    }

    fn empty(self) -> &'static str {
        match self {
            Self::Plan => "未排期",
            Self::Due => "无截止",
        }
    }
}

#[derive(Default)]
pub(super) struct Agenda {
    pub open: bool,
    axis: Axis,
    week: bool,
    date: i64,
    backlog: bool,
    days: HashMap<Option<i64>, Vec<u64>>,
    scroll: gpui::UniformListScrollHandle,
}

impl Agenda {
    pub fn close(&mut self) {
        self.open = false;
        self.days.clear();
    }

    pub fn index(&mut self, board: &Board, rows: &Timeline) {
        if !self.open {
            return;
        }
        self.days.clear();
        for &id in &rows.ids {
            if let Some(t) = rows.task(board, id) {
                self.days.entry(self.axis.date(t)).or_default().push(id);
            }
        }
    }

    fn ids(&self, date: Option<i64>) -> &[u64] {
        self.days.get(&date).map_or(&[], Vec::as_slice)
    }

    fn active(&self) -> Option<i64> {
        (self.open && !self.backlog).then_some(self.date)
    }

    pub fn default_plan(&self) -> Option<i64> {
        self.active().filter(|_| self.axis == Axis::Plan)
    }

    pub fn default_due(&self) -> String {
        self.active()
            .filter(|_| self.axis == Axis::Due)
            .map(format_day)
            .unwrap_or_default()
    }

    fn select(&mut self, date: Option<i64>) {
        self.scroll = gpui::UniformListScrollHandle::new();
        self.backlog = date.is_none();
        if let Some(d) = date {
            self.date = d.clamp(MIN, MAX);
        }
    }

    pub fn reveal(&mut self, t: &Task) {
        if self.open {
            let date = self.axis.date(t);
            if self.active() != date {
                self.select(date);
            }
            if let Some(i) = self.ids(date).iter().position(|&id| id == t.id) {
                self.scroll.scroll_to_item(i, gpui::ScrollStrategy::Top);
            }
        }
    }

    pub fn move_day(&mut self, key: &str) {
        let delta = match key {
            "left" => -1,
            "right" => 1,
            "up" if self.week => -1,
            "down" if self.week => 1,
            "up" => -7,
            _ => 7,
        };
        self.select(Some(self.date + delta));
    }

    fn step(&self, forward: bool) -> Option<i64> {
        if self.week {
            let d = self.date + if forward { 7 } else { -7 };
            return (monday(d) <= MAX && monday(d) + 6 >= MIN).then_some(d.clamp(MIN, MAX));
        }
        let first = first_of_month(self.date);
        let next = month_step(first, forward)?;
        let end = month_step(next, true).map_or(MAX, |d| d - 1);
        Some((next + self.date - first).min(end))
    }

    fn caption(&self) -> String {
        if self.week {
            let start = monday(self.date);
            let a = format_day(start.max(MIN));
            let b = format_day((start + 6).min(MAX));
            if a[..4] == b[..4] {
                format!("{} – {}", a, &b[5..])
            } else {
                format!("{a} – {b}")
            }
        } else {
            format_day(self.date)[..7].to_owned()
        }
    }
}

pub(super) fn plan_caption(date: Option<i64>) -> String {
    date.map_or_else(
        || tr("加入今天").into(),
        |d| platform_win::tr_format!("计划 {}", "Plan {}", "計畫 {}", format_day(d)),
    )
}

impl Page {
    pub(super) fn toggle_agenda(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.modal() {
            return;
        }
        self.selected = None;
        self.menu = None;
        self.multi = false;
        self.checked.clear();
        if self.agenda.open {
            self.agenda.close();
        } else {
            self.agenda.open = true;
            self.agenda.select(Some(day(now())));
        }
        self.refresh(false, cx);
        w.focus(&self.focus, cx);
    }

    pub(super) fn agenda_bar(&self, l: Layout, cx: &Context<Self>) -> Div {
        let c = colors();
        let a = &self.agenda;
        let step = |forward: bool| {
            let target = a.step(forward);
            let label = match (a.week, forward) {
                (true, true) => "下周",
                (true, false) => "上周",
                (false, true) => "下个月",
                (false, false) => "上个月",
            };
            small(
                if forward {
                    "agenda-next"
                } else {
                    "agenda-prev"
                },
                label,
                if forward { "\u{e76c}" } else { "\u{e76b}" },
            )
            .when(target.is_none(), |d| d.opacity(0.3))
            .on_click(cx.listener(move |this, _, _, cx| {
                if target.is_some() {
                    this.agenda.select(target);
                    cx.notify();
                }
            }))
        };
        let tab = |key: &'static str, name: &'static str, selected: bool| {
            button(key, name, "")
                .px(px(if l.narrow { 5. } else { 9. }))
                .when(selected, |d| {
                    d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                })
        };
        let mut bar = row()
            .w_full()
            .flex_none()
            .gap(px(if l.narrow { 2. } else { 5. }))
            .child(step(false))
            .child(bold(a.caption()).text_size(px(if l.narrow { 12. } else { 14. })))
            .child(step(true))
            .child(
                button("agenda-today", "今天", "")
                    .border_color(rgb(c.divider))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agenda.select(Some(day(now())));
                        cx.notify();
                    })),
            )
            .child(fill());
        for (week, key, label) in [
            (true, "agenda-week", "周历"),
            (false, "agenda-month", "月历"),
        ] {
            bar = bar.child(tab(key, label, a.week == week).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.agenda.week = week;
                    cx.notify();
                },
            )));
        }
        for (axis, key, label) in [
            (Axis::Plan, "agenda-plan", "按计划"),
            (Axis::Due, "agenda-due", "按截止"),
        ] {
            bar = bar.child(tab(key, label, a.axis == axis).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.agenda.axis = axis;
                    this.agenda.select(Some(this.agenda.date));
                    this.agenda.index(&this.board, &this.rows);
                    cx.notify();
                },
            )));
        }
        bar.child(
            small("agenda-search", "搜索待办", "\u{e721}")
                .when(self.search.is_some(), |d| d.bg(rgb(c.selected)))
                .on_click(cx.listener(|this, _, w, cx| this.toggle_search(w, cx))),
        )
        .child(
            small("agenda-filter", "筛选", "\u{e71c}")
                .when(self.filter != Filter::default(), |d| d.bg(rgb(c.selected)))
                .on_click(cx.listener(|this, _, _, cx| this.menu(Menu::Filter, cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(s: &str) -> i64 {
        day(parse_time(s, false).unwrap().unwrap())
    }
    #[test]
    fn month_and_week_navigation_clamp_to_real_days() {
        let mut a = Agenda {
            open: true,
            date: date("2024-01-31"),
            ..Default::default()
        };
        assert_eq!(a.step(true), Some(date("2024-02-29")));
        assert_eq!(a.step(false), Some(date("2023-12-31")));
        a.date = date("2025-03-31");
        assert_eq!(a.step(false), Some(date("2025-02-28")));
        for week in [true, false] {
            a.week = week;
            a.date = MIN;
            assert!(a.step(false).is_none());
            a.date = MAX;
            assert!(a.step(true).is_none());
        }
        a.week = true;
        a.date = date("2024-12-30");
        assert_eq!(a.caption(), "2024-12-30 – 2025-01-05");
    }

    #[test]
    fn calendar_defaults_are_scoped_to_the_selected_date_field() {
        let mut a = Agenda {
            open: true,
            date: date("2025-02-01"),
            ..Default::default()
        };
        assert_eq!(a.default_plan(), Some(a.date));
        assert!(a.default_due().is_empty());
        a.axis = Axis::Due;
        assert_eq!(a.default_due(), "2025-02-01");
        assert_eq!(a.default_plan(), None);
        a.select(None);
        assert!(a.default_due().is_empty());
        a.select(Some(MIN));
        a.close();
        assert!(a.default_due().is_empty());
    }
}
