use super::*;
use gpui::{Animation, AnimationExt as _, Div, MouseButton, Stateful};
use text::Part;

struct Hint(&'static str);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded_md()
            .shadow_sm()
            .bg(rgb(0x263440))
            .text_size(px(12.))
            .text_color(rgb(0xffffff))
            .child(tr(self.0))
    }
}

pub(super) struct Buttons {
    pin: FocusHandle,
    send: FocusHandle,
    quote: FocusHandle,
    retry: FocusHandle,
    copy: FocusHandle,
}

impl Buttons {
    pub(super) fn new(cx: &mut Context<Answer>) -> Self {
        let stop = |index| cx.focus_handle().tab_index(index).tab_stop(true);
        // The question field occupies tab index 2.
        Self {
            pin: stop(1),
            send: stop(3),
            quote: stop(4),
            retry: stop(5),
            copy: stop(6),
        }
    }
}

fn button(
    p: Palette,
    id: &'static str,
    hint: &'static str,
    enabled: bool,
    focus: &FocusHandle,
    cx: &Context<Answer>,
    perform: fn(&mut Answer, &mut Window, &mut Context<Answer>),
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(hint))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(p.radius)
        .border_1()
        .border_color(p.line)
        .text_color(p.muted)
        .text_size(px(11.))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
        .when(enabled, |el| {
            el.cursor_pointer()
                .track_focus(focus)
                .focus_visible(move |s| s.border_color(p.accent))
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
                .hover(move |s| s.bg(p.surface).text_color(p.text))
        })
        .when(!enabled, |el| el.opacity(0.5))
}

