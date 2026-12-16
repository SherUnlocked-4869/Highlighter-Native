use super::*;
use gpui::{HighlightStyle, SharedString, StyledText};

#[derive(Default)]
pub(super) struct Sheet {
    // Opening OCR from the context menu has no preview underneath it.
    pub(super) ocr: Option<bool>,
    pub(super) initial_status: &'static str,
    text: SharedString,
    truncated: bool,
    anchor: usize,
    caret: usize,
    dragging: bool,
}

impl Sheet {
    pub(super) fn clear_selection(&mut self) {
        self.anchor = 0;
        self.caret = 0;
        self.dragging = false;
    }
    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
}

impl Panel {
    pub(super) fn prepare_sheet(&mut self) {
        if !self.preview || !self.sheet.text.is_empty() {
            return;
        }
        let Some(item) = self.selected.and_then(|id| self.history.get(id)) else {
            return;
        };
        let files;
        let text: &str = match &item.content {
            Content::Image(_) if self.sheet.ocr.is_some() => {
                let Some(text) = &self.extracted else { return };
                text
            }
            Content::Image(_) => return,
            Content::Text(text) => text,
            Content::Files(paths) => {
                files = paths.join("\n");
                &files
            }
        };
        // Only the read-only detail is bounded. Copy and paste use the original.
        let end = if self.sheet.ocr.is_none() {
            text.floor_char_boundary(64 * 1024)
        } else {
            text.len()
        };
        self.sheet.truncated = end < text.len();
        self.sheet.text = text[..end].replace("\r\n", "\n").replace('\r', "\n").into();
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let selected = self.sheet.text.get(self.sheet.range())?;
        (!selected.is_empty()).then(|| selected.replace('\n', "\r\n"))
    }

