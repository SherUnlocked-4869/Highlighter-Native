//! Source-image pane for a single review window. Painting and pointer input
//! share one viewport in physical pixels, independent of the text layout.
use super::*;
use gpui::{
    CursorStyle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, point,
};
use std::{cell::RefCell, rc::Rc};
#[cfg(test)]
mod tests;
mod tiles;
mod viewport;
pub(super) use viewport::Viewport;

#[derive(Clone, Copy)]
pub(super) enum Zoom {
    Set(i32),
    Step(i32),
}

struct Scene {
    source: Image,
    port: Viewport,
    tiles: tiles::Cache,
    painted: Option<bool>,
}

struct Drag {
    start: [f32; 2],
    origin: [f32; 2],
    moved: bool,
    thumb: Option<(usize, f32)>,
}

pub(super) struct Picture {
    scene: Rc<RefCell<Scene>>,
    drag: Option<Drag>,
}

impl Picture {
    pub(super) fn new(image: Image, resume: Option<ReadingPosition>) -> Self {
        let port = Viewport::new([image.width(), image.height()], resume);
        Self {
            scene: Rc::new(RefCell::new(Scene {
                source: image,
                port,
                tiles: tiles::Cache::default(),
                painted: None,
            })),
            drag: None,
        }
    }

    pub(super) fn position(&self) -> (i32, [f32; 2]) {
        let scene = self.scene.borrow();
        (scene.port.zoom, scene.port.origin)
    }
    pub(super) fn reveal(&mut self, bounds: [i32; 4]) {
        self.scene.borrow_mut().port.reveal(bounds);
    }
    pub(super) fn ready(&self) -> bool {
        self.scene.borrow().painted == Some(true)
    }
    pub(super) fn resume(&mut self, zoom: i32, origin: [f32; 2]) {
        self.drag = None;
        let mut scene = self.scene.borrow_mut();
        scene.port = Viewport::restored(scene.port.dim, zoom, origin);
        scene.painted = None;
    }
    pub(super) fn failed(&self) -> bool {
        self.scene.borrow().painted == Some(false)
    }
    pub(super) fn release(&mut self, w: &mut Window, cx: &mut App) {
        let (zoom, origin) = self.position();
        self.resume(zoom, origin);
        self.scene.borrow_mut().tiles.release(w, cx);
    }

