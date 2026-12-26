use super::*;

impl Gallery {
    pub(in crate::home::shots) fn compare_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(pair) = &mut self.comparison else {
            return;
        };
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            "escape" => self.release_comparison(cx),
            "space" if pair.overlay => pair.space = true,
            "=" | "+" => pair.view.step(1),
            "-" => pair.view.step(-1),
            "0" => pair.view.step(0),
            "f3" if !m.control
                && !m.alt
                && !m.platform
                && !e.is_held
                && pair.next_difference(m.shift) => {}
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn compare_canvas(&self, side: usize, cx: &Context<Self>) -> Div {
        let pair = self.comparison.as_ref().unwrap();
        let photo = &pair.photos.as_ref().unwrap()[side];
        let image = photo.image.clone();
        let detail = photo.visible.clone();
        let requested = photo.request;
        let view = pair.view;
        let dims = photo.size();
        let overview = photo.source.overview;
        let metrics = photo.metrics.clone();
        let marker = pair.differences.current();
        let weak = cx.weak_entity();
        let canvas = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                    return;
                }
                let dpi = w.scale_factor();
                let layout = view.layout(bounds, dpi, dims);
                metrics.set(layout.metrics);
                let id = image.id;
                let mut failed = w
                    .paint_image(
                        layout.rect,
                        layout.rect,
                        Default::default(),
                        image,
                        0,
                        false,
                    )
                    .is_err();
                let need = layout.scale * dpi
                    > overview.0.max(overview.1) as f32 / dims.0.max(dims.1) as f32
                    && dims != overview;
                let desired = if need {
                    layout.visible(bounds, dims)
                } else {
                    None
                };
                if let Some((crop, tile)) = detail
                    && desired.is_some()
                {
                    let dest = layout.crop(crop);
                    failed |= w
                        .paint_image(dest, dest, Default::default(), tile, 0, false)
                        .is_err();
                }
                if let Some(change) = marker {
                    difference::paint(w, &layout, change);
                }
                if failed || desired != requested {
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |gallery, cx| {
                            if failed {
                                if gallery
                                    .comparison
                                    .as_ref()
                                    .and_then(|p| p.photos.as_ref())
                                    .is_some_and(|v| v[side].image.id == id)
                                {
                                    gallery.compare_error("原图显示失败", cx);
                                }
                            } else {
                                gallery.compare_detail(side, id, desired, cx);
                            }
                        });
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        div().flex_1().min_w_0().h_full().flex().child(
            div()
                .id(("compare-area", side))
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .rounded_md()
                .bg(rgb(0xeaf0f6))
                .cursor(if pair.drag.is_some() {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                    let delta = f32::from(e.delta.pixel_delta(px(36.)).y);
                    if let Some(p) = &mut this.comparison
                        && delta != 0.
                    {
                        p.view.step(delta.signum() as i32);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        if let Some(p) = &mut this.comparison
                            && let Some(photos) = &p.photos
                        {
                            p.mouse = p.overlay;
                            p.drag = Some((e.position, photos[side].metrics.get()));
                            w.focus(&this.focus, cx);
                            cx.notify();
                        }
                    }),
                )
                .child(canvas),
        )
    }

    fn compare_label(&self, i: usize, cx: &Context<Self>) -> Div {
        let pair = self.comparison.as_ref().unwrap();
        let doc = &pair.docs[i];
        let idx = pair.versions[i];
        let rev = doc.version_at(idx).unwrap_or_default();
        let name = ["A", "B"][i];
        let label = match pair.photos.as_ref() {
            Some(photos) => {
                let (w, h) = photos[i].size();
                let status = if photos[i].reading.is_some() {
                    "  ·  …"
                } else {
                    ""
                };
                format!("{name}   v{rev}  ·  {w} × {h}{status}")
            }
            None => format!("{name}   v{rev}"),
        };
        let change = |key: &'static str, text: &'static str, hint: &'static str, step: isize| {
            let enabled = pair.opening.is_none()
                && idx
                    .checked_add_signed(step)
                    .is_some_and(|n| n < doc.version_count());
            action_button((key, i), text.into(), false, enabled)
                .aria_label(format!("{name} · {}", tr(hint)))
                .px(px(8.))
                .h(px(26.))
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| this.compare_version(i, step, cx)))
                })
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .flex_wrap()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(pair.overlay && pair.shown() == i, |d| {
                                d.text_color(rgb(0x155fb0))
                            })
                            .child(label),
                    )
                    .child(note(doc.date.clone()).text_size(px(11.))),
            )
            .when(doc.version_count() > 1, |d| {
                d.child(change("compare-prev", "‹", "上一版本", -1))
                    .child(change("compare-next", "›", "下一版本", 1))
            })
    }

    pub(in crate::home::shots) fn compare_panel(&self, cx: &Context<Self>) -> Div {
        let pair = self.comparison.as_ref().unwrap();
        let zoom = |id: &'static str, name: &'static str, step: i32| {
            let enabled = pair.photos.is_some()
                && match step {
                    -1 | 0 => pair.view.zoom > 1.,
                    _ => pair.view.zoom < 256.,
                };
            action_button(id, tr(name).into(), false, enabled)
                .h(px(28.))
                .px(px(8.))
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = &mut this.comparison {
                            p.view.step(step);
                            cx.notify();
                        }
                    }))
                })
        };
        let controls = div()
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                action_button("compare-back", tr("返回").into(), false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.release_comparison(cx);
                        cx.notify();
                    }),
                ),
            )
            .child(div().flex_1().min_w_0().child(tr("双图对比")))
            .when(pair.same_size(), |d| {
                d.child(self.difference_button(cx)).child(
                    action_button(
                        "compare-flip",
                        tr(if pair.overlay {
                            "并排对比"
                        } else {
                            "按住切换"
                        })
                        .into(),
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Some(p) = &mut this.comparison {
                            p.overlay = !p.overlay && p.same_size();
                            p.reset_input();
                            w.focus(&this.focus, cx);
                            cx.notify();
                        }
                    })),
                )
            })
            .child(zoom("compare-down", "−", -1))
            .child(note(format!("{:.2}×", pair.view.zoom)))
            .child(zoom("compare-up", "+", 1))
            .child(zoom("compare-fit", "适应窗口", 0));
        let mut panes = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .gap_2()
            .items_center();
        if pair.photos.is_none() {
            panes = panes.justify_center().child(note("正在读取…"));
        } else if pair.overlay {
            panes = panes.child(self.compare_canvas(pair.shown(), cx));
        } else {
            panes = panes
                .child(self.compare_canvas(0, cx))
                .child(self.compare_canvas(1, cx));
        }
        let hint = if pair.overlay {
            tr_format!(
                "当前为 {}，按住空格或画面看 B，松开看 A。",
                "Showing {}. Hold Space or the image for B. Release for A.",
                "目前為 {}，按住空白鍵或畫面看 B，放開看 A。",
                ["A", "B"][pair.shown()]
            )
        } else {
            tr("滚轮同步缩放，拖动同步平移。可分别切换版本。").to_owned()
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .capture_key_up(cx.listener(|this, e: &gpui::KeyUpEvent, _, cx| {
                if let Some(p) = &mut this.comparison
                    && e.keystroke.key == "space"
                    && p.space
                {
                    p.space = false;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if let Some(p) = &mut this.comparison
                    && let Some((origin, metrics)) = p.drag
                {
                    if e.dragging() {
                        p.view.pan(e.position - origin, metrics);
                        p.drag = Some((e.position, metrics));
                    } else {
                        p.drag = None;
                        p.mouse = false;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.compare_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.compare_up(cx)),
            )
            .child(controls)
            .children(self.difference_status(cx))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_none()
                    .child(self.compare_label(0, cx))
                    .child(self.compare_label(1, cx)),
            )
            .child(panes)
            .child(note(hint))
    }

    fn compare_up(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.comparison
            && p.drag.take().is_some()
        {
            p.mouse = false;
            cx.notify();
        }
    }
}
