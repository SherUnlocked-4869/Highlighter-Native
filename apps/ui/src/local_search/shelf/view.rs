use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Stateful};

pub(in crate::local_search) fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    p: Palette,
) -> Stateful<Div> {
    let label = label.into();
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .cursor_pointer()
        .flex_none()
        .h(px(26.))
        .px(px(8.))
        .rounded(general::edge(6.))
        .border_1()
        .border_color(p.line)
        .bg(p.surface)
        .text_color(p.text)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .hover(|s| s.bg(p.soft).text_color(p.on_soft))
        .active(|s| s.bg(p.pressed).text_color(p.text))
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .child(label)
}

impl Search {
    pub(in crate::local_search) fn move_basket(
        &mut self,
        e: &MouseMoveEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(start) = self.shelf.pressed else {
            return;
        };
        if !e.dragging() {
            self.shelf.pressed = None;
        } else if f32::from(e.position.x - start.x)
            .abs()
            .max(f32::from(e.position.y - start.y).abs())
            >= 4.
        {
            self.shelf.pressed = None;
            self.send_basket(true, w, cx);
        }
    }

    pub(in crate::local_search) fn release_basket(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shelf.pressed = None;
        if self.shelf.waiting_for_drag {
            self.shelf.cancel();
            self.basket_message(Err("核对期间已松开鼠标，请按住重新拖出"), cx);
        }
    }

