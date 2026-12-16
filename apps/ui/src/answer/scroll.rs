//! Scroll tracks are siblings of the scrolling elements. The thumb is
//! painted from the current frame's bounds, including streamed text.
use super::*;
use gpui::{MouseButton, MouseDownEvent, Pixels, Point, ScrollEvent, canvas, fill, point};

pub(super) struct Drag {
    scroll: ScrollHandle,
    grab: Pixels,
}

struct Track {
    thumb: Bounds<Pixels>,
    travel: Pixels,
}

fn track(scroll: &ScrollHandle) -> Option<Track> {
    let bounds = scroll.bounds();
    let height = bounds.size.height;
    let max = scroll.max_offset().y;
    if max <= px(0.) || height <= px(20.) {
        return None;
    }
    let length = (height * (height / (height + max))).max(px(20.));
    let travel = height - length;
    let offset = (-scroll.offset().y / max).clamp(0., 1.);
    Some(Track {
        thumb: Bounds::new(
            point(bounds.right() - px(7.), bounds.top() + travel * offset),
            size(px(5.), length),
        ),
        travel,
    })
}

fn move_to(scroll: &ScrollHandle, top: Pixels) {
    let y = -top.clamp(px(0.), scroll.max_offset().y.max(px(0.)));
    scroll.set_offset(point(scroll.offset().x, y));
}

pub(super) fn bar(scroll: &ScrollHandle, cx: &Context<Answer>) -> gpui::Div {
    let paint = scroll.clone();
    let press = scroll.clone();
    let wheel = scroll.clone();
    div()
        .absolute()
        .top(px(0.))
        .right(px(0.))
        .w(px(9.))
        .h_full()
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if let Some(track) = track(&paint) {
                        let hover = track.thumb.contains(&window.mouse_position());
                        let ink = if hover { 0x53677bd9 } else { 0x6474868c };
                        window.paint_quad(fill(track.thumb, gpui::rgba(ink)).corner_radii(px(2.5)));
                    }
                },
            )
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                let Some(track) = track(&press) else {
                    return;
                };
                this.follow_stream = false;
                w.focus(&this.focus, cx);
                if e.position.y >= track.thumb.top() && e.position.y <= track.thumb.bottom() {
                    this.scrollbar = Some(Drag {
                        scroll: press.clone(),
                        grab: e.position.y - track.thumb.top(),
                    });
                } else {
                    let page = press.bounds().size.height;
                    let delta = if e.position.y < track.thumb.top() {
                        -page
                    } else {
                        page
                    };
                    move_to(&press, -press.offset().y + delta);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
            let dy = e.delta.pixel_delta(px(23.8)).y;
            let old = wheel.offset().y;
            move_to(&wheel, -old - dy);
            if wheel.offset().y != old {
                this.follow_stream = false;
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
            move_to(scroll, -old + delta);
            old != scroll.offset().y
        };
        let inner = match part {
            text::Part::Source => edge(&self.source_scroll, true),
            text::Part::Detail(i) => self
                .turns
                .get(i)
                .is_some_and(|turn| !turn.expanded && edge(&turn.preview, true)),
            _ => false,
        };
        inner || edge(&self.scroll, false)
    }

    pub(super) fn drag_to(&mut self, pos: Point<Pixels>, released: bool, cx: &mut Context<Self>) {
        let Some(drag) = &self.scrollbar else {
            self.extend(pos, released, cx);
            return;
        };
        if let Some(track) = track(&drag.scroll) {
            let top = pos.y - drag.scroll.bounds().top() - drag.grab;
            let ratio = (top / track.travel).clamp(0., 1.);
            move_to(&drag.scroll, drag.scroll.max_offset().y * ratio);
        }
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
        move_to(scroll, next);
        cx.notify();
        true
    }
}
