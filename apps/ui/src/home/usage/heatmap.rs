//! The week columns and the thumb share one scroll offset. Keep weekday labels fixed.
use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, Pixels, ScrollHandle, point, relative};

const CELL: f32 = 14.;
const GAP: f32 = 3.;

struct Thumb {
    left: f32,
    width: f32,
    travel: f32,
    max: f32,
}

fn thumb(scroll: &ScrollHandle) -> Option<Thumb> {
    let width = f32::from(scroll.bounds().size.width);
    let max = f32::from(scroll.max_offset().x);
    if width <= 0. || max <= 0. { return None; }
    let length = (width * width / (width + max)).max(24.).min(width);
    let travel = width - length;
    let left = (-f32::from(scroll.offset().x) / max).clamp(0., 1.) * travel;
    Some(Thumb { left, width: length, travel, max })
}

impl Usage {
    pub(super) fn active_heat_cell(&self, w: &Window) -> Option<usize> {
        if !w.is_window_active() || self.modal.is_some() || self.heat_drag.is_some() {
            return None;
        }
        self.heat_hover.or_else(|| self.heat_cursor.filter(|_| {
            self.heat_focus.is_focused(w) && w.last_input_was_keyboard()
        }))
    }

    pub(super) fn heat_cell(
        &self, index: usize, selected: Option<usize>, level: u8, time: String, value: u64,
        day: Option<&query::HeatCell>, cx: &Context<Self>,
    ) -> Stateful<Div> {
        let view = self.heat_view;
        let id = if day.is_some() { "usage-heat-day" } else { "usage-heat-hour" };
        let amount = format!("{} {}", full(value), u("config.usage.heatmap.token-unit"));
        let mut cell = div().id((id, index)).relative().rounded(px(2.))
            .aria_label(format!("{time} · {amount}")).bg(chart_heat_color(level))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if this.heat_view != view || this.heat_drag.is_some() { return; }
                if *over { this.heat_hover = Some(index); }
                else if this.heat_hover == Some(index) { this.heat_hover = None; }
                else { return; }
                cx.notify();
            }));
        if selected == Some(index) {
            let mut tip = div().flex().flex_col().gap(px(3.)).p(px(10.))
                .rounded(general::edge(8.)).bg(rgb(0xffffff)).border_1().border_color(line()).shadow_lg()
                .text_size(px(11.)).text_color(muted()).whitespace_nowrap()
                .child(time)
                .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink()).child(amount));
            if let Some(day) = day {
                if value != day.value {
                    tip = tip.child(format!("{}  {}", u("config.usage.heatmap.billable"), full(day.value)));
                }
                tip = tip.child(uf("config.usage.heatmap.conversations-footer",
                    &[("count", full(day.conversation_count))]));
            }
            // Defer only the hint so it escapes both the chart clip and the page scroller.
            cell = cell.border_1().border_color(ink()).child(
                div().absolute().top_0().left(relative(0.5)).size(px(0.))
                    .child(gpui::deferred(gpui::anchored().anchor(gpui::Anchor::BottomCenter)
                        .offset(point(px(0.), px(-7.))).snap_to_window_with_margin(px(8.)).child(tip)))
            );
        }
        cell
    }

    pub(super) fn year_grid(&self, heat: &HeatmapPayload, w: &Window, cx: &Context<Self>) -> Div {
        let selected = self.active_heat_cell(w);
        let mut labels = div().flex_none().flex().flex_col().gap(px(GAP)).text_size(px(10.5))
            .text_color(muted());
        for weekday in 0..7 {
            labels = labels.child(div().h(px(CELL)).line_height(px(CELL)).child(weekday_label(weekday)));
        }
        let last = heat.weeks.iter().flatten().take_while(|day| day.is_some()).count().saturating_sub(1);
        let mut grid = div().id("usage-heat-yearly").role(Role::Group)
            .aria_label(u("config.usage.heatmap.hint")).track_focus(&self.heat_focus).tab_index(0)
            .flex().items_start().gap(px(GAP)).w_full().min_w_0().overflow_x_scroll()
            .track_scroll(&self.heat_scroll)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let pos = this.heat_cursor.unwrap_or(last).min(last);
                let next = match event.keystroke.key.as_str() {
                    "left" if pos >= 7 => pos - 7,
                    "right" => (pos + 7).min(last),
                    "up" if pos % 7 > 0 => pos - 1,
                    "down" if pos % 7 < 6 => (pos + 1).min(last),
                    "home" => 0,
                    "end" => last,
                    _ => return,
                };
                this.heat_cursor = Some(next);
                this.heat_hover = None;
                this.heat_scroll.scroll_to_item(next / 7);
                cx.stop_propagation();
                cx.notify();
            }));
        for (i, week) in heat.weeks.iter().enumerate() {
            let mut col = div().flex_none().w(px(CELL)).flex().flex_col().gap(px(GAP));
            for (j, day) in week.iter().enumerate() {
                if let Some(day) = day {
                    let time = format!("{}  {}", day.day, weekday_label(j));
                    let value = if day.total_tokens == 0 { day.value } else { day.total_tokens };
                    col = col.child(self.heat_cell(i * 7 + j, selected, day.level, time, value, Some(day), cx)
                        .flex_none().size(px(CELL)));
                } else {
                    col = col.child(div().size(px(CELL)).rounded(px(2.)).bg(chart_empty().alpha(0.35)));
                }
            }
            grid = grid.child(col);
        }
        div().flex().items_start().gap(px(6.)).w_full().min_w_0()
            .child(labels)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                .on_scroll(cx.listener(|this, _, _, cx| {
                    this.heat_hover = None;
                    if this.heat_scroll.max_offset().x > px(0.) { cx.stop_propagation(); }
                }))
                .child(grid).child(self.heat_track(cx)))
    }

    fn drag_heat(&mut self, x: Pixels, start: bool, cx: &mut Context<Self>) {
        let Some(bar) = thumb(&self.heat_scroll) else { return };
        let x = f32::from(x - self.heat_scroll.bounds().left());
        if start {
            let grab = x - bar.left;
            self.heat_drag = Some(if (0.0..=bar.width).contains(&grab) { grab } else { bar.width / 2. });
            self.heat_hover = None;
        }
        let Some(grab) = self.heat_drag else { return };
        let ratio = ((x - grab) / bar.travel.max(1.)).clamp(0., 1.);
        self.heat_scroll.set_offset(point(px(-ratio * bar.max), px(0.)));
        cx.notify();
    }

    fn heat_track(&self, cx: &Context<Self>) -> Stateful<Div> {
        let scroll = self.heat_scroll.clone();
        let dragging = self.heat_drag.is_some();
        let owner = cx.weak_entity();
        div().id("usage-heat-track").w_full().h(px(14.)).flex_none().cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.drag_heat(e.position.x, true, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.heat_drag = None;
                cx.notify();
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.heat_drag.take().is_some() { cx.notify(); }
            }))
            .child(gpui::canvas(|_, _, _| (), move |bounds, _, w, _| {
                let Some(bar) = thumb(&scroll) else { return };
                let mut track = bounds;
                track.origin.y += px(4.);
                track.size.height = px(6.);
                w.paint_quad(gpui::fill(track, chart_empty()).corner_radii(px(3.)));
                track.origin.x += px(bar.left);
                track.size.width = px(bar.width);
                w.paint_quad(gpui::fill(track, chart_mix(if dragging { 85 } else { 50 })).corner_radii(px(3.)));
                if dragging {
                    w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Capture { return; }
                        let _ = owner.update(cx, |this, cx| {
                            if e.dragging() { this.drag_heat(e.position.x, false, cx); }
                            else { this.heat_drag = None; cx.notify(); }
                        });
                    });
                }
            }).size_full())
    }
}