    pub(in crate::local_search) fn shelf_bar(
        &self,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let n = self.shelf.entries.len();
        let busy = self.shelf.work.is_some();
        if (n == 0 && !busy) || self.preview.is_some() {
            return None;
        }
        let revision = self.shelf.revision();
        let p = self.palette;
        let label = platform_win::tr_format!("已选 {n}", "{n} selected", "已選 {n}");
        let help = tr("隐藏 60 秒后清空").to_owned();
        let narrow = width < px(530.);
        Some(
            div()
                .id(("shelf-bar", revision))
                .h(px(38.))
                .px(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .bg(p.soft)
                .text_color(p.on_soft)
                .text_size(px(12.))
                .when(n > 0, |d| {
                    d.child(
                        button("shelf-toggle", label, p)
                            .aria_expanded(self.shelf.open)
                            .gap(px(6.))
                            .child(icon(if self.shelf.open {
                                "\u{e70d}"
                            } else {
                                "\u{e70e}"
                            }))
                            .tooltip(move |_, cx| {
                                cx.new(|_| SearchHint(tr("隐藏 60 秒后清空").into())).into()
                            })
                            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                                if !s.basket_click(revision, e.click_count()) {
                                    return;
                                }
                                s.press = None;
                                s.shelf.set_open(!s.shelf.open);
                                w.focus(&s.input.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .when(n == 0, |d| d.child(tr("正在核对文件，请稍候")))
                        .when(n > 0 && !narrow, |d| d.child(help)),
                )
                .when(busy, |d| {
                    d.child(
                        button("shelf-cancel", tr("取消核对"), p).on_click(cx.listener(
                            move |s, e: &gpui::ClickEvent, _, cx| {
                                if !s.basket_click(revision, e.click_count()) {
                                    return;
                                }
                                s.shelf.cancel();
                                s.basket_message(Ok(tr("已取消核对，暂存保留").into()), cx);
                            },
                        )),
                    )
                })
                .when(!busy, |d| {
                    d.child(
                        button("shelf-drag", tr("按住拖出"), p)
                            .cursor_grab()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, e: &MouseDownEvent, _, _| {
                                    if !s.basket_click(revision, e.click_count) {
                                        return;
                                    }
                                    s.press = None;
                                    s.shelf.pressed = Some(e.position);
                                }),
                            ),
                    )
                    .child(
                        button("shelf-copy", tr("复制已选"), p)
                            .when(!narrow, |d| {
                                d.child(div().ml(px(6.)).text_color(p.muted).child("Ctrl+Shift+C"))
                            })
                            .tooltip(|_, cx| cx.new(|_| SearchHint("Ctrl+Shift+C".into())).into())
                            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                                if s.basket_click(revision, e.click_count()) {
                                    s.send_basket(false, w, cx);
                                }
                            })),
                    )
                }),
        )
    }

    pub(in crate::local_search) fn shelf_popup(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.shelf.open || self.preview.is_some() {
            return None;
        }
        let revision = self.shelf.revision();
        let p = self.palette;
        let invalid = self.shelf.entries.iter().any(|item| item.invalid);
        let mut list = div()
            .id("shelf-items")
            .overflow_y_scroll()
            .track_scroll(&self.shelf.scroll)
            .flex_1()
            .min_h_0()
            .px(px(8.));
        for (i, entry) in self.shelf.entries.iter().enumerate() {
            let path = entry.path.clone();
            let tip = path.clone();
            let (folder, name) = path.rsplit_once('\\').unwrap_or(("", &path));
            let label = tr("移除").to_owned();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .h(px(51.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .w(px(24.))
                            .text_color(p.muted)
                            .child((i + 1).to_string()),
                    )
                    .child(
                        div()
                            .id(("shelf-path", i))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().text_ellipsis().child(name.to_owned()))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.muted)
                                    .text_ellipsis()
                                    .child(format!("{folder}\\")),
                            )
                            .tooltip(move |_, cx| cx.new(|_| SearchHint(tip.clone())).into()),
                    )
                    .when(entry.invalid, |d| {
                        d.child(div().text_color(p.danger).child(tr("失效")))
                    })
                    .child(
                        button(("shelf-remove", i), label.clone(), p)
                            .aria_label(format!("{label} {path}"))
                            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, _, cx| {
                                if !s.basket_click(revision, e.click_count()) {
                                    return;
                                }
                                s.remove_from_basket(|entry| entry.path == path, cx);
                            })),
                    ),
            );
        }
        Some(
            div()
                .id(("shelf-popup", revision))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .overflow_hidden()
                .flex()
                .flex_col()
                .bg(p.surface)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .h(px(42.))
                        .px(px(10.))
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(p.muted)
                                .text_size(px(12.))
                                .text_ellipsis()
                                .child(tr("隐藏 60 秒后清空")),
                        )
                        .when(self.shelf.work.is_none(), |d| {
                            d.child(
                                button("shelf-names", tr("检查名称"), p).on_click(cx.listener(
                                    move |s, e: &gpui::ClickEvent, w, cx| {
                                        if s.basket_click(revision, e.click_count())
                                            && s.shelf.work.is_none()
                                            && s.shelf.open
                                        {
                                            s.open_names(&paths(&s.shelf.entries), w, cx);
                                        }
                                    },
                                )),
                            )
                        })
                        .when(invalid, |d| {
                            d.child(button("shelf-invalid", tr("移除失效项"), p).on_click(
                                cx.listener(move |s, e: &gpui::ClickEvent, _, cx| {
                                    if s.basket_click(revision, e.click_count()) {
                                        s.remove_from_basket(|e| e.invalid, cx);
                                    }
                                }),
                            ))
                        })
                        .child(button("shelf-clear", tr("清空"), p).on_click(cx.listener(
                            move |s, e: &gpui::ClickEvent, _, cx| {
                                if s.basket_click(revision, e.click_count()) {
                                    s.remove_from_basket(|_| true, cx);
                                }
                            },
                        )))
                        .child(
                            button("shelf-close", tr("关闭 (Esc)"), p).on_click(cx.listener(
                                move |s, e: &gpui::ClickEvent, w, cx| {
                                    if !s.basket_click(revision, e.click_count()) {
                                        return;
                                    }
                                    s.shelf.close_list();
                                    w.focus(&s.input.focus_handle(cx), cx);
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(list),
        )
    }
}
