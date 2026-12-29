use super::*;
use crate::panel_chrome::Hint;
use gpui::{Div, MouseButton, Stateful};
use text::Part;

pub(super) struct Buttons {
    pin: FocusHandle,
    close: FocusHandle,
    pub(super) send: FocusHandle,
    quote: FocusHandle,
    retry: FocusHandle,
    copy: FocusHandle,
}

impl Buttons {
    pub(super) fn new(cx: &mut Context<Answer>) -> Self {
        let stop = |index| cx.focus_handle().tab_index(index).tab_stop(true);
        // The question field occupies tab index 3.
        Self {
            pin: stop(1),
            close: stop(2),
            send: stop(4),
            quote: stop(5),
            retry: stop(6),
            copy: stop(7),
        }
    }
}

impl Answer {
    fn action(
        &self,
        button: Stateful<Div>,
        hint: &'static str,
        enabled: bool,
        focus: &FocusHandle,
        cx: &Context<Self>,
        perform: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Stateful<Div> {
        let ring = self.palette.accent;
        button
            .aria_label(tr(hint))
            .border_1()
            .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
            .when(enabled, |el| {
                el.track_focus(focus)
                    .focus_visible(move |s| s.border_color(ring))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                            && !event.keystroke.modifiers.modified()
                        {
                            if !event.is_held {
                                perform(this, w, cx);
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| perform(this, w, cx)))
            })
            .when(!enabled, |el| el.tab_stop(false).opacity(0.55).cursor_default())
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let pin_label = if self.pinned {
            "取消置顶"
        } else {
            "置顶"
        };
        let pin = self.action(
            panel_chrome::button(p, "pin", pin_label, false),
            pin_label,
            true,
            &self.buttons.pin,
            cx,
            Self::pin,
        );
        let close = self.action(
            panel_chrome::close("close"),
            "关闭",
            true,
            &self.buttons.close,
            cx,
            |_, w, _| w.remove_window(),
        );
        let top = panel_chrome::title(p, tr("划词结果"), self.display_label().to_owned())
            .child(
                panel_chrome::quiet(p, pin)
                    .occlude()
                    .flex_none()
                    .aria_toggled(if self.pinned {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(self.pinned, |el| {
                        el.bg(p.soft).border_color(p.outline).text_color(p.on_soft)
                    }),
            )
            .child(close);

        let last = self.turns.last();
        let (phase, color) = if self.clipboard.is_some() {
            ("核对剪贴板原文，尚未发送", p.accent)
        } else if self.busy() {
            let phase = if self.pending.is_some() {
                "正在思考..."
            } else if self.turns.len() == 1 && self.tool == Tool::Translate {
                "正在翻译..."
            } else if last.is_some_and(|turn| !turn.raw.is_empty()) {
                "正在生成…"
            } else {
                "正在思考..."
            };
            (phase, p.accent)
        } else {
            match last.map(|turn| &turn.status) {
                Some(Status::Done) => ("已完成", p.positive),
                Some(Status::Stopped(_)) => ("已停止生成", p.muted),
                _ => ("生成失败", p.danger),
            }
        };
        let mut status = tr(phase).to_owned();
        let limit = self.route.limit;
        if self.route.disabled.is_none()
            && limit > 0
            && self
                .turns
                .first()
                .is_some_and(|turn| matches!(turn.status, Status::Done))
        {
            let count = self.turns.len().saturating_sub(1);
            status.push_str(&tr_format!(
                " · 追问 {count} / {limit}",
                " · Follow-ups {count} / {limit}",
                " · 追問 {count} / {limit}"
            ));
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(top)
            .child(panel_chrome::status(p, "answer-status", color, status))
    }

    fn content(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let spacing = px(if p.compact { 8. } else { 12. });
        let mut content = div()
            .id("conversation")
            .debug_selector(|| "answer-conversation".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .py(spacing)
            .pl(px(16.))
            .pr(px(16.) + w.viewport_size().width - self.flow.width)
            .on_scroll(cx.listener(|this, _, _, _| this.follow_stream = false))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.selection = None;
                    w.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .rounded(p.radius)
                    .bg(p.panel)
                    .py(spacing)
                    .border_1()
                    .border_color(p.line)
                    .mb(spacing)
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("source")
                                    .px(px(14.))
                                    .max_h(if self.clipboard.is_some() {
                                        (w.viewport_size().height - px(240.)).max(px(108.))
                                    } else {
                                        px(84.)
                                    })
                                    .overflow_y_scroll()
                                    .track_scroll(&self.source_scroll)
                                    .text_size(px(13.))
                                    .line_height(px(21.))
                                    .text_color(p.muted)
                                    .child(self.body(Part::Source, cx)),
                            )
                            .child(scroll::bar(&self.source_scroll, p.muted, cx)),
                    ),
            );
        if self.clipboard.is_some() {
            return content.child(
                div().w_full().text_size(px(12.)).text_color(p.muted)
                    .child(tr("将上方文字发给以下模型，服务可能计费"))
                    .child(div().mt(px(4.)).text_color(p.text).child(self.route.destination_label()))
            );
        }
        for (i, turn) in self.turns.iter().enumerate() {
            if turn.question.is_some() {
                content = content.child(
                    div().w_full().flex().justify_end().mb(spacing).child(
                        div()
                            .max_w(gpui::relative(0.86))
                            .rounded(p.radius)
                            .bg(p.soft)
                            .border_1()
                            .border_color(p.outline)
                            .px(px(12.))
                            .py(px(10.))
                            .text_size(px(13.))
                            .line_height(px(20.8))
                            .child(self.body(Part::Question(i), cx)),
                    ),
                );
            }
            let mut reply = div()
                .w_full()
                .line_height(px(21.))
                .mb(if i + 1 == self.turns.len() {
                    px(4.)
                } else {
                    spacing
                });
            if turn.omitted > 0 {
                reply = reply.child(
                    div()
                        .mb(px(6.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(tr_format!(
                            "已省略更早的 {} 轮对话以控制上下文长度",
                            "Earlier turns omitted to fit the context window · {}",
                            "已略過較早的 {} 輪對話以控制上下文長度",
                            turn.omitted
                        )),
                );
            }
            if turn.detail.has_content() {
                let expanded = turn.expanded;
                let header = div()
                    .id(("detail", i))
                    .role(Role::Button)
                    .aria_expanded(expanded)
                    .tab_index(0)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(p.accent))
                    .aria_label(if expanded {
                        tr("收起思考过程")
                    } else {
                        tr("展开思考过程")
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .py(px(10.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(home::fluent("\u{ea80}", 14.))
                    .child(div().flex_1().child(tr("思考过程")))
                    .child(crate::motion::chevron(expanded, p.muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(turn) = this.turns.get_mut(i) {
                            turn.expanded = !turn.expanded;
                            if !turn.expanded {
                                turn.preview.scroll_to_bottom();
                            }
                            cx.notify();
                        }
                    }));
                let body = div()
                    .id(("detail-text", i))
                    .px(px(14.))
                    .pb(px(if expanded { 14. } else { 10. }))
                    .line_height(px(if expanded { 20.4 } else { 18. }))
                    .when(!expanded, |d| {
                        d.max_h(px(60.))
                            .overflow_y_scroll()
                            .track_scroll(&turn.preview)
                    })
                    .child(self.body(Part::Detail(i), cx));
                reply = reply.child(
                    div()
                        .mb(spacing)
                        .bg(p.panel)
                        .rounded(p.radius)
                        .overflow_hidden()
                        .border_1()
                        .border_color(p.line)
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(header)
                        .child(div().relative().child(body).when(!expanded, |v| {
                            v.child(scroll::bar(&turn.preview, p.muted, cx))
                        })),
                );
            }
            if turn.answer.has_content() {
                reply = reply.child(
                    div()
                        .id(("markdown", i))
                        .w_full()
                        .min_w_0()
                        .child(self.body(Part::Result(i), cx)),
                );
            }
            let note = match &turn.status {
                Status::Failed(reason) => Some((platform_win::locale::tr_error(reason), p.danger)),
                Status::Stopped(reason) => Some((platform_win::locale::tr_error(reason), p.muted)),
                _ => None,
            };
            if let Some((note, hue)) = note {
                reply = reply.child(
                    div()
                        .mt(px(6.))
                        .text_size(px(12.))
                        .text_color(hue)
                        .child(note),
                );
            }
            content = content.child(reply);
        }
        content
    }

    fn composer(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.palette;
        if self.clipboard.is_some() {
            let (footer, _) = panel_chrome::footer(p, w);
            let confirm = self.action(
                panel_chrome::button(p, "confirm-explanation", "确认发送", true).min_w(px(80.)),
                "确认发送", self.notice.is_none(), &self.buttons.send, cx, Self::confirm_clipboard,
            );
            let cancel = self.action(
                panel_chrome::button(p, "cancel-explanation", "取消", false).min_w(px(64.)),
                "取消", true, &self.buttons.retry, cx, |_, w, _| w.remove_window(),
            );
            return div().flex_none().flex().flex_col()
                .when_some(self.notice.as_ref(), |d, message| d.child(
                    div().mx(px(14.)).mb(px(8.)).text_color(p.danger).child(message.clone())))
                .child(footer.justify_end().child(cancel).child(confirm));
        }
        let busy = self.busy();
        let reason = if busy { None } else { self.unavailable() };
        let can_type = !busy && reason.is_none();
        let field = self.input.read(cx);
        let can_send = can_type && !field.composing() && !field.query().trim().is_empty();
        let can_quote = can_type && self.selected_answer().is_some();
        let can_retry = !busy && self.turns.len() > 1 && self.route.disabled.is_none();
        let can_copy = self.turns.iter().any(|turn| !turn.raw.is_empty());
        let hint = self.notice.as_deref().or(reason.as_deref());
        let mut edit =
            panel_chrome::field(p, can_type && self.input.focus_handle(cx).is_focused(w))
                .debug_selector(|| "answer-editor".into())
                .flex_1()
                .min_w_0()
                .relative()
                .pr(px(11.));
        if can_type {
            edit = edit.child(self.input.clone()).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.selection = None;
                    w.focus(&this.input.focus_handle(cx), cx);
                    cx.notify();
                }),
            );
        } else {
            edit = edit.opacity(0.6).child(input::draft(self.input.clone()));
        }
        let send_label = if busy { "停止生成" } else { "发送" };
        let send = self
            .action(
                panel_chrome::button(p, "send", send_label, !busy),
                if can_type && !can_send { "输入追问后即可发送" } else { send_label },
                busy || can_send,
                &self.buttons.send,
                cx,
                |this, w, cx| {
                    if this.busy() {
                        this.stop("已停止生成", w, cx);
                    } else {
                        this.submit(w, cx);
                    }
                },
            )
            .h(panel_chrome::FIELD_HEIGHT)
            .min_w(px(64.))
            .flex_none()
            .when(busy, |el| el.text_color(p.danger));

        let (footer, padding) = panel_chrome::footer(p, w);
        let commands = footer
            .child(
                self.action(
                    panel_chrome::button(p, "quote", "引用选中", false),
                    "引用回答里选中的片段",
                    can_quote,
                    &self.buttons.quote,
                    cx,
                    Self::quote,
                )
                .px(padding)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default()),
            )
            .child(
                self.action(
                    panel_chrome::button(p, "retry", "重新生成", false),
                    "重新生成最近一轮追问",
                    can_retry,
                    &self.buttons.retry,
                    cx,
                    Self::retry,
                )
                .px(padding),
            )
            .child(div().flex_1())
            .child(
                self.action(
                    panel_chrome::button(p, "copy", self.copy_label, true),
                    "复制整段对话",
                    can_copy,
                    &self.buttons.copy,
                    cx,
                    Self::copy,
                )
                .px(padding),
            );
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(7.))
                    .mx(px(14.))
                    .my(px(8.))
                    .child(edit)
                    .child(send),
            )
            .when_some(hint, |el, text| {
                el.child(
                    div()
                        .mx(px(14.))
                        .mb(px(8.))
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(if self.notice.is_some() {
                            p.danger
                        } else {
                            p.muted
                        })
                        .child(tr(text).to_owned()),
                )
            })
            .child(commands)
    }
}

impl Render for Answer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.palette = Palette::current(w);
        self.flow.update(w);
        self.prepare_drag(w, cx);
        div()
            .id("selection-result")
            .font_family("Segoe UI Variable Text")
            .role(Role::Application)
            .aria_label(tr("划词结果"))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.palette.background)
            .text_color(self.palette.text)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, w, cx| {
                if event.dragging() && w.is_window_active() {
                    this.drag_to(event.position, false, cx);
                } else {
                    this.stop_drag();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                    this.drag_to(event.position, true, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                    this.drag_to(event.position, true, cx)
                }),
            )
            .child(self.header(cx))
            .child(
                panel_chrome::body(self.palette)
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.content(w, cx))
                    .child(scroll::bar(&self.scroll, self.palette.muted, cx)),
            )
            .child(self.composer(w, cx))
    }
}