impl Answer {
    fn header(&self, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let translate = self.tool == Tool::Translate;
        let label = self.display_label().to_owned();
        let pin_label = if self.pinned {
            "取消置顶"
        } else {
            "置顶"
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .py(px(13.))
            .border_b_1()
            .border_color(p.line)
            .bg(p.panel)
            .child(
                div()
                    .font_family("Segoe Fluent Icons")
                    .w(px(20.))
                    .text_size(px(18.))
                    .text_color(p.accent)
                    .child(if translate {
                        "\u{e774}"
                    } else if self.tool.slot().is_some() {
                        "\u{e734}"
                    } else {
                        "\u{ea80}"
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .min_w_0()
                    .text_ellipsis()
                    .child(label.clone()),
            )
            .child(
                div()
                    .max_w(gpui::relative(0.46))
                    .text_ellipsis()
                    .px(px(10.))
                    .py(px(3.))
                    .text_size(px(11.))
                    .rounded_full()
                    .border_1()
                    .border_color(p.outline)
                    .text_color(p.accent)
                    .bg(p.soft)
                    .child(label),
            )
            .child(div().flex_1())
            .child(
                button(p, "pin", pin_label, true, &self.buttons.pin, cx, Self::pin)
                    .size(px(27.))
                    .border_color(p.panel)
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(15.))
                    .when(self.pinned, |el| {
                        el.bg(p.soft).border_color(p.outline).text_color(p.accent)
                    })
                    .child(if self.pinned { "\u{e77a}" } else { "\u{e718}" }),
            )
    }

    fn content(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let mut content = div()
            .id("conversation")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .py(px(16.))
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
                    .bg(p.surface)
                    .py(px(12.))
                    .border_1()
                    .border_color(p.line)
                    .mb(px(18.))
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("source")
                                    .px(px(14.))
                                    .max_h(px(93.6))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.source_scroll)
                                    .text_size(px(13.))
                                    .line_height(px(23.4))
                                    .text_color(p.muted)
                                    .child(self.body(Part::Source, cx)),
                            )
                            .child(scroll::bar(&self.source_scroll, p.muted, cx)),
                    ),
            );
        for (i, turn) in self.turns.iter().enumerate() {
            if turn.question.is_some() {
                content = content.child(
                    div().w_full().flex().justify_end().mb(px(18.)).child(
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
                .line_height(px(23.8))
                .mb(px(if i + 1 == self.turns.len() { 4. } else { 18. }));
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
                    .child(div().font_family("Segoe Fluent Icons").child("\u{ea80}"))
                    .child(div().flex_1().child(tr("思考过程")))
                    .child(
                        div()
                            .text_size(px(11.))
                            .child(if expanded { "▾" } else { "▸" }),
                    )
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
                        .mb(px(16.))
                        .bg(p.surface)
                        .rounded(p.radius)
                        .overflow_hidden()
                        .border_1()
                        .border_color(p.line)
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(header)
                        .child(
                            div()
                                .relative()
                                .child(body)
                                .when(!expanded, |v| v.child(scroll::bar(&turn.preview, p.muted, cx))),
                        ),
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
                Status::Failed(reason) => Some((tr(reason).to_owned(), p.danger)),
                Status::Stopped(reason) => Some((tr(reason).to_owned(), p.muted)),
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
            if matches!(turn.status, Status::Streaming)
                && turn.raw.is_empty()
                && !turn.detail.has_content()
                && i == 0
            {
                let label = if self.tool == Tool::Translate {
                    tr("正在翻译...")
                } else {
                    tr("正在思考...")
                };
                reply = reply.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(20.))
                        .text_size(px(13.))
                        .text_color(p.muted)
                        .when(w.is_window_active(), |el| {
                            el.child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(p.primary)
                                    .with_animation(
                                        "requesting",
                                        Animation::new(Duration::from_millis(800))
                                            .repeat()
                                            .with_easing(gpui::pulsating_between(0.25, 1.)),
                                        |ring, amount| ring.opacity(amount),
                                    ),
                            )
                        })
                        .child(label),
                );
            }
            content = content.child(reply);
        }
        content
    }

    fn composer(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let busy = self.busy();
        let reason = if busy { None } else { self.unavailable() };
        let can_type = !busy && reason.is_none();
        let can_quote = can_type && self.selected_answer().is_some();
        let can_retry = !busy && self.turns.len() > 1 && self.route.disabled.is_none();
        let can_copy = self.turns.iter().any(|turn| !turn.raw.is_empty());
        let hint = self.notice.as_deref().or(reason.as_deref()).map(|s| tr(s).to_owned());
        let mut edit = div()
            .flex_1()
            .min_w_0()
            .relative()
            .px(px(10.))
            .border_1()
            .rounded(p.radius)
            .border_color(if self.input.focus_handle(cx).is_focused(w) {
                p.outline
            } else {
                p.line
            })
            .bg(p.surface)
            .overflow_hidden();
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
        let send = button(
            p,
            "send",
            if busy { "停止生成" } else { "发送" },
            busy || can_type,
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
        .size(px(34.))
        .rounded_full()
        .bg(if busy { p.surface } else { p.soft })
        .border_color(p.outline)
        .text_color(if busy { p.text } else { p.accent })
        .when(busy, |el| {
            el.child(div().size(px(10.)).rounded_sm().bg(p.text))
        })
        .when(!busy, |el| {
            el.child(div().text_size(px(13.)).ml(px(2.)).child("▶"))
        });
        let commands = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mt(px(6.))
            .when_some(hint, |el, text| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(if self.notice.is_some() { p.danger } else { p.muted })
                        .child(text),
                )
            })
            .child(
                button(
                    p,
                    "quote",
                    "引用回答里选中的片段",
                    can_quote,
                    &self.buttons.quote,
                    cx,
                    Self::quote,
                )
                .px(px(10.))
                .py(px(3.))
                .child(tr("引用选中"))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default()),
            )
            .child(
                button(
                    p,
                    "retry",
                    "重新生成最近一轮追问",
                    can_retry,
                    &self.buttons.retry,
                    cx,
                    Self::retry,
                )
                .px(px(10.))
                .py(px(3.))
                .child(tr("重新生成")),
            )
            .child(
                button(
                    p,
                    "copy",
                    "复制整段对话",
                    can_copy,
                    &self.buttons.copy,
                    cx,
                    Self::copy,
                )
                .px(px(10.))
                .py(px(3.))
                .child(tr(self.copy_label)),
            );
        div()
            .flex_none()
            .w_full()
            .border_t_1()
            .border_color(p.line)
            .px(px(12.))
            .pt(px(10.))
            .pb(px(8.))
            .bg(p.panel)
            .child(div().flex().items_end().gap(px(8.)).child(edit).child(send))
            .child(commands)
    }
}

impl Render for Answer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flow.update(w);
        self.prepare_drag(w, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.palette.background)
            .text_color(self.palette.text)
            .text_size(px(14.))
            .font_family("Microsoft YaHei UI")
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
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.content(w, cx))
                    .child(scroll::bar(&self.scroll, self.palette.muted, cx)),
            )
            .child(self.composer(w, cx))
    }
}
