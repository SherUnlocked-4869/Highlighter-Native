//! Two independent sliders. Retain the original track bounds while dragging
//! so the thumb can follow the pointer beyond either end of the track.
use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, relative};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub(super) enum Axis {
    Hour,
    Minute,
}

impl Axis {
    fn max(self) -> i64 {
        match self {
            Self::Hour => 23,
            Self::Minute => 59,
        }
    }

    fn read(self, time: i64) -> i64 {
        match self {
            Self::Hour => time / 60,
            Self::Minute => time % 60,
        }
    }

    fn write(self, time: i64, value: i64) -> i64 {
        let value = value.clamp(0, self.max());
        match self {
            Self::Hour => value * 60 + time % 60,
            Self::Minute => time / 60 * 60 + value,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    axis: Axis,
    track: Rect,
}

impl Drag {
    fn at(self, x: Pixels) -> i64 {
        let fraction = f32::from(x - self.track.left()) / f32::from(self.track.size.width).max(1.);
        (fraction.clamp(0., 1.) * self.axis.max() as f32).round() as i64
    }
}

impl Picker {
    fn adjust(&mut self, axis: Axis, value: i64) {
        let d = self.value.map(day).unwrap_or(self.today);
        self.value = Some(d * 1440 + axis.write(self.time(), value));
        self.first = first_of_month(d);
    }

    pub(super) fn nudge(&mut self, axis: Axis, n: i64) {
        self.adjust(axis, axis.read(self.time()) + n);
    }

    pub(super) fn drag_move<V: Owner>(
        this: &mut V,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<V>,
    ) {
        if let Some(picker) = this.picker()
            && let Some(drag) = picker.drag
        {
            if e.pressed_button == Some(MouseButton::Left) {
                let n = drag.at(e.position.x);
                if n != drag.axis.read(picker.time()) {
                    edit(this, cx, |p| p.adjust(drag.axis, n));
                }
            } else {
                picker.drag = None;
            }
        }
    }

    pub(super) fn drag_end<V: Owner>(
        this: &mut V,
        e: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<V>,
    ) {
        if let Some(drag) = this.picker().as_mut().and_then(|p| p.drag.take()) {
            edit(this, cx, |p| p.adjust(drag.axis, drag.at(e.position.x)));
        }
    }

    fn slider<V: Owner>(&self, axis: Axis, cx: &Context<V>) -> Div {
        let c = colors();
        let (name, less, more, selector) = match axis {
            Axis::Hour => ("小时", "减少小时", "增加小时", "hour-slider"),
            Axis::Minute => ("分钟", "减少分钟", "增加分钟", "minute-slider"),
        };
        let n = axis.read(self.time());
        let fraction = n as f32 / axis.max() as f32;
        let step = |delta, label, sign: &'static str| {
            tap(label, tr(label))
                .size(px(25.))
                .px_0()
                .justify_center()
                .bg(rgb(c.raised))
                .child(text(sign).text_size(px(16.)))
                .on_click(
                    cx.listener(move |this, _, _, cx| edit(this, cx, |p| p.nudge(axis, delta))),
                )
        };
        let track = Rc::new(Cell::new(None));
        let bounds = track.clone();
        let rail = div()
            .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
            .id(selector)
            .role(Role::Slider)
            .aria_label(tr(name))
            .aria_value(format!("{n:02}"))
            .flex()
            .items_center()
            .w_full()
            .h(px(28.))
            .px(px(7.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    if let Some(track) = track.get() {
                        let drag = Drag { axis, track };
                        w.prevent_default();
                        cx.stop_propagation();
                        edit(this, cx, |p| {
                            p.drag = Some(drag);
                            p.adjust(axis, drag.at(e.position.x));
                        });
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let dy = e.delta.pixel_delta(px(20.)).y;
                if dy != px(0.) {
                    edit(this, cx, |p| {
                        p.nudge(axis, if dy > px(0.) { 1 } else { -1 })
                    });
                }
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(c.divider))
                    .debug_selector(move || selector.into())
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .bg(rgb(c.primary))
                            .rounded_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(fraction))
                            .top(px(-5.))
                            .ml(px(-7.))
                            .size(px(14.))
                            .rounded_full()
                            .bg(rgb(c.primary))
                            .border_2()
                            .border_color(rgb(c.surface))
                            .shadow_sm(),
                    ),
            );
        column()
            .w_full()
            .flex_none()
            .child(
                row()
                    .gap(px(6.))
                    .child(muted(tr(name)))
                    .child(fill())
                    .child(step(-1, less, "−"))
                    .child(
                        bold(format!("{n:02}"))
                            .w(px(26.))
                            .text_center()
                            .text_color(rgb(c.link))
                            .text_size(px(16.)),
                    )
                    .child(step(1, more, "+")),
            )
            .child(rail)
    }

    pub(super) fn clock_view<V: Owner>(&self, cx: &Context<V>) -> Div {
        column()
            .size_full()
            .justify_center()
            .gap(px(12.))
            .px(px(10.))
            .child(self.slider(Axis::Hour, cx))
            .child(self.slider(Axis::Minute, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_round_trip_preserves_the_other_unit_at_both_edges() {
        let track = Bounds::new(gpui::point(px(73.), px(0.)), size(px(245.), px(4.)));
        for axis in [Axis::Hour, Axis::Minute] {
            let drag = Drag { axis, track };
            assert_eq!(drag.at(px(0.)), 0);
            assert_eq!(drag.at(px(500.)), axis.max());
            for minute in 0..1440 {
                let n = axis.read(minute);
                let x = track.left() + track.size.width * (n as f32 / axis.max() as f32);
                assert_eq!(axis.write(minute, drag.at(x)), minute);
            }
        }
        assert_eq!(Axis::Minute.write(1439, 60), 1439);
        assert_eq!(Axis::Hour.write(37, -1), 37);
    }
}
