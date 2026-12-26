//! Shared civil-month grid. The same date cells serve single dates and
//! inclusive ranges. Only the clicked field contributes to page layout.
use super::*;
use gpui::{Anchor, Pixels, anchored, deferred, point};
use model::DateRange;
use planner::{first_of_month, month_step};
use std::cell::Cell;

pub(super) type Rect = Bounds<Pixels>;
pub(super) const FIRST: i64 = -25_567;
pub(super) const LAST: i64 = 2_932_896;

pub(super) fn trigger<V: 'static>(
    button: Button,
    cx: &Context<V>,
    handle: impl Fn(&mut V, Rect, &mut Window, &mut Context<V>) + 'static,
) -> Div {
    anchored_button(button.w_full(), cx, handle)
}

pub(super) fn anchored_button<V: 'static>(
    button: Button,
    cx: &Context<V>,
    handle: impl Fn(&mut V, Rect, &mut Window, &mut Context<V>) + 'static,
) -> Div {
    let target = Rc::new(Cell::new(None));
    let painted = target.clone();
    div()
        .min_w_0()
        .on_children_prepainted(move |children, _, _| painted.set(children.first().copied()))
        .child(
            button.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                let rect = target
                    .get()
                    .unwrap_or_else(|| Bounds::new(e.position(), size(px(1.), px(1.))));
                handle(this, rect, w, cx);
            })),
        )
}

pub(super) fn floating(anchor: Rect, body: impl IntoElement) -> impl IntoElement {
    aligned(anchor, false, body)
}

pub(super) fn aligned(anchor: Rect, right: bool, body: impl IntoElement) -> impl IntoElement {
    let (near, far) = if right {
        (Anchor::TopRight, Anchor::BottomRight)
    } else {
        (Anchor::TopLeft, Anchor::BottomLeft)
    };
    deferred(
        anchored()
            .anchor(near)
            .attach(anchor, far)
            .offset(point(px(0.), px(4.)))
            .snap_to_window_with_margin(px(6.))
            .child(body),
    )
    .with_priority(4)
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Pick {
    Shift(i32),
    Day(i64),
}

pub(super) fn shift(mut month: i64, count: i32) -> Option<i64> {
    for _ in 0..count.unsigned_abs() {
        month = month_step(month, count > 0)?;
    }
    Some(month)
}

pub(super) fn pair_start(date: i64) -> i64 {
    first_of_month(date).clamp(FIRST, month_step(first_of_month(LAST), false).unwrap())
}

pub(super) fn month(
    first: i64,
    today: i64,
    selection: Option<DateRange>,
    cell: f32,
    side: usize,
    pair: bool,
    on_pick: impl Fn(Pick, &mut Window, &mut App) + 'static,
) -> Div {
    let c = colors();
    let on_pick = Rc::new(on_pick);
    let key = format_day(first);
    let year = &key[..4];
    let number = key[5..7].trim_start_matches('0');
    let title = platform_win::tr_format!(
        "{year}年 {number}月",
        "{year} / {number}",
        "{year}年 {number}月"
    );
    let turns = [
        (-12, "上一年", "\u{e76b}"),
        (-1, "上个月", "\u{e76b}"),
        (1, "下个月", "\u{e76c}"),
        (12, "下一年", "\u{e76c}"),
    ];
    let mut top = row().h(px(30.)).flex_none();
    for (i, (step, label, mark)) in turns.into_iter().enumerate() {
        if i == 2 {
            top = top.child(
                bold(title.clone())
                    .text_center()
                    .flex_1()
                    .text_size(px(13.)),
            );
        }
        let available =
            shift(first, step).is_some_and(|next| !pair || month_step(next, side == 0).is_some());
        let pick = on_pick.clone();
        let name = platform_win::locale::tr(label);
        let label = if side == 1 {
            format!("{title} · {name}")
        } else {
            name.to_owned()
        };
        top = top.child(
            tap(("picker-turn", side * 4 + i), label)
                .size(px(24.))
                .flex_none()
                .justify_center()
                .px_0()
                .gap_0()
                .child(glyph(mark, 12., rgb(c.secondary)))
                .when(step.abs() == 12, |d| {
                    d.child(glyph(mark, 12., rgb(c.secondary)).ml(px(-6.)))
                })
                .when(!available, |d| d.opacity(0.3))
                .on_click(move |_, w, cx| {
                    if available {
                        pick(Pick::Shift(step), w, cx);
                    }
                }),
        );
    }
    let mut header = row().h(px(23.)).flex_none();
    let cn = ["日", "一", "二", "三", "四", "五", "六"];
    let en = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    for day in platform_win::locale::pick(cn, en, cn) {
        header = header.child(
            muted(day)
                .flex_1()
                .text_center()
                .font_weight(gpui::FontWeight::SEMIBOLD),
        );
    }
    let start = first - (first + 4).rem_euclid(7);
    let end = month_step(first, true).unwrap_or(LAST + 1);
    let mut grid = column().flex_1().child(top).child(header);
    for week in 0..6 {
        let mut strip = row().w_full().flex_none().h(px(cell));
        for dow in 0..7 {
            let date = start + week * 7 + dow;
            if date < first || date >= end {
                strip = strip.child(fill());
                continue;
            }
            let chosen = selection.is_some_and(|r| date == r.start || date == r.end);
            let inside = selection.is_some_and(|r| (r.start..=r.end).contains(&date));
            let ink = if chosen {
                c.on_primary
            } else if date == today {
                c.link
            } else {
                c.ink
            };
            let pick = on_pick.clone();
            let label = format_day(date);
            strip = strip.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(inside && !chosen, |d| d.bg(rgb(c.selected)))
                    .child(
                        tap(("picker-day", (date - FIRST) as usize), label)
                            .aria_selected(chosen)
                            .w_full()
                            .px_0()
                            .h_full()
                            .justify_center()
                            .text_size(px(13.))
                            .when(date == today || chosen, |d| {
                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                            })
                            .when(chosen, |d| d.bg(rgb(c.primary)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size_full()
                                    .when(chosen, |d| d.rounded(edge(5.)).bg(rgb(c.primary)))
                                    .text_color(rgb(ink))
                                    .child((date - first + 1).to_string()),
                            )
                            .on_click(move |_, w, cx| pick(Pick::Day(date), w, cx)),
                    ),
            );
        }
        grid = grid.child(strip);
    }
    grid
}
