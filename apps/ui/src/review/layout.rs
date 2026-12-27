//! One client area and a shared splitter, in GPUI logical pixels. Moving
//! between monitors or resizing never moves a second native window.
use super::*;
use gpui::{CursorStyle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point};

const BAR: f32 = 40.;
const DIVIDER: f32 = 8.;

#[derive(Clone, Copy)]
pub(super) struct DividerDrag {
    stacked: bool,
    grab: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Panes {
    pub(super) stacked: bool,
    available: f32,
    pub(super) first: f32,
    min: f32,
    max: f32,
}

impl Panes {
    fn fit(width: f32, height: f32, stacked: bool, split: f32) -> Self {
        let (axis, left, right) = if stacked {
            (height - BAR, 136., 276.)
        } else {
            (width, 310., 310.)
        };
        let available = (axis - DIVIDER).max(0.);
        // A display can be smaller than the normal minimum window size.
        // Share the shortage instead of clipping the bottom/right pane.
        let factor = (available / (left + right)).min(1.);
        let min = (left * factor).max(available * 0.15);
        let max = (available - right * factor).min(available * 0.85).max(min);
        let first = (available * split).clamp(min, max);
        Self {
            stacked,
            available,
            first,
            min,
            max,
        }
    }

    fn axis(self, point: Point<Pixels>) -> f32 {
        if self.stacked {
            f32::from(point.y) - BAR
        } else {
            f32::from(point.x)
        }
    }

    pub(super) fn moved(self, drag: DividerDrag, point: Point<Pixels>) -> Option<f32> {
        if self.stacked != drag.stacked || self.available == 0. {
            return None;
        }
        Some((self.axis(point) - drag.grab).clamp(self.min, self.max) / self.available)
    }
}

pub(super) fn panes(w: &Window, split: f32) -> Panes {
    let size = w.viewport_size();
    Panes::fit(
        f32::from(size.width),
        f32::from(size.height),
        window_frame::breakpoint_width(w) < px(680.),
        split,
    )
}

impl Review {
    fn modes(&self, palette: Palette, compact: bool, cx: &Context<Self>) -> gpui::Div {
        let mut bar = div()
            .h(px(BAR))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.))
            .gap(px(5.))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.divider);
        for (id, label, original) in [
            ("review-original", "原图", true),
            ("review-inline", "原位", false),
        ] {
            bar = bar.child(
                home::control(id, label, false)
                    .h(px(26.))
                    .px(px(10.))
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.return_to_pin(original, w, cx)),
                    ),
            );
        }
        bar.child(
            div()
                .h(px(26.))
                .px(px(10.))
                .rounded(palette.radius.min(px(5.)))
                .flex()
                .items_center()
                .text_size(px(13.))
                .text_color(palette.on_soft)
                .bg(palette.soft)
                .child(tr("对照")),
        )
        .child(window_frame::title_region().flex_1().h_full())
        .when(!compact && self.edit.is_none(), |v| {
            v.child(self.progress(&cx.weak_entity(), palette))
        })
    }

    fn divider(&self, layout: Panes, p: Palette, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        layout.divider(self.split_drag.is_some(), p, cx, |this, drag| {
            this.split_drag = drag;
            if drag.is_none() {
                this.split = 0.5;
            }
        })
    }

    fn drag_divider(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.split_drag else { return };
        if e.dragging()
            && let Some(split) = panes(w, self.split).moved(drag, e.position)
        {
            if self.split != split {
                self.split = split;
                cx.notify();
            }
        } else {
            self.split_drag = None;
            cx.notify();
        }
    }

    fn drop_divider(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.split_drag.take() {
            if let Some(split) = panes(w, self.split).moved(drag, e.position) {
                self.split = split;
            }
            cx.notify();
        }
    }

    fn first_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hidden
            || self.returning
            || self.announced
            || self.picture.failed()
            || !self.picture.ready()
        {
            return;
        }
        if let Some(hwnd) = home::handle(w) {
            // Never lose a handshake to a full command queue. It is fine to
            // try again on a later frame, but never send twice per opening.
            match self.commands.try_send(Request::Ready(hwnd as usize)) {
                Ok(()) => self.announced = true,
                Err(async_channel::TrySendError::Full(_)) => cx.notify(),
                Err(async_channel::TrySendError::Closed(_)) => self.status = "操作未完成".into(),
            }
        }
    }
}

