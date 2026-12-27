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

mod clock;
mod view;

use dates::{Pick, Rect};

/// A tentative local minute is independent of the persisted task (or a
/// composer's draft) until the user confirms. An absent slot edits a deadline.
pub(super) struct Picker {
    pub anchor: Rect,
    pub value: Option<i64>,
    initial: Option<i64>,
    slot: Option<DateSlot>,
    today: i64,
    first: i64,
    clock: bool,
    drag: Option<clock::Drag>,
    start: FocusHandle,
    end: FocusHandle,
}

impl Picker {
    fn new(
        slot: Option<DateSlot>,
        value: Option<i64>,
        anchor: Rect,
        start: FocusHandle,
        end: FocusHandle,
    ) -> Self {
        let today = day(now());
        Self {
            anchor,
            value,
            initial: value,
            slot,
            today,
            first: first_of_month(value.map(day).unwrap_or(today)),
            clock: false,
            drag: None,
            start,
            end,
        }
    }

    pub fn for_slot(
        slot: DateSlot,
        existing: Option<i64>,
        w: &Window,
        start: &FocusHandle,
        end: &FocusHandle,
    ) -> Self {
        // Secondary actions such as batch edits may originate from a menu
        // that goes away as soon as we display the picker.
        let target = Bounds::new(w.mouse_position(), size(px(1.), px(1.)));
        Self::new(Some(slot), existing, target, start.clone(), end.clone())
    }

    pub fn focus(&self, w: &mut Window, cx: &mut App) {
        w.focus(&self.start, cx);
    }

    pub fn changed(&self) -> bool {
        self.initial != self.value
    }

    pub fn start_id(&self) -> Option<u64> {
        match self.slot {
            Some(DateSlot::Start(id)) => Some(id),
            _ => None,
        }
    }

    fn reminder(&self) -> bool {
        matches!(self.slot, Some(DateSlot::Reminder(_) | DateSlot::Extra(..)))
    }

    fn time(&self) -> i64 {
        match self.value {
            Some(t) => t.rem_euclid(1440),
            None if self.reminder() => 9 * 60,
            None if matches!(self.slot, Some(DateSlot::Plan(_) | DateSlot::Start(_))) => 0,
            None => 1439,
        }
    }

    fn select(&mut self, at: Option<i64>) {
        self.value = at;
        self.first = first_of_month(at.map(day).unwrap_or(self.today));
        self.drag = None;
    }

    fn pick(&mut self, pick: Pick) {
        match pick {
            Pick::Shift(step) => {
                if let Some(next) = dates::shift(self.first, step) {
                    self.first = next;
                }
            }
            Pick::Day(d) => self.select(Some(d * 1440 + self.time())),
        }
    }
}

pub(super) trait Owner: Sized + 'static {
    fn picker(&mut self) -> &mut Option<Picker>;
    fn open_picker(&mut self, picker: Picker, cx: &mut Context<Self>);
    fn finish_picker(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>);
    fn picker_changed(&mut self, _cx: &mut Context<Self>) {}
}

impl Owner for Page {
    fn picker(&mut self) -> &mut Option<Picker> {
        &mut self.form.picker
    }

    fn open_picker(&mut self, picker: Picker, cx: &mut Context<Self>) {
        self.form.list_picker.close();
        self.form.picker = Some(picker);
        cx.notify();
    }

    fn picker_changed(&mut self, cx: &mut Context<Self>) {
        if matches!(self.dialog, Some(Dialog::When(_))) {
            self.error = None;
        }
        self.mark(cx);
    }

    fn finish_picker(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.dialog, Some(Dialog::When(_))) {
            if apply {
                self.submit(false, w, cx);
            } else {
                self.cancel_dialog(w, cx);
            }
        } else if let Some(picker) = self.form.picker.take() {
            if apply && (picker.value.is_some() || picker.changed()) {
                self.form.due = editor::Deadline::Chosen(picker.value);
            }
            w.focus(&self.form.title.focus_handle(cx), cx);
            self.mark(cx);
            cx.notify();
        }
    }
}

