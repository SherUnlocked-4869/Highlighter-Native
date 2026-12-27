use super::*;
use gpui::{CursorStyle, MouseDownEvent, ScrollEvent, Stateful};
use platform_win::locale::tr_error;

fn action(id: &'static str, label: &'static str, primary: bool, enabled: bool) -> Stateful<Div> {
    home::action_button(id, tr(label).into(), primary, enabled)
        .h(px(28.))
        .px(px(8.))
        .flex_none()
}

fn strip(p: Palette) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .px(px(10.))
        .gap(px(6.))
        .h(px(42.))
        .border_b_1()
        .border_color(p.line)
        .bg(p.surface)
}

impl Translation {
    fn title(&self, p: Palette, maximized: bool, cx: &Context<Self>) -> Div {
        use crate::panel_chrome::{Caption, caption};
        let model = self
            .destination
            .as_ref()
            .map(|d| format!("{} · {}", d.name, d.model))
            .unwrap_or_default();
        let pin = if self.pinned {
            "取消置顶"
        } else {
            "置顶"
        };
        strip(p)
            .h(px(40.))
            .child(
                window_frame::title_region()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr("图片翻译")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(model),
                    ),
            )
            .child(
                action("pin", pin, self.pinned, true).on_click(cx.listener(|this, _, w, cx| {
                    let Some(hwnd) = home::handle(w) else { return };
                    let order = if this.pinned {
                        HWND_NOTOPMOST
                    } else {
                        HWND_TOPMOST
                    };
                    if unsafe {
                        SetWindowPos(
                            hwnd,
                            order,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        )
                    } != 0
                    {
                        this.pinned = !this.pinned;
                        cx.notify();
                    }
                })),
            )
            .child(
                caption("minimize", Caption::Minimize).tab_index(0)
                    .on_click(cx.listener(|_, _, w, _| w.minimize_window())),
            )
            .child(
                caption("maximize", if maximized { Caption::Restore } else { Caption::Maximize })
                    .tab_index(0)
                    .on_click(cx.listener(|_, _, w, _| {
                        if let Some(hwnd) = home::handle(w) {
                            unsafe {
                                let cmd = if IsZoomed(hwnd) != 0 {
                                    SC_RESTORE
                                } else {
                                    SC_MAXIMIZE
                                };
                                PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
                            }
                        }
                    })),
            )
            .child(
                caption("close", Caption::Close).tab_index(0)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.stop(cx);
                        w.remove_window();
                    })),
            )
    }

    fn image(&self, p: Palette, cx: &Context<Self>) -> Div {
        let [width, height] = self.source.size;
        let preview = self.source.preview.clone();
        let viewport = self.port.clone();
        let weak = cx.weak_entity();
        let painted = self.painted;
        let canvas = gpui::canvas(
            |_, _, _| (),
            move |area, _, w, cx| {
                if area.size.width <= px(0.) || area.size.height <= px(0.) {
                    return;
                }
                let mut port = viewport.borrow_mut();
                let old = (port.area.size, port.dpi);
                port.resize(area, w.scale_factor());
                let dest = port.rect([0., 0., width as f32, height as f32]);
                let ok = w
                    .paint_image(dest, dest, Default::default(), preview, 0, false)
                    .is_ok();
                if painted != Some(ok) || old != (port.area.size, port.dpi) {
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.painted = Some(ok);
                            this.open(cx);
                            if !ok && matches!(this.opening, Opening::Open) {
                                this.report("原图显示失败", true, cx);
                            }
                            cx.notify();
                        });
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let zoom = self.port.borrow().percent();
        let mut bar = strip(p).child(
            div()
                .min_w_0()
                .flex_1()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(format!("{width} × {height} · {zoom}")),
        );
        for (id, label, name, mode) in [
            ("out", "−", "缩小", Zoom::Step(-1)),
            ("in", "+", "放大", Zoom::Step(1)),
            ("original", "100%", "100%", Zoom::Set(100)),
            ("fit", "适应", "适应", Zoom::Set(-1)),
        ] {
            bar = bar.child(
                action(id, label, false, true)
                    .aria_label(tr(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.port.borrow_mut().magnify(mode, None);
                        cx.notify();
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.background)
            .child(bar)
            .child(
                div()
                    .id("image-viewport")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor(if self.pan.is_some() {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::OpenHand
                    })
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        let delta = f32::from(e.delta.pixel_delta(px(36.)).y);
                        if delta != 0. {
                            let mut port = this.port.borrow_mut();
                            let anchor = port.local(e.position);
                            port.magnify(Zoom::Step(delta.signum() as i32), Some(anchor));
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            let port = this.port.borrow();
                            this.pan = Some((port.local(e.position), port.origin));
                            cx.notify();
                        }),
                    )
                    .child(canvas),
            )
    }

    fn drag(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !e.dragging() {
            if self.pan.take().is_some() | self.split_drag.take().is_some() {
                cx.notify();
            }
        } else if let Some(drag) = self.split_drag {
            if let Some(split) = layout::panes(w, self.split).moved(drag, e.position) {
                self.split = split;
                cx.notify();
            }
        } else if let Some((start, origin)) = self.pan {
            let mut port = self.port.borrow_mut();
            let cursor = port.local(e.position);
            let scale = port.scale();
            if port.pan(std::array::from_fn(|i| {
                origin[i] - (cursor[i] - start[i]) / scale
            })) {
                cx.notify();
            }
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pan = None;
        self.split_drag = None;
        cx.notify();
    }

    fn confirmation(&self, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let mut info = div()
            .id("confirm-image")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(14.))
            .text_size(px(14.))
            .line_height(px(23.));
        if let Some(dest) = &self.destination {
            info = info
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr("发送预览中的图片？")),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .text_color(p.muted)
                        .child(tr("图片会发送到以下模型，可能产生费用。请先检查隐私遮挡。")),
                )
                .child(
                    div()
                        .my(px(10.))
                        .rounded(p.radius)
                        .p(px(10.))
                        .bg(p.soft)
                        .text_color(p.on_soft)
                        .child(div().child(format!("{} · {}", dest.name, dest.model)))
                        .child(div().text_size(px(12.)).child(dest.translation_url())),
                )
                .when(self.source.size != self.source.original, |d| {
                    d.child(
                        div()
                            .mb(px(6.))
                            .text_color(p.muted)
                            .child(tr("图片已等比缩小，请检查小字是否清晰。")),
                    )
                })
                .child(
                    div()
                        .id("remember")
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .cursor_pointer()
                        .role(Role::CheckBox)
                        .aria_toggled(if self.remember {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                        .tab_index(0)
                        .aria_label(tr("此模型下次直接翻译"))
                        .child(
                            div()
                                .size(px(17.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .border_color(p.outline)
                                .rounded(px(4.))
                                .when(self.remember, |v| {
                                    v.bg(p.primary).text_color(p.on_primary).child("✓")
                                }),
                        )
                        .child(tr("此模型下次直接翻译"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.remember = !this.remember;
                            cx.notify();
                        })),
                );
        } else {
            info = info.child(
                div()
                    .text_color(p.muted)
                    .child(tr("在「模型与翻译 → 功能模型」保存设置后，点击重新检查。")),
            );
        }
        info
    }

    fn result(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let mut head = strip(p).child(div().flex_1().min_w_0().text_ellipsis().child(tr("译文")));
        if self.remember && !self.confirm {
            head = head.child(action("revoke", "恢复确认", false, !busy).when(!busy, |v| {
                v.on_click(cx.listener(|this, _, _, cx| match api::forget() {
                    Ok(()) => {
                        this.remember = false;
                        this.remembered_target = None;
                        this.report("下次发送前将再次确认", false, cx);
                    }
                    Err(e) => this.report(e, true, cx),
                }))
            }));
        }
        for (label, name, delta) in [("A−", "减小译文字号", -1), ("A+", "增大译文字号", 1)]
        {
            head = head.child(
                action(label, label, false, true)
                    .aria_label(tr(name))
                    .w(px(29.))
                    .px_0()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reader
                            .update(cx, |reader, cx| reader.resize_text(delta, cx));
                    })),
            );
        }
        head = head.child(self.picker.setting(
            "image-target",
            "翻译目标语言",
            ai::TARGET,
            self.language,
            95.,
            !busy,
            cx,
            |this, index, _, cx| {
                this.language = index;
                if !this.output.visible().is_empty() {
                    this.report("点击重新翻译以应用目标语言", false, cx);
                }
                cx.notify();
            },
        ));
        let mut pane = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .child(head);
        if self.confirm {
            pane = pane.child(self.confirmation(p, cx));
        } else {
            pane = pane.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.reader.clone()),
            );
        }
        let mut actions = div().flex().items_center().flex_wrap().gap(px(6.));
        if busy {
            let enabled = !self.busy.as_ref().unwrap().load(Ordering::Acquire);
            actions = actions.child(
                action("stop", "停止翻译", false, enabled).when(enabled, |v| {
                    v.on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                }),
            );
        } else {
            actions = actions.child(
                action("ocr", "OCR 翻译", false, true)
                    .on_click(cx.listener(|this, _, w, cx| this.ocr(w, cx))),
            );
        }
        actions = actions.child(div().flex_1());
        if !self.output.visible().is_empty() {
            actions = actions.child(
                action("copy", "复制译文", false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            );
        }
        if !busy {
            let label = if self.destination.is_none() {
                "重新检查"
            } else if self.confirm {
                "确认翻译"
            } else {
                "重新翻译"
            };
            let enabled = self.painted == Some(true) && matches!(self.opening, Opening::Open);
            actions = actions.child(
                action("translate", label, true, enabled).when(enabled, |v| {
                    v.on_click(cx.listener(|this, _, _, cx| this.start(cx)))
                }),
            );
        }
        let mut status = tr_error(&self.status);
        if self.output.showing_previous && (self.error || busy || self.status == "已停止生成")
        {
            status.push_str(tr(" · 保留上次译文"));
        } else if !busy && !self.output.text.is_empty() {
            status.push_str(tr(" · 译文不完整"));
        }
        pane.child(
            div()
                .flex_none()
                .px(px(12.))
                .py(px(10.))
                .border_t_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .mb(px(6.))
                        .text_color(if self.error { p.danger } else { p.muted })
                        .child(status),
                )
                .child(actions),
        )
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_open() {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => {
                if self.busy.is_some() {
                    self.stop(cx);
                } else {
                    w.remove_window();
                }
            }
            "tab" if e.keystroke.modifiers.shift => w.focus_prev(cx),
            "tab" => w.focus_next(cx),
            _ if !self.confirm && self.reader.update(cx, |reader, cx| reader.key(e, cx)) => (),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Translation {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(w);
        let layout = layout::panes(w, self.split);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .track_focus(&self.focus)
            .font_family("Segoe UI Variable Text")
            .text_size(px(14.))
            .text_color(p.text)
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .child(self.title(p, w.is_maximized(), cx))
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
                            .child(self.image(p, cx)),
                    )
                    .child(
                        layout.divider(self.split_drag.is_some(), p, cx, |this, drag| {
                            this.split_drag = drag;
                            if drag.is_none() {
                                this.split = 0.5;
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_hidden()
                            .child(self.result(p, cx)),
                    ),
            )
    }
}
