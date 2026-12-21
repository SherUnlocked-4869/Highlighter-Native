//! 每日明细列表的独立纵向滚动：滚轮先移动列表，到边界后才交给页面。
//! 列表右侧绘制细滚动条，只在内容超出时显示滑块，并支持拖动与点击翻页。
use super::*;
use gpui::{Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, canvas, fill, point, size};

pub(super) const MAX_HEIGHT: f32 = 330.;
const BAR_WIDTH: f32 = 9.;
/// The card's right padding is 12px; the 9px track sits inside it.
const BAR_INSET: f32 = 10.;
const THUMB_WIDTH: f32 = 5.;
const THUMB_MIN: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    top: f32,
    length: f32,
    travel: f32,
    max: f32,
}

fn bar_geometry(viewport: f32, max: f32, offset: f32) -> Option<Bar> {
    if !viewport.is_finite() || !max.is_finite() || !offset.is_finite() || viewport <= 20. || max <= 0. {
        return None;
    }
    let length = (viewport * viewport / (viewport + max)).clamp(THUMB_MIN, viewport);
    let travel = viewport - length;
    let ratio = (-offset / max).clamp(0., 1.);
    Some(Bar { top: travel * ratio, length, travel, max })
}

fn scroll_axis(offset: Pixels, delta: Pixels, max: Pixels) -> Pixels {
    (offset + delta).clamp(-max.max(px(0.)), px(0.))
}

/// Returns the clamped offset and whether the page wheel should be blocked.
/// A vertical wheel is blocked only when the list actually moved vertically;
/// a purely horizontal wheel is blocked because the page would turn it vertical.
fn wheel_step(old: Point<Pixels>, delta: Point<Pixels>, max: Point<Pixels>) -> Option<(Point<Pixels>, bool)> {
    let next = point(
        scroll_axis(old.x, delta.x, max.x),
        scroll_axis(old.y, delta.y, max.y),
    );
    if next == old {
        return None;
    }
    let consumed = next.y != old.y || delta.y == px(0.);
    Some((next, consumed))
}

impl Usage {
    /// 滚轮在卡片内先移动列表；只有列表这一轴已到边界时才冒泡给页面。
    pub(super) fn wheel_daily(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let max = self.daily_scroll.max_offset();
        let old = self.daily_scroll.offset();
        // 一档滚轮按系统行数滚动，每行对应一条每日记录。
        let line = px(if general::compact() { 32. } else { 36. });
        let delta = event.delta.pixel_delta(line);
        let Some((next, consumed)) = wheel_step(old, delta, max) else {
            return;
        };
        self.daily_scroll.set_offset(next);
        if consumed {
            cx.stop_propagation();
        }
        cx.notify();
    }

    fn daily_bar(&self) -> Option<Bar> {
        let bounds = self.daily_scroll.bounds();
        bar_geometry(
            f32::from(bounds.size.height),
            f32::from(self.daily_scroll.max_offset().y),
            f32::from(self.daily_scroll.offset().y),
        )
    }

    fn drag_daily(&mut self, y: Pixels, start: bool, cx: &mut Context<Self>) {
        let bounds = self.daily_scroll.bounds();
        let Some(bar) = self.daily_bar() else { return };
        let y = f32::from(y - bounds.top());
        if start {
            let grab = y - bar.top;
            if (0.0..=bar.length).contains(&grab) {
                self.daily_drag = Some(grab);
            } else {
                // 点滑块以外的轨道时翻一页，不开始拖动。
                let page = f32::from(bounds.size.height).max(1.);
                let delta = if grab < 0. { page } else { -page };
                let next = (f32::from(self.daily_scroll.offset().y) + delta).clamp(-bar.max, 0.);
                self.daily_scroll.set_offset(point(self.daily_scroll.offset().x, px(next)));
            }
            cx.notify();
            return;
        }
        let Some(grab) = self.daily_drag else { return };
        let ratio = ((y - grab) / bar.travel.max(1.)).clamp(0., 1.);
        self.daily_scroll.set_offset(point(self.daily_scroll.offset().x, px(-ratio * bar.max)));
        cx.notify();
    }