fn edit<V: Owner>(this: &mut V, cx: &mut Context<V>, op: impl FnOnce(&mut Picker)) {
    if let Some(picker) = this.picker() {
        let old = picker.value;
        op(picker);
        if old != picker.value {
            this.picker_changed(cx);
        }
        cx.notify();
    }
}

pub(super) fn key<V: Owner>(
    this: &mut V,
    e: &KeyDownEvent,
    w: &mut Window,
    cx: &mut Context<V>,
) -> bool {
    let Some(picker) = this.picker() else {
        return false;
    };
    let m = e.keystroke.modifiers;
    match e.keystroke.key.as_str() {
        "escape" if !e.is_held => this.finish_picker(false, w, cx),
        "enter" if !m.alt && !m.platform && !e.is_held => this.finish_picker(true, w, cx),
        "tab" if !m.alt && !m.control && !m.platform => {
            if m.shift && picker.start.is_focused(w) {
                w.focus(&picker.end, cx);
            } else if !m.shift && picker.end.is_focused(w) {
                w.focus(&picker.start, cx);
            } else if m.shift {
                w.focus_prev(cx);
            } else {
                w.focus_next(cx);
            }
        }
        "left" | "right" | "up" | "down" if !m.alt && !m.platform && !m.control => {
            let key = e.keystroke.key.as_str();
            if picker.clock {
                let axis = if matches!(key, "left" | "right") {
                    clock::Axis::Hour
                } else {
                    clock::Axis::Minute
                };
                let n = if matches!(key, "up" | "right") { 1 } else { -1 };
                edit(this, cx, |p| p.nudge(axis, n));
            } else {
                let n = match key {
                    "left" => -1,
                    "right" => 1,
                    "up" => -7,
                    _ => 7,
                };
                let d = (picker.value.map(day).unwrap_or(picker.today) + n)
                    .clamp(dates::FIRST, dates::LAST);
                edit(this, cx, |p| p.pick(Pick::Day(d)));
            }
        }
        _ => {}
    }
    true
}

pub(super) fn due_field<V: Owner>(value: Option<i64>, active: bool, cx: &Context<V>) -> Div {
    draft_field(None, value, active, cx)
}

pub(super) fn start_field<V: Owner>(task: &Task, active: bool, cx: &Context<V>) -> Div {
    draft_field(Some(DateSlot::Start(task.id)), task.start, active, cx)
}

fn draft_field<V: Owner>(
    slot: Option<DateSlot>,
    value: Option<i64>,
    active: bool,
    cx: &Context<V>,
) -> Div {
    let c = colors();
    let (id, name) = if slot.is_some() {
        ("available-field", "可做时间")
    } else {
        ("deadline-field", "截止日期")
    };
    let label = value
        .map(|v| {
            if slot.is_some() {
                format_time(v)
            } else {
                editor::short_due(v)
            }
        })
        .unwrap_or_else(|| tr("请选择日期及时间").to_owned());
    let field = tap(id, tr(name))
        .bg(rgb(c.canvas))
        .border_color(rgb(if active { c.link } else { c.divider }))
        .child(
            text(label)
                .flex_1()
                .when(value.is_none(), |d| d.text_color(rgb(c.secondary))),
        )
        .child(glyph("\u{e787}", 14., rgb(c.secondary)));
    column()
        .flex_1()
        .gap(px(5.))
        .child(muted(tr(name)))
        .child(dates::trigger(field, cx, move |this, anchor, w, cx| {
            let start = cx.focus_handle().tab_index(0).tab_stop(true);
            let end = cx.focus_handle().tab_index(0).tab_stop(true);
            w.focus(&start, cx);
            this.open_picker(Picker::new(slot, value, anchor, start, end), cx);
        }))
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