impl Panes {
    pub(super) fn divider<T: 'static>(
        self,
        active: bool,
        p: Palette,
        cx: &Context<T>,
        grab: impl Fn(&mut T, Option<DividerDrag>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let cursor = if self.stacked {
            CursorStyle::ResizeUpDown
        } else {
            CursorStyle::ResizeLeftRight
        };
        div()
            .id("review-divider")
            .aria_label(tr("调整分栏比例"))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor(cursor)
            .bg(if active { p.soft } else { p.panel })
            .hover(move |d| d.bg(p.soft))
            .when(self.stacked, |d| d.w_full().h(px(DIVIDER)))
            .when(!self.stacked, |d| d.h_full().w(px(DIVIDER)))
            .child(
                div()
                    .rounded(px(2.))
                    .bg(if active { p.accent } else { p.outline })
                    .when(self.stacked, |d| d.w(px(36.)).h(px(3.)))
                    .when(!self.stacked, |d| d.w(px(3.)).h(px(36.))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    grab(
                        this,
                        (e.click_count != 2).then(|| DividerDrag {
                            stacked: self.stacked,
                            grab: self.axis(e.position) - self.first,
                        }),
                    );
                    cx.notify();
                }),
            )
    }
}

impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(w);
        let root = div().size_full().bg(p.surface);
        if self.hidden {
            return root;
        }
        self.apply_scroll();
        let layout = panes(w, self.split);
        let compact = w.viewport_size().width < px(600.);
        let active = self.edit.as_ref().map_or(self.active, |edit| edit.id);
        let image = self.picture.panel(&self.items, active, p, w, cx);
        if !self.announced && !self.returning {
            cx.on_next_frame(w, Self::first_frame);
        }
        root.flex()
            .flex_col()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .on_key_down(crate::home::tab_navigation)
            .font_family("Segoe UI Variable Text")
            .text_size(px(14.))
            .text_color(p.text)
            .on_mouse_move(cx.listener(Self::drag_divider))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drop_divider))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::drop_divider))
            .child(self.modes(p, compact, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(layout.stacked, |v| v.flex_col())
                    .child(
                        div()
                            .flex_none()
                            .overflow_hidden()
                            .when(layout.stacked, |v| v.w_full().h(px(layout.first)))
                            .when(!layout.stacked, |v| v.h_full().w(px(layout.first)))
                            .child(image),
                    )
                    .child(self.divider(layout, p, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.text_panel(p, compact, cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitter_preserves_grab_point_and_both_minima() {
        let layout = Panes::fit(1008., 670., false, 0.5);
        let drag = DividerDrag {
            stacked: false,
            grab: 5.,
        };
        assert_eq!(layout.first, 500.);
        let at = |x| layout.moved(drag, gpui::point(px(x), px(0.)));
        assert_eq!(at(505.), Some(0.5));
        assert_eq!(at(-300.), Some(0.31));
        assert_eq!(at(1700.), Some(0.69));
    }

    #[test]
    fn stacked_divider_excludes_toolbar_and_ignores_stale_drag() {
        let layout = Panes::fit(490., 648., true, 0.5);
        let drag = DividerDrag {
            stacked: true,
            grab: 4.,
        };
        let p = gpui::point(px(30.), px(344.));
        assert_eq!(layout.moved(drag, p), Some(0.5));
        assert_eq!(Panes::fit(910., 648., false, 0.5).moved(drag, p), None);
        assert_eq!(Panes::fit(0., 0., true, 0.5).moved(drag, p), None);
        let small = Panes::fit(350., 412., true, 0.8);
        assert!(small.first > 0. && small.first < small.available);
    }
}
