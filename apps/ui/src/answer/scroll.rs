//! Scroll tracks are siblings of the scrolling elements. The thumb is
//! painted from the current frame's bounds, including streamed text.
use super::*;
use gpui::{MouseButton, MouseDownEvent, Pixels, Point, ScrollEvent, canvas, fill, point};

pub(super) struct Drag {
    scroll: ScrollHandle,
    grab: Pixels,
    axis: Axis,
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn at(self, pos: Point<Pixels>) -> Pixels {
        match self {
            Self::X => pos.x,
            Self::Y => pos.y,
        }
    }

    fn length(self, bounds: Bounds<Pixels>) -> Pixels {
        match self {
            Self::X => bounds.size.width,
            Self::Y => bounds.size.height,
        }
    }

    fn move_to(self, scroll: &ScrollHandle, distance: Pixels) {
        let next = -distance.clamp(px(0.), self.at(scroll.max_offset()).max(px(0.)));
        let mut offset = scroll.offset();
        match self {
            Self::X => offset.x = next,
            Self::Y => offset.y = next,
        }
        scroll.set_offset(offset);
    }
}

struct Track {
    thumb: Bounds<Pixels>,
    travel: Pixels,
}

fn track(scroll: &ScrollHandle, axis: Axis) -> Option<Track> {
    let bounds = scroll.bounds();
    let extent = axis.length(bounds);
    let max = axis.at(scroll.max_offset());
    if max <= px(0.) || extent <= px(20.) {
        return None;
    }
    let length = (extent * (extent / (extent + max))).max(px(20.));
    let travel = extent - length;
    let offset = (-axis.at(scroll.offset()) / max).clamp(0., 1.);
    Some(Track {
        thumb: match axis {
            Axis::Y => Bounds::new(
                point(bounds.right() - px(7.), bounds.top() + travel * offset),
                size(px(5.), length),
            ),
            Axis::X => Bounds::new(
                point(bounds.left() + travel * offset, bounds.bottom() + px(2.)),
                size(length, px(5.)),
            ),
        },
        travel,
    })
}

impl Drag {
    pub(super) fn move_to(&self, pos: Point<Pixels>) {
        let axis = self.axis;
        if let Some(track) = track(&self.scroll, axis) {
            let top = axis.at(pos) - axis.at(self.scroll.bounds().origin) - self.grab;
            let ratio = (top / track.travel).clamp(0., 1.);
            axis.move_to(&self.scroll, axis.at(self.scroll.max_offset()) * ratio);
        }
    }
}

pub(super) trait Owner: 'static {
    fn user_scroll(&mut self);
    fn scroll_focus(&self) -> &FocusHandle;
    fn start_drag(&mut self, drag: Drag);
}

impl Owner for Answer {
    fn user_scroll(&mut self) {
        self.follow_stream = false;
    }
    fn scroll_focus(&self) -> &FocusHandle {
        &self.focus
    }
    fn start_drag(&mut self, drag: Drag) {
        self.scrollbar = Some(drag);
    }
}

pub(super) fn wide<T: Owner>(
    scroll: &ScrollHandle,
    color: gpui::Rgba,
    cx: &Context<T>,
    body: gpui::Stateful<gpui::Div>,
) -> gpui::Div {
    let wheel = scroll.clone();
    div()
        .relative()
        .my(px(10.))
        .child(
            body.overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(scroll),
        )
        .child(rail(scroll, Axis::X, color, cx))
        .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
            // Keep a vertical wheel over code scrolling the conversation.
            // The scroller itself already handles a native horizontal gesture.
            let delta = e.delta.pixel_delta(px(23.8));
            if e.modifiers.shift && delta.x == px(0.) && wheel.max_offset().x > px(0.) {
                Axis::X.move_to(&wheel, -wheel.offset().x - delta.y);
                this.user_scroll();
                cx.stop_propagation();
                cx.notify();
            }
        }))
}

pub(super) fn bar<T: Owner>(
    scroll: &ScrollHandle,
    color: gpui::Rgba,
    cx: &Context<T>,
) -> gpui::Div {
    rail(scroll, Axis::Y, color, cx)
}