    fn selectable(&self, cx: &mut Context<Self>) -> Div {
        let revision = self.preview_revision;
        let range = self.sheet.range();
        let mut styled = StyledText::new(self.sheet.text.clone());
        if !range.is_empty() {
            styled = styled.with_highlights([(
                range,
                HighlightStyle {
                    background_color: Some(rgb(0xb4d6ff).into()),
                    ..Default::default()
                },
            )]);
        }
        let layout = styled.layout().clone();
        let start = layout.clone();
        div()
            .w_full()
            .cursor_text()
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                    if this.preview_revision != revision {
                        return;
                    }
                    w.prevent_default();
                    w.focus(this.nav.handle(Stop::History), cx);
                    this.invalidate_intent();
                    let idx = start.index_for_position(e.position).unwrap_or_else(|i| i);
                    let idx = this.sheet.text.floor_char_boundary(idx);
                    if !e.modifiers.shift {
                        this.sheet.anchor = idx;
                    }
                    this.sheet.caret = idx;
                    this.sheet.dragging = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if !this.sheet.dragging || this.preview_revision != revision || !e.dragging() {
                    return;
                }
                let idx = layout.index_for_position(e.position).unwrap_or_else(|i| i);
                let idx = this.sheet.text.floor_char_boundary(idx);
                if idx != this.sheet.caret {
                    this.sheet.caret = idx;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.sheet.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.sheet.dragging = false),
            )
    }

    pub(super) fn detail(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("detail-sheet", self.preview_revision))
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .max_h(gpui::relative(0.62))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0xffffff))
            .border_t_1()
            .border_color(rgb(0xd5dfe9))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_none()
                    .text_size(px(11.))
                    .child(item.stamp())
                    .child(div().text_ellipsis().child(item.detail.clone())),
            )
            .child(
                div()
                    .id(("detail-body", self.preview_revision))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.nav.scroll)
                    .text_size(px(12.))
                    .child(self.selectable(cx)),
            )
            .when(self.sheet.truncated, |d| {
                d.child(home::note("详情仅显示前 64 KiB，复制时保留完整原文。"))
            })
    }

    fn close_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.ocr == Some(true) {
            self.invalidate_intent();
            self.sheet = Sheet::default();
            self.nav.scroll = gpui::ScrollHandle::new();
            self.ocr_note = None;
        } else {
            self.toggle_preview(cx);
        }
        w.focus(self.nav.handle(Stop::History), cx);
        cx.notify();
    }

    pub(super) fn image_sheet(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let revision = self.preview_revision;
        let ocr = self.sheet.ocr.is_some();
        let title = if ocr { "提取文字" } else { "图片预览" };
        let mut head = div().flex().items_center().gap_2().flex_none().child(
            div()
                .flex_1()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        );
        if ocr {
            if let Some(action) = self.copy_action(true) {
                head = head.child(self.copy_button(action, false, cx));
                if item.ocr.is_none() {
                    head = head.child(
                        self.nav
                            .button(
                                Stop::KeepText,
                                ("keep-ocr", revision),
                                "收录识别文字",
                                false,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.preview_revision == revision && this.sheet.ocr.is_some() {
                                    this.keep_text(action.row.id, cx);
                                }
                            })),
                    );
                }
            } else {
                head = head.child(
                    button("empty-ocr", "复制文本", false)
                        .opacity(0.5)
                        .cursor_default(),
                );
            }
        }
        let head = head.child(
            self.nav
                .button(Stop::History, ("sheet-close", revision), "×", false)
                .aria_label(if ocr {
                    "关闭提取结果"
                } else {
                    "关闭预览"
                })
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.preview_revision == revision && this.sheet.ocr.is_some() == ocr {
                        this.close_sheet(w, cx);
                    }
                })),
        );
        let body = div()
            .id(("sheet-body", revision))
            .flex_1()
            .min_h_0()
            .rounded_md()
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(0xdce4ee));
        let body = if ocr {
            body.p_3()
                .overflow_y_scroll()
                .track_scroll(&self.nav.scroll)
                .text_size(px(12.))
                .when(!self.sheet.text.is_empty(), |d| {
                    d.child(self.selectable(cx))
                })
                .when(self.recognition.current(Some(item.id), revision), |d| {
                    d.child(home::note(self.recognition.ocr_label(item.id, revision)))
                })
        } else {
            body.overflow_hidden().when_some(
                self.large
                    .clone()
                    .or_else(|| item.thumbnail.as_ref().cloned()),
                |d, image| {
                    d.child(
                        gpui::img(image)
                            .size_full()
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                },
            )
        };
        let mut sheet = div()
            .id("clipboard")
            .key_context("ClipboardPanel")
            .role(Role::Dialog)
            .aria_label(title)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p_3()
            .bg(rgb(0xf6f8fb))
            .text_color(rgb(0x152d47))
            .capture_key_down(cx.listener(Self::shortcut))
            .child(head)
            .child(body)
            .when(!ocr, |v| v.child(self.image_actions(item.id, revision, cx)))
            .child(home::note(item.preview.clone()).text_ellipsis().flex_none());
        if ocr {
            if let Some(message) = self.ocr_note {
                sheet = sheet.child(home::note(message));
            }
        } else if self.image_busy || self.status != self.sheet.initial_status {
            sheet = sheet.child(home::note(self.status).text_ellipsis());
        }
        sheet.child(home::note(if ocr {
            "Esc 关闭，文字可选中复制"
        } else {
            "Space 预览，Space 或 Esc 关闭"
        }))
    }

    pub(super) fn sheet_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preview {
            return false;
        }
        let Some(item) = self.selected.and_then(|id| self.history.get(id)) else {
            return false;
        };
        let image = matches!(item.content, Content::Image(_));
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let text = !self.sheet.text.is_empty();
        if text
            && mods == Modifiers::control()
            && !self.search.focus_handle(cx).is_focused(w)
            && matches!(key, "a" | "c")
        {
            cx.stop_propagation();
            if key == "a" {
                self.invalidate_intent();
                self.sheet.anchor = 0;
                self.sheet.caret = self.sheet.text.len();
                cx.notify();
            } else if !event.is_held
                && !self.sheet.range().is_empty()
                && let Some(action) = self.copy_action(image)
            {
                self.copy_now(action, CopyMode::Selection, w, cx);
            }
            return true;
        }
        if !image {
            return false;
        }
        let ocr = self.sheet.ocr.is_some();
        let stop = self.nav.focused(w).unwrap_or(Stop::History);
        if key == "tab" {
            let mut controls = vec![Stop::History];
            if ocr && self.extracted.is_some() {
                controls.push(Stop::CopyText);
                if item.ocr.is_none() {
                    controls.push(Stop::KeepText);
                }
            } else if !ocr {
                controls.extend([Stop::Recognize, Stop::Table]);
                if self.session {
                    controls.push(Stop::DesktopPin);
                }
            }
            let at = controls.iter().position(|s| *s == stop).unwrap_or(0);
            let step = if mods.shift { controls.len() - 1 } else { 1 };
            self.invalidate_intent();
            w.focus(self.nav.handle(controls[(at + step) % controls.len()]), cx);
        } else if !mods.modified()
            && (key == "escape"
                || !ocr && key == "space"
                || stop == Stop::History && matches!(key, "enter" | "space"))
        {
            if !event.is_held {
                self.close_sheet(w, cx);
            }
        } else if !mods.modified() && matches!(key, "enter" | "space") {
            return false;
        } else if ocr && matches!(key, "pageup" | "pagedown" | "home" | "end") {
            return false;
        } else if ocr && mods == Modifiers::control() && key == "t" {
            return false;
        }
        cx.stop_propagation();
        true
    }
}
