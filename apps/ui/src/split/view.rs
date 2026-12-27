use super::*;
use crate::home::panel_color as rgb;
use gpui::{Stateful, rgba};

const SIDE: f32 = 258.;
const HEADER: f32 = 58.;
const FOOT: f32 = 54.;
const RULER: f32 = 26.;

#[derive(Clone, Copy)]
struct Transform {
    origin: [f32; 2],
    scale: f32,
    extent: [f32; 2],
}
impl Transform {
    fn screen(self, d: usize, x: u32) -> f32 {
        self.origin[d] + x as f32 * self.scale
    }
    fn source(self, d: usize, x: f32) -> f32 {
        (x - self.origin[d]) / self.scale
    }
}
fn box_at(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}
fn action(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    run: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    home::action_button(id, tr(label).into(), false, enabled)
        .px(px(9.))
        .flex_none()
        .when(enabled, |d| d.on_click(run))
}
fn choice(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
    enabled: bool,
    run: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    if enabled {
        home::segment(id, tr(label), selected).on_click(run)
    } else {
        home::action_button(id, tr(label).into(), false, false)
            .aria_toggled(selected.into())
            .h(px(if home::general::compact() { 24. } else { 28. }))
            .px(px(10.))
            .text_size(px(12.5))
            .when(selected, |d| {
                d.bg(rgb(0xe5f1ff)).text_color(home::selected_text())
            })
    }
}
fn group() -> Div {
    div().flex().items_center().gap(px(6.)).flex_none()
}

