//! Read-only result view. Only a user click can open a decoded HTTP(S) URL.
use super::*;
use gpui::{Div, HighlightStyle, KeyDownEvent, MouseButton, SharedString, StyledText};
use highlighter_host::QrScan;
use home::{control, note};
use platform_win::locale::pick;
use platform_win::locale::tr;
use std::{
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
mod choices;
#[cfg(all(test, todo_view_tests))]
mod fixture;

pub(super) fn launch() {
    let Ok((width, height, bytes, mut ack)) = platform_win::session::split_source() else {
        return;
    };
    window_frame::run_tool(
        "Highlighter 二维码识别",
        [640., 420.],
        [480., 320.],
        |_| {},
        move |w, cx| {
            window_frame::install(w, cx, Some("Highlighter 二维码识别"));
            ResultView::scan(width, height, bytes, w, cx)
        },
        move || {
            let _ = ack.write_all(&[1]);
            Ok(())
        },
    );
}

struct ResultView {
    focus: FocusHandle,
    stop: Arc<AtomicBool>,
    choices: choices::Choices,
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
impl Drop for ResultView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl ResultView {
    fn scan(
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let job = cx.background_executor().spawn(async move {
            std::panic::catch_unwind(move || QrScan::read(width, height, &bytes, &cancel))
                .ok()
                .flatten()
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |this: &mut ResultView, cx| {
                this.loading = false;
                if let Some(result) = result {
                    this.install(result, cx);
                }
                cx.notify();
            });
        })
        .detach();
        ResultView {
            focus,
            stop,
            choices: Default::default(),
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
    }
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
        if self.choice_key(event, w, cx) {
            cx.stop_propagation();
            return;
        }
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
        self.refresh_outline(cx);
        let waiting = self.waiting.visible(self.loading, cx);
        let summary = if let Some(warning) = self.choice_warning() {
            warning
        } else if self.loading {
            "正在扫描二维码…"
        } else if self.choosing() {
            pick(
                "按位置选择，确认后查看内容",
                "Choose a position to read its content",
                "按位置選擇，確認後查看內容",
            )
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
            .border_color(theme.divider)
            .bg(theme.surface)
            .px(px(20.))
            .py(px(if theme.compact { 8. } else { 13. }))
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
                    .child(note(summary).when(
                        self.choice_warning().is_some()
                            || (!self.loading && !self.choosing() && self.text.is_empty()),
                        |d| d.text_color(theme.danger),
                    )),
            )
            .child(
                note("本地识别")
                    .occlude()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(theme.soft)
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
            .p(px(if theme.compact { 12. } else { 18. }))
            .gap(px(if theme.compact { 8. } else { 14. }));
        if self.choosing() {
            body = body.child(self.picker(theme, cx));
        } else if self.text.is_empty() {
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
            let mut actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.));
            if self.choices.count() > 1 {
                actions = actions.child(
                    control(
                        "qr-change",
                        pick("重选位置", "Pick again", "重選位置"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.position_focus(w, cx);
                        this.clear_choice(cx);
                    })),
                );
            }
            if let Some(link) = self.link.clone() {
                actions = actions.child(control("qr-link", "打开链接", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        // A late enhanced pass can invalidate this link.
                        if this.link.as_ref() == Some(&link) {
                            cx.open_url(&link);
                        }
                    }),
                ));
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
                        .rounded(theme.radius.min(px(10.)))
                        .border_1()
                        .border_color(theme.divider)
                        .bg(theme.surface)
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
        if self.choices.count() > 0 {
            body = body.child(self.scan_footer(theme, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Microsoft YaHei UI")
            .font_family("Segoe UI Variable Text")
            .text_color(theme.text)
            .bg(theme.background)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(header)
            .child(body)
    }
}
