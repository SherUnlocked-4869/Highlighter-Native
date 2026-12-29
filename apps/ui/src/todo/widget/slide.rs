//! The native clip and the task content use the same eased fraction. The
//! window itself stays on its original monitor and never changes size.
use super::*;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Slide {
    start: Instant,
    from: f32,
    closing: bool,
}

impl Slide {
    fn sample(self, now: Instant) -> (f32, bool) {
        let end = if self.closing { 1. } else { 0. };
        let distance = (end - self.from).abs();
        let seconds = if self.closing { 0.210 } else { 0.180 };
        let duration = seconds * distance.sqrt().max(0.25);
        let t = now.saturating_duration_since(self.start).as_secs_f32() / duration;
        if t >= 1. || distance == 0. {
            return (end, true);
        }
        let ease = t * t * (3. - 2. * t);
        (self.from + (end - self.from) * ease, false)
    }
}

#[derive(Default)]
pub(super) struct Motion {
    amount: f32,
    slide: Option<Slide>,
    scheduled: bool,
    applied: Option<dock::Clip>,
}

impl Widget {
    pub(super) fn grip(&self, edge: Edge, cx: &Context<Page>) -> Div {
        let vertical = matches!(edge, Edge::Left | Edge::Right);
        let c = colors();
        let thickness = px(dock::GRIP as f32);
        let length = px(dock::LENGTH as f32);
        let strength = if self.motion.slide.is_some_and(|s| !s.closing) {
            0.92
        } else {
            0.57
        };
        let grip = tap("widget-grip", tr("展开小窗"))
            .justify_center()
            .flex_none()
            .px_0()
            .w(if vertical { thickness } else { length })
            .h(if vertical { length } else { thickness })
            .bg(rgb(c.raised))
            .child(
                div()
                    .debug_selector(|| "widget-grip-mark".into())
                    .rounded(px(2.))
                    .bg(rgb(c.secondary).alpha(strength))
                    .w(px(if vertical { 3. } else { 30. }))
                    .h(px(if vertical { 30. } else { 3. })),
            )
            .on_click(cx.listener(|this, _, _, cx| this.reveal_widget(cx)));
        row()
            .absolute()
            .when(vertical, |d| d.h_full().w(thickness).top_0())
            .when(!vertical, |d| d.w_full().h(thickness).left_0())
            .when(edge == Edge::Left, |d| d.left_0())
            .when(edge == Edge::Right, |d| d.right_0())
            .when(edge == Edge::Top, |d| d.top_0())
            .when(edge == Edge::Bottom, |d| d.bottom_0())
            .justify_center()
            .child(grip)
    }
}

impl Page {
    pub(super) fn animate_edge(&mut self, closing: bool, cx: &mut Context<Self>) {
        let motion = &mut self.widget.motion;
        if motion.slide.is_some_and(|s| s.closing == closing) {
            return;
        }
        // Reversing a slide begins at the last displayed position. Repeated
        // mouse moves must not restart it and prevent it from completing.
        if TEST_PLATFORM || cx.reduce_motion() || (!closing && motion.amount == 0.) {
            motion.slide = None;
            motion.amount = if closing { 1. } else { 0. };
            self.apply_clip(cx);
        } else {
            motion.slide = Some(Slide {
                start: Instant::now(),
                from: motion.amount,
                closing,
            });
        }
        cx.notify();
    }

    pub(super) fn reset_clip(&mut self, cx: &mut Context<Self>) {
        if !self.widget.folded() {
            return;
        }
        self.widget.motion.slide = None;
        if let Some(hwnd) = self.handle() {
            if !dock::unfold(hwnd) {
                // Retain a recovery target if Windows refuses to clear the mask.
                self.widget.motion.amount = 1.;
                self.fail("未能展开小窗", cx);
                return;
            }
            events::state(self.widget.options.tuck, false);
        }
        self.widget.folded = None;
        self.widget.motion = Motion::default();
        cx.notify();
    }

    fn apply_clip(&mut self, cx: &mut Context<Self>) {
        let Some(edge) = self.widget.folded else {
            return;
        };
        let amount = self.widget.motion.amount;
        if amount == 0. && self.widget.motion.slide.is_none() {
            self.reset_clip(cx);
        } else if let Some(hwnd) = self.handle()
            && dock::clip(hwnd, edge, amount, &mut self.widget.motion.applied).is_err()
        {
            self.reset_clip(cx);
            self.fail("暂时无法启用贴边收起", cx);
        }
    }

    fn advance_slide(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let motion = &mut self.widget.motion;
        motion.scheduled = false;
        let Some(slide) = motion.slide else {
            return;
        };
        let (amount, done) = if cx.reduce_motion() {
            (if slide.closing { 1. } else { 0. }, true)
        } else {
            slide.sample(Instant::now())
        };
        motion.amount = amount;
        if done {
            motion.slide = None;
        }
        self.apply_clip(cx);
        if done && !slide.closing {
            // The pointer may have already left during the reveal.
            self.arm_tuck(w, cx);
        }
        cx.notify();
    }

    pub(in crate::todo) fn widget(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(edge) = self.widget.folded else {
            return self.widget_body(cx);
        };
        let motion = &mut self.widget.motion;
        if motion.slide.is_none() {
            return div()
                .relative()
                .size_full()
                .child(self.widget.grip(edge, cx));
        }
        if !motion.scheduled {
            motion.scheduled = true;
            cx.on_next_frame(w, Self::advance_slide);
        }
        let amount = motion.amount;
        let extent = w.viewport_size();
        let dx = (extent.width - px(dock::GRIP as f32)) * amount;
        let dy = (extent.height - px(dock::GRIP as f32)) * amount;
        let panel = self
            .widget_body(cx)
            .absolute()
            .when(edge == Edge::Left, |d| d.left(-dx))
            .when(edge == Edge::Right, |d| d.left(dx))
            .when(edge == Edge::Top, |d| d.top(-dy))
            .when(edge == Edge::Bottom, |d| d.top(dy))
            .opacity(1. - amount * amount);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(panel)
            .child(self.widget.grip(edge, cx).opacity(amount * amount))
            .child(div().absolute().inset_0().occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_slide_is_reversible_bounded_and_stops_even_after_a_slow_frame() {
        let start = Instant::now();
        let close = Slide {
            start,
            from: 0.,
            closing: true,
        };
        let at = |ms| start + Duration::from_millis(ms);
        let mut last = 0.;
        for t in (0..=210).step_by(7) {
            let (p, done) = close.sample(at(t));
            assert!((last..=1.).contains(&p));
            assert_eq!(done, t == 210);
            last = p;
        }
        let middle = close.sample(at(105)).0;
        assert!((middle - 0.5).abs() < 0.001);
        let open = Slide {
            start: at(105),
            from: middle,
            closing: false,
        };
        assert_eq!(open.sample(at(105)), (middle, false));
        assert!(open.sample(at(145)).0 < middle);
        assert_eq!(open.sample(at(995)), (0., true));
        assert_eq!(close.sample(at(995)), (1., true));
    }
}
