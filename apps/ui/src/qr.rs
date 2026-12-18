//! Read-only result view. Only a user click can open a decoded HTTP(S) URL.
use super::*;
use crate::home::panel_color as rgb;
use gpui::{Div, HighlightStyle, KeyDownEvent, MouseButton, SharedString, StyledText};
use home::{control, note};
use platform_win::locale::tr;
use std::{io::Write, time::Duration};

pub(super) fn launch() {
    let Ok((width, height, bytes, mut ack)) = platform_win::session::split_source() else {
        return;
    };
    gpui_platform::application().run(move |cx: &mut App| {
        let Some(display) = home::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds().size;
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(
            WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    display_id,
                    size(px(640.).min(area.width), px(420.).min(area.height)),
                    cx,
                ))),
                window_min_size: Some(size(px(480.).min(area.width), px(320.).min(area.height))),
                titlebar: window_frame::custom_titlebar("Highlighter 二维码识别"),
                ..Default::default()
            },
            move |w, cx| {
                cx.new(|cx| {
                    window_frame::install(w, cx, Some("Highlighter 二维码识别"));
                    let focus = cx.focus_handle();
                    w.focus(&focus, cx);
                    let job = cx.background_executor().spawn(async move {
                        std::panic::catch_unwind(move || {
                            highlighter_host::decode_qr(width, height, &bytes)
                        })
                        .ok()
                        .flatten()
                    });
                    cx.spawn(async move |view, cx| {
                        let result = job.await;
                        let _ = view.update(cx, |this: &mut ResultView, cx| {
                            this.loading = false;
                            if let Some((text, url)) = result {
                                this.text = text.into();
                                this.link = url;
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    ResultView {
                        focus,
                        loading: true,
                        waiting: Default::default(),
                        text: SharedString::default(),
                        link: None,
                        anchor: 0,
                        caret: 0,
                        drag: false,
                        copied: None,
                        reset: None,
                    }
                })
            },
        );
        cx.spawn(async move |cx| {
            if window.await.is_ok() {
                cx.update(|cx| cx.activate(true));
                let _ = ack.write_all(&[1]);
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

struct ResultView {
    focus: FocusHandle,
    loading: bool,
    waiting: crate::motion::Waiting,
    text: SharedString,
    link: Option<String>,
    anchor: usize,
    caret: usize,
    drag: bool,
    copied: Option<&'static str>,
    reset: Option<gpui::Task<()>>,
}
impl ResultView {
    fn copy(&mut self, all: bool, cx: &mut Context<Self>) {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let text = if all {
            self.text.as_ref()
        } else {
            &self.text[self.anchor.min(self.caret)..self.anchor.max(self.caret)]
        };
        if text.is_empty() {
            return;
        }
        let previous = unsafe { GetClipboardSequenceNumber() };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
        self.copied = Some(if unsafe { GetClipboardSequenceNumber() } != previous {
            "已复制"
        } else {
            "复制失败"
        });
        let timer = cx.background_executor().timer(Duration::from_millis(1500));
        self.reset = Some(cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => w.remove_window(),
            "a" if event.keystroke.modifiers.control => {
                self.anchor = 0;
                self.caret = self.text.len();
                cx.notify();
            }
            "c" if event.keystroke.modifiers.control => self.copy(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn content(&self, cx: &Context<Self>) -> Div {
        let mut styled = StyledText::new(self.text.clone());
        if self.anchor != self.caret {
            styled = styled.with_highlights([(
                self.anchor.min(self.caret)..self.anchor.max(self.caret),
                HighlightStyle {
                    background_color: Some(home::text_selection().into()),
                    ..Default::default()
                },
            )]);
        }
        let layout = styled.layout().clone();
        let begin = layout.clone();
        div()
            .w_full()
            .cursor_text()
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                    w.prevent_default();
                    w.focus(&this.focus, cx);
                    let byte = begin.index_for_position(e.position).unwrap_or_else(|p| p);
                    this.caret = this.text.floor_char_boundary(byte);
                    if !e.modifiers.shift {
                        this.anchor = this.caret;
                    }
                    this.drag = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.drag && e.dragging() {
                    let byte = layout.index_for_position(e.position).unwrap_or_else(|p| p);
                    this.caret = this.text.floor_char_boundary(byte);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = false),
            )
    }
}

impl Render for ResultView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::palette::Palette::current(w);
        let waiting = self.waiting.visible(self.loading, cx);
        let summary = if self.loading {
            "正在扫描二维码…"
        } else if self.text.is_empty() {
            "识别失败"
        } else if self.link.is_some() {
            "已识别链接"
        } else {
            "已识别文本内容"
        };
        let header = window_frame::title_region()
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(0xdfe6ee))
            .bg(rgb(0xffffff))
            .px(px(20.))
            .py(px(13.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(17.))
                            .child(tr("二维码识别")),
                    )
                    .child(note(summary).when(!self.loading && self.text.is_empty(), |d| d.text_color(theme.danger))),
            )
            .child(
                note("本地识别")
                    .occlude()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(rgb(0xe9f4ff))
                    .text_color(theme.on_soft),
            )
            .child(
                control("qr-close", "×", false)
                    .occlude()
                    .aria_label(tr("关闭"))
                    .on_click(|_, w, _| w.remove_window()),
            );
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(18.))
            .gap(px(14.));
        if self.text.is_empty() {
            body = body
                .items_center()
                .justify_center()
                .when(self.loading && !waiting, |v| v.opacity(0.))
                .child(note(if self.loading {
                    "正在扫描二维码…"
                } else {
                    "未识别到二维码，请保持二维码完整并适当扩大选区"
                }));
        } else {
            let mut actions = div().flex().items_center().justify_end().gap(px(10.));
            if let Some(link) = self.link.clone() {
                actions = actions.child(
                    control("qr-link", "打开链接", false)
                        .on_click(move |_, _, cx| cx.open_url(&link)),
                );
            }
            body = body
                .child(
                    div()
                        .id("qr-content")
                        .aria_label(tr("二维码内容"))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(15.))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(0xd6e0ec))
                        .bg(rgb(0xffffff))
                        .text_size(px(14.))
                        .line_height(px(23.))
                        .child(self.content(cx)),
                )
                .child(
                    actions.child(
                        control("qr-copy", self.copied.unwrap_or("复制内容"), true)
                            .on_click(cx.listener(|this, _, _, cx| this.copy(true, cx))),
                    ),
                );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Microsoft YaHei UI")
            .font_family("Segoe UI Variable Text")
            .text_color(rgb(0x192b40))
            .bg(rgb(0xf6f8fb))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(header)
            .child(body)
    }
}