    pub(super) fn daily_track(&self, cx: &Context<Self>) -> Stateful<Div> {
        let scroll = self.daily_scroll.clone();
        let dragging = self.daily_drag.is_some();
        let hovered = self.daily_bar_hover;
        let occupied = self.daily_bar().is_some();
        let owner = cx.weak_entity();
        div().id("usage-daily-track").absolute().top_0().right(px(-BAR_INSET)).bottom_0().w(px(BAR_WIDTH))
            .when(occupied || dragging, |d| d.cursor_pointer())
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if this.daily_bar_hover != *over {
                    this.daily_bar_hover = *over;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.drag_daily(e.position.y, true, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.daily_drag.take().is_some() { cx.notify(); }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.daily_drag.take().is_some() { cx.notify(); }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let Some(bar) = bar_geometry(
                            f32::from(bounds.size.height),
                            f32::from(scroll.max_offset().y),
                            f32::from(scroll.offset().y),
                        ) else { return };
                        let ink = muted().alpha(if dragging || hovered { 0.85 } else { 0.55 });
                        let origin = point(bounds.right() - px(7.), bounds.top() + px(bar.top));
                        w.paint_quad(fill(Bounds::new(origin, size(px(THUMB_WIDTH), px(bar.length))), ink)
                            .corner_radii(px(2.5)));
                        if dragging {
                            let owner = owner.clone();
                            w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                                if phase != gpui::DispatchPhase::Capture { return; }
                                let _ = owner.update(cx, |this, cx| {
                                    if e.dragging() { this.drag_daily(e.position.y, false, cx); }
                                    else { this.daily_drag = None; cx.notify(); }
                                });
                            });
                        }
                    },
                ).size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_length_and_travel_follow_visible_ratio() {
        let bar = bar_geometry(330., 300., 0.).unwrap();
        let length = 330. * 330. / 630.;
        assert!((bar.length - length).abs() < 0.01);
        assert!((bar.travel - (330. - length)).abs() < 0.01);
        assert_eq!(bar.top, 0.);
        let bottom = bar_geometry(330., 300., -300.).unwrap();
        assert!((bottom.top - bar.travel).abs() < 0.01);
        let middle = bar_geometry(330., 300., -150.).unwrap();
        assert!((middle.top - bar.travel / 2.).abs() < 0.01);
    }

    #[test]
    fn no_thumb_without_vertical_overflow() {
        assert!(bar_geometry(330., 0., 0.).is_none());
        assert!(bar_geometry(10., 300., 0.).is_none());
        assert!(bar_geometry(330., f32::NAN, 0.).is_none());
    }

    #[test]
    fn wheel_step_clamps_at_both_edges() {
        assert_eq!(scroll_axis(px(0.), px(60.), px(300.)), px(0.));
        assert_eq!(scroll_axis(px(-20.), px(-60.), px(300.)), px(-80.));
        assert_eq!(scroll_axis(px(-260.), px(-60.), px(300.)), px(-300.));
        assert_eq!(scroll_axis(px(-300.), px(60.), px(300.)), px(-240.));
        assert_eq!(scroll_axis(px(0.), px(-60.), px(0.)), px(0.));
    }

    #[test]
    fn wheel_stays_in_list_until_an_edge_then_reaches_page() {
        let max = point(px(200.), px(300.));
        // 列表有空间时只滚列表，页面不动。
        let (next, consumed) = wheel_step(point(px(0.), px(-20.)), point(px(0.), px(-60.)), max).unwrap();
        assert_eq!(next, point(px(0.), px(-80.)));
        assert!(consumed);
        // 到顶或到底后交给页面继续滚动。
        assert!(wheel_step(point(px(0.), px(0.)), point(px(0.), px(60.)), max).is_none());
        assert!(wheel_step(point(px(0.), px(-300.)), point(px(0.), px(-60.)), max).is_none());
        // 反向离开边界时列表重新接管。
        let (next, consumed) = wheel_step(point(px(0.), px(-300.)), point(px(0.), px(60.)), max).unwrap();
        assert_eq!(next, point(px(0.), px(-240.)));
        assert!(consumed);
    }

    #[test]
    fn horizontal_wheel_moves_only_the_table() {
        let max = point(px(160.), px(0.));
        // Shift+滚轮只有横向增量：列表横向可滚时不应带动页面。
        let (next, consumed) = wheel_step(point(px(0.), px(0.)), point(px(-60.), px(0.)), max).unwrap();
        assert_eq!(next, point(px(-60.), px(0.)));
        assert!(consumed);
        // 横向也已到边界时不再拦截。
        assert!(wheel_step(point(px(-160.), px(0.)), point(px(-60.), px(0.)), max).is_none());
    }

    #[test]
    fn diagonal_trackpad_keeps_page_when_list_cannot_scroll_vertically() {
        // 纵向已到底但横向还有空间：横向移动列表，纵向交给页面。
        let (next, consumed) = wheel_step(point(px(0.), px(-300.)), point(px(-40.), px(-30.)), point(px(160.), px(300.))).unwrap();
        assert_eq!(next, point(px(-40.), px(-300.)));
        assert!(!consumed);
    }
}