fn rail<T: Owner>(
    scroll: &ScrollHandle,
    axis: Axis,
    color: gpui::Rgba,
    cx: &Context<T>,
) -> gpui::Div {
    let paint = scroll.clone();
    let press = scroll.clone();
    let wheel = scroll.clone();
    div()
        .absolute()
        .right(px(0.))
        .when(axis == Axis::Y, |d| d.top(px(0.)).w(px(9.)).h_full())
        .when(axis == Axis::X, |d| d.bottom(px(-9.)).h(px(9.)).w_full())
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if let Some(track) = track(&paint, axis) {
                        let hover = track.thumb.contains(&window.mouse_position());
                        let ink = color.alpha(if hover { 0.85 } else { 0.55 });
                        window.paint_quad(fill(track.thumb, ink).corner_radii(px(2.5)));
                    }
                },
            )
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                let Some(track) = track(&press, axis) else {
                    return;
                };
                this.user_scroll();
                w.focus(this.scroll_focus(), cx);
                let grab = axis.at(e.position) - axis.at(track.thumb.origin);
                if grab >= px(0.) && grab <= axis.length(track.thumb) {
                    this.start_drag(Drag {
                        scroll: press.clone(),
                        grab,
                        axis,
                    });
                } else {
                    let page = axis.length(press.bounds());
                    let delta = if grab < px(0.) { -page } else { page };
                    axis.move_to(&press, -axis.at(press.offset()) + delta);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
            let delta = axis.at(e.delta.pixel_delta(px(23.8)));
            let old = axis.at(wheel.offset());
            axis.move_to(&wheel, -old - delta);
            if axis.at(wheel.offset()) != old {
                this.user_scroll();
                cx.stop_propagation();
                cx.notify();
            }
        }))
}

impl Answer {
    // Give the source and reasoning preview first refusal, then let the
    // conversation continue scrolling when the inner viewport reaches an end.
    pub(super) fn scroll_selection(
        &self,
        part: text::Part,
        pos: Point<Pixels>,
        step: Pixels,
    ) -> bool {
        let edge = |scroll: &ScrollHandle, nested: bool| {
            let bounds = scroll.bounds();
            if scroll.max_offset().y <= px(0.) || (nested && !bounds.contains(&pos)) {
                return false;
            }
            let delta = if pos.y < bounds.top() + px(12.) {
                -step
            } else if pos.y > bounds.bottom() - px(12.) {
                step
            } else {
                return false;
            };
            let old = scroll.offset().y;
            Axis::Y.move_to(scroll, -old + delta);
            old != scroll.offset().y
        };
        let inner = match part {
            text::Part::Source => edge(&self.source_scroll, true),
            text::Part::Detail(i) => self
                .turns
                .get(i)
                .is_some_and(|turn| !turn.expanded && edge(&turn.preview, true)),
            text::Part::Result(i) => self.turns.get(i).is_some_and(|turn| {
                turn.answer.horizontal.iter().any(|scroll| {
                    let bounds = scroll.bounds();
                    if scroll.max_offset().x <= px(0.)
                        || pos.y < bounds.top()
                        || pos.y > bounds.bottom()
                    {
                        return false;
                    }
                    let delta = if pos.x < bounds.left() + px(12.) {
                        -step
                    } else if pos.x > bounds.right() - px(12.) {
                        step
                    } else {
                        return false;
                    };
                    let old = scroll.offset().x;
                    Axis::X.move_to(scroll, -old + delta);
                    scroll.offset().x != old
                })
            }),
            _ => false,
        };
        inner || edge(&self.scroll, false)
    }

    pub(super) fn drag_to(&mut self, pos: Point<Pixels>, released: bool, cx: &mut Context<Self>) {
        let Some(drag) = &self.scrollbar else {
            self.extend(pos, released, cx);
            return;
        };
        drag.move_to(pos);
        if released {
            self.scrollbar = None;
        }
        cx.notify();
    }

    pub(super) fn scroll_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let scroll = &self.scroll;
        let page = (scroll.bounds().size.height - px(24.)).max(px(24.));
        let top = -scroll.offset().y;
        let next = match key {
            "home" => px(0.),
            "end" => scroll.max_offset().y,
            "up" => top - px(40.),
            "down" => top + px(40.),
            "pageup" => top - page,
            "pagedown" => top + page,
            "space" if shift => top - page,
            "space" => top + page,
            _ => return false,
        };
        self.follow_stream = false;
        Axis::Y.move_to(scroll, next);
        cx.notify();
        true
    }
}