    fn toolbar(&self, palette: Palette, cx: &Context<Review>) -> gpui::Div {
        let s = self.scene.borrow();
        let v = &s.port;
        let wide = v.area.size.width >= px(418.);
        let percent = if s.painted.is_none() {
            "—".into()
        } else {
            v.percent()
        };
        let button = |name: &'static str, label: &'static str, zoom: Zoom, enabled: bool| {
            let selected = matches!(zoom, Zoom::Set(z) if z == v.zoom);
            home::action_button(name, label.into(), false, enabled)
                .aria_label(tr(name))
                .h(px(26.))
                .px(px(6.))
                .min_w(px(26.))
                .rounded(palette.radius.min(px(5.)))
                .flex_none()
                .when(selected, |b| {
                    b.bg(palette.soft)
                        .text_color(palette.on_soft)
                        .border_color(palette.accent)
                })
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.picture.scene.borrow_mut().port.magnify(zoom, None);
                        cx.notify();
                    }))
                })
        };
        div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .px(px(7.))
            .py(px(6.))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.line)
            .text_size(px(13.))
            .text_color(palette.text)
            .when(wide, |v| {
                v.child(
                    div()
                        .pl(px(4.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr("原图")),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .child(button("适应宽度", tr("适应宽度"), Zoom::Set(0), true))
                    .child(button("显示整图", tr("显示整图"), Zoom::Set(-1), true))
                    .child(button("1:1", "1:1", Zoom::Set(100), true)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .child(button("缩小", "−", Zoom::Step(-1), v.scale() > 0.01))
                    .child(
                        div()
                            .min_w(px(43.))
                            .text_center()
                            .text_size(px(12.))
                            .child(percent),
                    )
                    .child(button("放大", "＋", Zoom::Step(1), v.scale() < 4.)),
            )
    }

    pub(super) fn panel(
        &mut self,
        items: &[Row],
        active: usize,
        palette: Palette,
        _w: &mut Window,
        cx: &mut Context<Review>,
    ) -> AnyElement {
        let pane = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(palette.panel)
            .child(self.toolbar(palette, cx));
        if self.failed() {
            return pane
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .justify_center()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .text_color(palette.muted)
                        .child(tr("原图显示失败"))
                        .child(home::control("picture-retry", "重试", false).on_click(
                            cx.listener(|this, _, w, cx| {
                                this.picture.release(w, cx);
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element();
        }
        let selection = items.iter().find(|r| r.id == active).map(|r| r.bounds);
        let state = self.scene.clone();
        let weak = cx.weak_entity();
        let canvas = gpui::canvas(
            |_, _, _| (),
            move |area, _, w, cx| {
                if area.size.width <= px(0.) || area.size.height <= px(0.) {
                    return;
                }
                let mut s = state.borrow_mut();
                let old = (s.painted, s.port.area.size, s.port.dpi);
                s.port.resize(area, w.scale_factor());
                let Scene {
                    source,
                    port,
                    tiles,
                    ..
                } = &mut *s;
                let ok = tiles.paint(source, port, w, cx);
                if ok {
                    port.decorate(selection, palette, w);
                } else {
                    tiles.release(w, cx);
                }
                s.painted = Some(ok);
                if old != (s.painted, s.port.area.size, s.port.dpi) {
                    // Re-render the percentage label once when geometry changes.
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let viewport = div()
            .id("picture-viewport")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .cursor(if self.drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.picture.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(canvas);
        pane.child(viewport).into_any_element()
    }

    fn scroll(this: &mut Review, e: &ScrollEvent, _w: &mut Window, cx: &mut Context<Review>) {
        let delta = e.delta.pixel_delta(px(36.));
        let mut s = this.picture.scene.borrow_mut();
        let port = &mut s.port;
        let mut delta = [f32::from(delta.x), f32::from(delta.y)];
        if e.modifiers.control && delta[1] != 0. {
            port.magnify(
                Zoom::Step(delta[1].signum() as i32),
                Some(port.local(e.position)),
            );
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if delta[0] == 0. && (e.modifiers.shift || port.limit()[1] == 0.) {
            delta.swap(0, 1);
        }
        if !port.pan(std::array::from_fn(|i| {
            port.origin[i] - delta[i] * port.dpi / port.scale()
        })) {
            cx.stop_propagation();
            return;
        }
        let id = port.nearest(&this.items);
        drop(s);
        if let Some(id) = id.filter(|i| *i != this.active) {
            this.follow_picture(id, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn down(this: &mut Review, e: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Review>) {
        let mut s = this.picture.scene.borrow_mut();
        let port = &mut s.port;
        let at = port.local(e.position);
        let mut thumb = None;
        for i in 0..2 {
            let Some(bar) = port.bar(i) else { continue };
            if at[1 - i] >= port.extent()[1 - i] - 11. * port.dpi {
                let factor = port.limit()[i] / bar.travel;
                if !(bar.position..=bar.position + bar.length).contains(&at[i]) {
                    let mut to = port.origin;
                    to[i] = (at[i] - bar.length / 2.) * factor;
                    port.pan(to);
                }
                thumb = Some((i, factor));
                break;
            }
        }
        this.picture.drag = Some(Drag {
            start: at,
            origin: port.origin,
            moved: false,
            thumb,
        });
        let next = thumb.and_then(|_| port.nearest(&this.items));
        drop(s);
        if let Some(id) = next {
            this.follow_picture(id, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn moved(this: &mut Review, e: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Review>) {
        let Some(drag) = this.picture.drag.as_mut() else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            this.picture.drag = None;
            cx.notify();
            return;
        }
        let mut s = this.picture.scene.borrow_mut();
        let port = &mut s.port;
        let pos = port.local(e.position);
        let delta: [f32; 2] = std::array::from_fn(|i| pos[i] - drag.start[i]);
        if !drag.moved && delta.iter().all(|v| v.abs() < 3. * port.dpi) {
            return;
        }
        drag.moved = true;
        let mut to = drag.origin;
        if let Some((axis, factor)) = drag.thumb {
            to[axis] += delta[axis] * factor;
        } else {
            for i in 0..2 {
                to[i] -= delta[i] / port.scale();
            }
        }
        if port.pan(to) {
            let id = port.nearest(&this.items);
            drop(s);
            if let Some(id) = id.filter(|i| *i != this.active) {
                this.follow_picture(id, cx);
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn up(this: &mut Review, e: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Review>) {
        let Some(drag) = this.picture.drag.take() else {
            return;
        };
        if !drag.moved && drag.thumb.is_none() {
            let id = {
                let mut s = this.picture.scene.borrow_mut();
                let pos = s.port.local(e.position);
                s.port.clicked(&this.items, pos)
            };
            if let Some(id) = id {
                this.follow_picture(id, cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

struct Bar {
    position: f32,
    length: f32,
    travel: f32,
}
impl Viewport {
    fn bar(&self, i: usize) -> Option<Bar> {
        let limit = self.limit()[i];
        let length = self.extent()[i];
        if limit <= 0. || length <= 38. * self.dpi {
            return None;
        }
        let page = length / self.scale();
        let thumb = (length * page / self.dim[i] as f32).clamp(22. * self.dpi, length - 1.);
        let travel = length - thumb;
        Some(Bar {
            position: self.origin[i] / limit * travel,
            length: thumb,
            travel,
        })
    }

    fn decorate(&self, selection: Option<[i32; 4]>, palette: Palette, w: &mut Window) {
        if let Some([x, y, width, height]) = selection.filter(|b| b[2] > 0 && b[3] > 0) {
            let block = self
                .rect([x as f32, y as f32, width as f32, height as f32])
                .dilate(px(2.));
            if block.intersects(&self.area) {
                w.paint_quad(gpui::quad(
                    block,
                    px(3.),
                    palette.accent.alpha(0.04),
                    px(2.),
                    palette.accent,
                    Default::default(),
                ));
            }
        }
        for i in 0..2 {
            if let Some(bar) = self.bar(i) {
                let pos = px(bar.position / self.dpi);
                let len = px(bar.length / self.dpi);
                let b = self.area;
                let thumb = if i == 0 {
                    Bounds::new(
                        point(b.left() + pos, b.bottom() - px(8.)),
                        size(len, px(6.)),
                    )
                } else {
                    Bounds::new(point(b.right() - px(8.), b.top() + pos), size(px(6.), len))
                };
                w.paint_quad(
                    gpui::fill(thumb.dilate(px(1.)), palette.surface.alpha(0.7))
                        .corner_radii(px(4.)),
                );
                w.paint_quad(gpui::fill(thumb, palette.muted.alpha(0.92)).corner_radii(px(3.)));
            }
        }
    }
}