impl Editor {
    fn transform(&self, w: &Window) -> Transform {
        let area = w.viewport_size();
        let extent = [
            (f32::from(area.width) - SIDE).max(1.),
            (f32::from(area.height) - HEADER - FOOT).max(1.),
        ];
        let dim = self.source.dim.map(|n| n as f32);
        let scale = if self.fit {
            ((extent[0] - RULER - 40.) / dim[0])
                .min((extent[1] - RULER - 40.) / dim[1])
                .clamp(0.001, 1.)
        } else {
            self.zoom
        };
        let origin =
            std::array::from_fn(|d| (extent[d] + RULER - dim[d] * scale) * 0.5 + self.pan[d]);
        Transform {
            origin,
            scale,
            extent,
        }
    }
    fn local(&self, p: Point<Pixels>) -> [f32; 2] {
        let origin = self.origin.get();
        [f32::from(p.x - origin.x), f32::from(p.y - origin.y)]
    }
    fn down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        w.focus(&self.focus, cx);
        let t = self.transform(w);
        let p = self.local(e.position);
        let src = [t.source(0, p[0]), t.source(1, p[1])];
        if p[0] < RULER || p[1] < RULER {
            let d = usize::from(p[0] < RULER);
            self.change(d, None, src[d].round() as u32, w, cx);
            return;
        }
        if (0..2).any(|d| src[d] < 0. || src[d] >= self.source.dim[d] as f32) {
            self.picked = None;
            self.sync(w, cx);
            return;
        }
        let mut distance = 10.;
        let mut hit = None;
        for d in 0..2 {
            for (i, line) in self.plan.cuts[d].iter().enumerate() {
                let gap = (p[d] - t.screen(d, line.pos)).abs();
                if gap < distance {
                    distance = gap;
                    hit = Some((d, i));
                }
            }
        }
        self.picked = hit;
        if let Some((d, i)) = hit {
            self.drag = Some((src[d] - self.plan.cuts[d][i].pos as f32, false));
        } else {
            let indices: [usize; 2] = std::array::from_fn(|d| {
                self.plan.cuts[d].partition_point(|c| c.pos as f32 <= src[d])
            });
            let index = indices[1] * (self.plan.cuts[0].len() + 1) + indices[0];
            self.plan.chosen[index] = !self.plan.chosen[index];
            self.retry = None;
        }
        self.sync(w, cx);
    }
    fn moved(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let (Some((offset, _)), Some((d, i))) = (self.drag, self.picked) else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let x = (self.transform(w).source(d, self.local(e.position)[d]) - offset).round();
        self.change(d, Some(i), x as u32, w, cx);
    }
    fn scroll(&mut self, e: &ScrollEvent, w: &mut Window, cx: &mut Context<Self>) {
        let t = self.transform(w);
        let delta = e.delta.pixel_delta(px(36.));
        let p = self.local(e.position);
        self.fit = false;
        self.zoom = t.scale;
        if e.modifiers.control {
            self.zoom =
                (t.scale * if delta.y > px(0.) { 1.12 } else { 1. / 1.12 }).clamp(0.001, 8.);
            for d in 0..2 {
                self.pan[d] +=
                    (self.source.dim[d] as f32 * 0.5 - t.source(d, p[d])) * (self.zoom - t.scale);
            }
        } else {
            self.pan[0] += f32::from(delta.x);
            self.pan[1] += f32::from(delta.y);
        }
        for d in 0..2 {
            let room =
                ((self.zoom * self.source.dim[d] as f32 + t.extent[d] - RULER) * 0.5 - 28.).max(0.);
            self.pan[d] = self.pan[d].clamp(-room, room);
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn canvas(&self, w: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.transform(w);
        let origin = self.origin.clone();
        let dim = self.source.dim;
        let [left, top] = t.origin;
        let [width, height] = dim.map(|n| n as f32 * t.scale);
        let mut viewport = div()
            .id("split-canvas")
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(0xe8edf4))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_scroll(cx.listener(Self::scroll))
            .child(
                gpui::canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                box_at(left, top, width, height)
                    .bg(gpui::rgb(0xffffff))
                    .shadow_md()
                    .child(gpui::img(self.source.thumbnail.clone()).size_full()),
            );
        if self.boxes
            && let Some(profile) = &self.profile
        {
            let rects = profile.boxes.clone();
            viewport = viewport.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, w, _| {
                        for [x, y, r, b] in rects {
                            let rect = Bounds::new(
                                gpui::point(
                                    bounds.left() + px(t.screen(0, x)),
                                    bounds.top() + px(t.screen(1, y)),
                                ),
                                size(px((r - x) as f32 * t.scale), px((b - y) as f32 * t.scale)),
                            );
                            if rect.intersects(&bounds) {
                                w.paint_quad(gpui::fill(rect, rgba(0xf4a72b55)));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        for (i, [x, y, r, b]) in self.plan.blocks(dim).into_iter().enumerate() {
            let selected = self.plan.chosen[i];
            let bw = (r - x) as f32 * t.scale;
            let bh = (b - y) as f32 * t.scale;
            let label = format!("{} · {}×{}", i + 1, r - x, b - y);
            viewport = viewport.child(
                box_at(t.screen(0, x), t.screen(1, y), bw, bh)
                    .overflow_hidden()
                    .when(!selected, |v| v.bg(rgba(0x253b5260)))
                    .when(bw > 18. && bh > 18., |v| {
                        v.child(
                            div()
                                .absolute()
                                .top(px(2.))
                                .left(px(2.))
                                .flex().items_center().gap(px(5.))
                                .rounded(home::general::edge(5.))
                                .bg(rgb(0xffffff))
                                .text_size(px(11.5))
                                .text_color(rgb(0x1e3651))
                                .child(home::check_mark(selected, 15.))
                                .when(bw > 116., |d| d.pr(px(5.)).child(label)),
                        )
                    }),
            );
        }
        for d in 0..2 {
            for (i, cut) in self.plan.cuts[d].iter().enumerate() {
                let x = t.screen(d, cut.pos);
                let active = self.picked == Some((d, i));
                let color = if cut.pending {
                    0xc64a25
                } else if active {
                    0x0aa783
                } else {
                    0x1763cc
                };
                let line = if d == 0 {
                    box_at(x - 1., top, 2., height)
                } else {
                    box_at(left, x - 1., width, 2.)
                };
                viewport = viewport.child(line.bg(gpui::rgb(color)));
                if active {
                    viewport = viewport.child(
                        box_at(
                            if d == 0 { x + 4. } else { left + 5. },
                            if d == 0 { top + 32. } else { x + 4. },
                            60.,
                            21.,
                        )
                        .rounded(home::general::edge(6.))
                        .bg(gpui::rgb(color))
                        .text_color(gpui::rgb(0xffffff))
                        .text_size(px(11.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(format!("{} px", cut.pos)),
                    );
                }
            }
        }
        viewport = viewport
            .child(box_at(0., 0., t.extent[0], RULER).bg(rgb(0xf8fafc)))
            .child(box_at(0., 0., RULER, t.extent[1]).bg(rgb(0xf8fafc)));
        let tick = 10f32.powf((48. / t.scale).log10().ceil()).max(1.) as u32;
        for d in 0..2 {
            let first = (t.source(d, RULER).max(0.) as u32).div_ceil(tick) * tick;
            for pos in (first..=dim[d]).step_by(tick as usize) {
                let offset = t.screen(d, pos);
                if offset > t.extent[d] {
                    break;
                }
                let cell = if d == 0 {
                    box_at(offset, 3., 60., 23.).border_l_1().pl(px(3.))
                } else {
                    box_at(0., offset, RULER, 20.).border_t_1()
                };
                viewport = viewport.child(
                    cell.text_size(px(9.))
                        .text_color(rgb(0x53657d))
                        .border_color(rgb(0xc5d1e0))
                        .child(pos.to_string()),
                );
            }
        }
        viewport.child(
            box_at(0., 0., RULER, RULER)
                .text_size(px(10.))
                .bg(rgb(0xdce5ee))
                .child("X/Y"),
        )
    }
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let [width, height] = self.source.dim;
        let row = group().h(px(HEADER)).px(px(10.)).bg(rgb(0xffffff)).child(
            crate::window_frame::title_region()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr("智能拆图")),
                )
                .child(note(format!("{width} × {height}"))),
        );
        let enabled = !self.locked();
        let mut modes = home::segments().flex_none().flex_nowrap();
        for (mode, label) in [
            (Mode::Smart, "智能"),
            (Mode::Equal, "均等"),
            (Mode::Precise, "精确"),
        ] {
            modes = modes.child(choice(
                ("mode", mode as usize),
                label,
                self.plan.mode == mode,
                enabled,
                cx.listener(move |this, _, w, cx| {
                    if mode != this.plan.mode {
                        let mut next = this.plan.clone();
                        next.mode = mode;
                        this.recompute(next, w, cx);
                    }
                }),
            ));
        }
        let zoom = home::segments()
            .flex_none()
            .flex_nowrap()
            .child(
                home::segment("fit", tr("适应窗口"), self.fit).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.fit = true;
                        this.pan = [0.; 2];
                        cx.notify();
                    },
                )),
            )
            .child(
                home::segment("actual", "100%", !self.fit && self.zoom == 1.).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.fit = false;
                        this.zoom = 1.;
                        this.pan = [0.; 2];
                        cx.notify();
                    }),
                ),
            );
        row.child(modes)
            .child(action(
                "open-source",
                "打开 PNG",
                enabled,
                cx.listener(|this, _, w, cx| this.open_file(w, cx)),
            ))
            .child(zoom)
            .child(
                crate::panel_chrome::close("close-split")
                    .tab_index(0)
                    .aria_label(tr("关闭拆图编辑器"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        if this.export.is_some() {
                            this.export(cx)
                        } else {
                            w.remove_window()
                        }
                    })),
            )
    }
    fn side(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let enabled = !self.locked();
        let mut axes = home::segments().flex_none().flex_nowrap();
        for (d, label) in ["纵向", "横向", "网格"].into_iter().enumerate() {
            axes = axes.child(
                choice(
                    ("axis", d),
                    label,
                    self.plan.axis == d,
                    enabled,
                    cx.listener(move |this, _, w, cx| {
                        if this.plan.axis != d {
                            let mut next = this.plan.clone();
                            next.axis = d;
                            this.recompute(next, w, cx)
                        }
                    }),
                )
                .px(px(5.))
                .flex_grow(1.),
            );
        }
        let precise = self.plan.mode == Mode::Precise;
        let mut side = div()
            .id("split-side")
            .w(px(SIDE))
            .h_full()
            .overflow_y_scroll()
            .flex_none()
            .p(px(14.))
            .bg(rgb(0xffffff))
            .child(title("切分方向"))
            .child(axes)
            .child(title("参数"));
        if precise {
            let percent = self.plan.percent[self.axis()];
            side = side.child(
                group()
                    .mb(px(6.))
                    .child(div().flex_1().child(tr("单位")))
                    .child(self.picker.setting(
                        "unit",
                        "单位",
                        ["像素", "百分比"],
                        usize::from(percent),
                        112.,
                        enabled,
                        cx,
                        |this, idx, w, cx| {
                            if idx == usize::from(this.plan.percent[this.axis()]) {
                                return;
                            }
                            let mut next = this.plan.clone();
                            for d in 0..2 {
                                if next.axis == d || next.axis == 2 {
                                    next.percent[d] = idx == 1;
                                    next.step[d] = if idx == 1 { 25. } else { 300. };
                                }
                            }
                            this.recompute(next, w, cx);
                        },
                    )),
            );
        }
        let field = |entity: &Entity<input::TextInput>| {
            div()
                .flex_1()
                .border_1()
                .rounded(home::general::edge(6.))
                .overflow_hidden()
                .border_color(rgb(0xd1deeb))
                .child(entity.clone())
        };
        side = side
            .child(
                group()
                    .child(tr(if precise { "步长" } else { "份数" }))
                    .child(field(&self.amount))
                    .child(action(
                        "apply-count",
                        "应用",
                        enabled,
                        cx.listener(|this, _, w, cx| this.apply_amount(w, cx)),
                    )),
            )
            .child(note(match self.plan.mode {
                Mode::Smart => "先找段间空白，再找行间空白，并避让文字框",
                Mode::Equal => "整除后的余像素依序分给前几块",
                Mode::Precise => "按源图尺寸设置步长，保留最后一个分块",
            }))
            .child(title("切线坐标"))
            .child(group().child(field(&self.coordinate)).child(action(
                "apply-cut",
                "应用",
                enabled && self.picked.is_some(),
                cx.listener(|this, _, w, cx| this.apply_position(w, cx)),
            )))
            .child(note("源图像素。点击标尺加线，选中后可精确输入。"))
            .child(
                group()
                    .mt(px(14.))
                    .child(action(
                        "undo",
                        "撤销",
                        enabled && !self.past.is_empty(),
                        cx.listener(|this, _, w, cx| this.undo(false, w, cx)),
                    ))
                    .child(action(
                        "redo",
                        "重做",
                        enabled && !self.future.is_empty(),
                        cx.listener(|this, _, w, cx| this.undo(true, w, cx)),
                    ))
                    .child(action(
                        "reset",
                        "重置",
                        enabled,
                        cx.listener(|this, _, w, cx| {
                            this.recompute(Plan::new(this.source.dim, this.plan.mode), w, cx)
                        }),
                    )),
            )
            .child(
                group()
                    .mt(px(7.))
                    .flex_wrap()
                    .child(action(
                        "equal",
                        "恢复等分",
                        enabled,
                        cx.listener(|this, _, w, cx| {
                            let mut next = this.plan.clone();
                            next.mode = Mode::Equal;
                            this.recompute(next, w, cx)
                        }),
                    ))
                    .child(
                        home::segment(
                            "boxes",
                            tr(if self.boxes {
                                "隐藏文字框"
                            } else {
                                "显示文字框"
                            }),
                            self.boxes,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.boxes = !this.boxes;
                            cx.notify()
                        })),
                    ),
            );
        if self.plan.pending() > 0 {
            let selected = self
                .picked
                .filter(|&(d, i)| self.plan.cuts[d].get(i).is_some_and(|cut| cut.pending));
            side = side.child(title("待确认")).child(
                group()
                    .flex_wrap()
                    .child(action(
                        "adopt",
                        "采用此线",
                        enabled && selected.is_some(),
                        cx.listener(move |this, _, _, cx| {
                            if let Some((d, i)) = selected
                                && this.picked == selected
                                && !this.locked()
                                && this.plan.cuts[d].get(i).is_some_and(|cut| cut.pending)
                            {
                                this.remember();
                                this.plan.cuts[d][i].pending = false;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(action(
                        "adopt-all",
                        "全部采用",
                        enabled,
                        cx.listener(|this, _, _, cx| {
                            if !this.locked() {
                                this.remember();
                                for c in this.plan.cuts.iter_mut().flatten() {
                                    c.pending = false
                                }
                                cx.notify();
                            }
                        }),
                    )),
            );
            for d in 0..2 {
                for (i, cut) in self.plan.cuts[d]
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.pending)
                {
                    let label = tr_format!(
                        "{} {} · 可能穿过文字",
                        "{} {} · May cut text",
                        "{} {} · 可能穿過文字",
                        tr(if d == 0 { "纵向" } else { "横向" }),
                        cut.pos
                    );
                    side = side.child(
                        div()
                            .id(("warning", d * 100 + i))
                            .role(Role::Button)
                            .aria_label(label.clone())
                            .aria_selected(self.picked == Some((d, i)))
                            .tab_index(0)
                            .cursor_pointer()
                            .py(px(5.))
                            .px(px(4.))
                            .rounded(home::general::edge(6.))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .text_color(rgb(0xb7451d))
                            .when(self.picked == Some((d, i)), |v| {
                                v.bg(rgb(0xe5f1ff)).text_color(home::selected_text())
                            })
                            .hover(|v| v.bg(rgb(0xdceafa)).text_color(rgb(0x1e3651)))
                            .focus_visible(|v| v.border_color(home::field_focus_color()))
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.picked = Some((d, i));
                                this.sync(w, cx);
                                w.focus(&this.focus, cx)
                            })),
                    );
                }
            }
        }
        side
    }
}
impl Render for Editor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::palette::Palette::current(w);
        let n = self.plan.chosen.iter().filter(|v| **v).count();
        let total = self.plan.chosen.len();
        let blocked = self.export.is_none()
            && (self.pending || n == 0 || self.plan.mode == Mode::Smart && self.analyzing);
        let export = if self.export.is_some() {
            "取消"
        } else if self.retry.is_some() {
            "重试剩余"
        } else {
            "导出 PNG"
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .text_size(px(13.))
            .font_family("Segoe UI Variable Text")
            .text_color(rgb(0x1e3651))
            .bg(rgb(0xf8fafc))
            .capture_key_down(cx.listener(Self::key))
            .on_key_down(home::tab_navigation)
            .child(self.header(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.canvas(w, cx))
                    .child(self.side(cx)),
            )
            .child(
                group()
                    .h(px(FOOT))
                    .px(px(12.))
                    .gap(px(12.))
                    .child(
                        home::check_control("all", tr("全选"), n == total, !self.locked())
                            .when(!self.locked(), |d| d.on_click(cx.listener(move |this, _, _, cx| {
                                if !this.locked() {
                                    this.plan.chosen.fill(n != total);
                                    this.retry = None;
                                    cx.notify()
                                }
                            }))),
                    )
                    .child(note(tr_format!(
                        "已选 {n} / {total} 块", "{n} / {total} selected", "已選 {n} / {total} 塊"
                    )))
                    .child(note(self.status.caption()).flex_1().min_w_0().truncate())
                    .child(note("格式  PNG"))
                    .child(
                        home::action_button("export", tr(export).into(), true, !blocked)
                            .when(!blocked, |b| b.on_click(cx.listener(|this, _, _, cx| this.export(cx)))),
                    ),
            )
    }
}
