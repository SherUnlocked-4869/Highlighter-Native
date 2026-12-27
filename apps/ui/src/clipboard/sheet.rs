use super::*;
use gpui::{HighlightStyle, SharedString, StyledText};
use std::ops::Range;
mod moment;
mod selection;

pub(super) const MAX_HEIGHT: f32 = 0.62;

struct Excerpt {
    text: String,
    hits: Vec<Range<usize>>,
    notice: Option<&'static str>,
}

impl Excerpt {
    fn new(text: &str, query: &str, ocr: bool) -> Self {
        const LIMIT: usize = 64 * 1024;
        // A single repeated character must not create thousands of GPUI
        // style runs on every frame or while dragging a selection.
        const MAX_HITS: usize = 128;
        let mut matches = grid::Hit::ranges(text, query).peekable();
        // Keep the normal first page unless it would omit the search hit.
        // The selection lives in this excerpt; whole-item actions still use
        // the immutable original, regardless of the visible byte range.
        let start = matches
            .peek()
            .filter(|r| !ocr && r.end > LIMIT)
            .map_or(0, |r| {
                let near = r.start.saturating_sub(LIMIT / 2).max(r.end - LIMIT);
                text.ceil_char_boundary(near.min(r.start).min(text.len() - LIMIT))
            });
        let end = if ocr {
            text.len()
        } else {
            text.floor_char_boundary(start + LIMIT)
        };
        let notice = if start != 0 {
            Some("详情仅显示匹配处附近的 64 KiB，整条复制时保留完整原文。")
        } else if end < text.len() {
            Some("详情仅显示前 64 KiB，整条复制时保留完整原文。")
        } else {
            None
        };
        // CRLF occupies one byte on screen. Walk the line breaks just once
        // in the same order as the source offsets returned by the matcher.
        let mut breaks = text[start..end].match_indices("\r\n").peekable();
        let mut removed = 0;
        let mut offset = |at: usize| {
            while breaks.next_if(|(i, _)| start + *i + 2 <= at).is_some() {
                removed += 1;
            }
            at - start - removed
        };
        let hits = matches
            .take_while(|r| r.start < end)
            .take(MAX_HITS)
            .map(|r| offset(r.start)..offset(r.end.min(end)))
            .collect();
        Self {
            text: text[start..end].replace("\r\n", "\n").replace('\r', "\n"),
            hits,
            notice,
        }
    }
}

#[derive(Default)]
pub(super) struct Sheet {
    // Opening OCR from the context menu has no preview underneath it.
    pub(super) ocr: Option<bool>,
    pub(super) initial_status: &'static str,
    text: SharedString,
    load: Option<Task<()>>,
    pub(super) saving: Option<Task<()>>,
    error: Option<&'static str>,
    lines: usize,
    notice: Option<&'static str>,
    hits: Vec<Range<usize>>,
    reveal: Option<Rc<Cell<bool>>>,
    anchor: usize,
    caret: usize,
    drag: Option<selection::Drag>,
    fixed_width: Option<gpui::Pixels>,
    moment: Option<moment::Moment>,
}

impl Sheet {
    fn fill(&mut self, excerpt: Excerpt) {
        self.moment = None;
        self.notice = excerpt.notice;
        self.hits = excerpt.hits;
        self.reveal = (!self.hits.is_empty()).then(|| Rc::new(Cell::new(true)));
        self.text = excerpt.text.into();
        if self.ocr.is_some() {
            self.lines = self.text.lines().count();
        }
    }
    // The detail may hold 64 KiB and OCR may be even longer. Keep the last
    // wrap width during a drag, then reflow once at the final client width.
    pub(super) fn reflow(&mut self, resizing: bool, scroll: &gpui::ScrollHandle) {
        if !resizing || self.text.is_empty() {
            self.fixed_width = None;
        } else if self.fixed_width.is_none() {
            let width = scroll.bounds().size.width - px(if self.ocr.is_some() { 26. } else { 36. });
            if width > px(0.) {
                self.fixed_width = Some(width);
            }
        }
    }
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub(super) fn converting_time(&self) -> bool {
        self.moment.is_some()
    }

    /// An excerpt is not the original record. Require a selection when the
    /// sheet is truncated, and never expand that selection to the whole text.
    pub(super) fn task_text(&self) -> Result<&str, &'static str> {
        if self.load.is_some() || self.error.is_some() || self.drag.is_some() {
            return Err("请在文字加载完成后重新选择");
        }
        let range = self.range();
        if !range.is_empty() {
            return self.text.get(range).ok_or("请重新选择要转入的文字");
        }
        if self.notice.is_some() {
            return Err("内容过长，请选中要转入的文字");
        }
        Ok(&self.text)
    }
}

impl Panel {
    pub(super) fn detail_id(&self) -> Option<usize> {
        self.selected.filter(|id| {
            self.preview
                && self
                    .history
                    .get(*id)
                    .is_some_and(|entry| !entry.content.image())
        })
    }

    // Keep only a vertical offset for the last text/file detail in this
    // panel. Never restore a text selection, decrypted content or OCR state.
    pub(super) fn dismiss_preview(&mut self, cx: &mut Context<Self>) {
        if !self.sheet.text.is_empty()
            && let Some(id) = self.detail_id()
        {
            self.detail_scroll = Some((id, self.nav.scroll.offset().y));
        }
        self.preview = false;
        self.sync_preview(cx);
    }

    fn fill_sheet(&mut self, excerpt: Excerpt) {
        self.sheet.fill(excerpt);
        if let Some(id) = self.detail_id()
            && let Some((previous, y)) = self.detail_scroll.take()
            && previous == id
        {
            // Wait for the original to load before setting the offset. A
            // loading placeholder would clamp it to zero on its first paint.
            self.sheet.reveal = None;
            let mut position = self.nav.scroll.offset();
            position.y = y;
            self.nav.scroll.set_offset(position);
        }
    }

    pub(super) fn prepare_sheet(&mut self, cx: &mut Context<Self>) {
        if !self.preview
            || !self.sheet.text.is_empty()
            || self.sheet.load.is_some()
            || self.sheet.error.is_some()
        {
            return;
        }
        let Some(item) = self.selected.and_then(|id| self.history.get(id)) else {
            return;
        };
        let files;
        let text: &str = match &item.content {
            Content::Saved(record) => {
                let query = self.query.trim().to_lowercase();
                let record = record.clone();
                let id = item.id;
                let revision = self.preview_revision;
                self.sheet.load = Some(cx.spawn(async move |panel, cx| {
                    let result = cx
                        .background_spawn(async move {
                            let text = match record.original()? {
                                Content::Text(text) => text,
                                Content::Files(paths) => paths.join("\n"),
                                _ => return Err("无法读取原记录，历史已保留"),
                            };
                            Ok(Excerpt::new(&text, &query, false))
                        })
                        .await;
                    let _ = panel.update(cx, |panel, cx| {
                        if !panel.preview
                            || panel.preview_revision != revision
                            || panel.selected != Some(id)
                        {
                            return;
                        }
                        match result {
                            Ok(excerpt) => panel.fill_sheet(excerpt),
                            Err(reason) => panel.sheet.error = Some(reason),
                        }
                        panel.sheet.load.take();
                        cx.notify();
                    });
                }));
                return;
            }
            Content::Image(_) | Content::Archived(_) if self.sheet.ocr.is_some() => {
                let Some(text) = &self.extracted else { return };
                text
            }
            Content::Image(_) | Content::Archived(_) => return,
            Content::Text(text) => text,
            Content::Files(paths) => {
                files = paths.join("\n");
                &files
            }
        };
        let query = self.query.trim().to_lowercase();
        let excerpt = Excerpt::new(text, &query, self.sheet.ocr.is_some());
        self.fill_sheet(excerpt);
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let selected = self.sheet.text.get(self.sheet.range())?;
        (!selected.is_empty()).then(|| selected.replace('\n', "\r\n"))
    }

    fn selectable(&self, cx: &mut Context<Self>) -> Div {
        let p = self.nav.palette;
        let revision = self.preview_revision;
        let range = self.sheet.range();
        let mut styled = StyledText::new(self.sheet.text.clone());
        if !range.is_empty() {
            styled = styled.with_highlights([(
                range,
                HighlightStyle {
                    background_color: Some(p.selection.into()),
                    color: Some(p.on_soft.into()),
                    ..Default::default()
                },
            )]);
        } else if !self.sheet.hits.is_empty() {
            styled = styled.with_highlights(
                self.sheet
                    .hits
                    .iter()
                    .cloned()
                    .map(|hit| (hit, grid::Hit::style(p))),
            );
        }
        let layout = styled.layout().clone();
        if let Some(drag) = &self.sheet.drag {
            drag.layout.set(Some(layout.clone()));
        }
        let mut body = div()
            .w_full()
            .when_some(self.sheet.fixed_width, |d, width| d.w(width).flex_none())
            .cursor_text()
            .child(styled);
        #[cfg(all(test, todo_view_tests))]
        {
            body = body.debug_selector(|| "clip-detail-text".into());
        }
        if let Some(hit) = self.sheet.hits.first()
            && let Some(pending) = self.sheet.reveal.as_ref().filter(|flag| flag.get())
        {
            let at = hit.start;
            let measured = layout.clone();
            let scroll = self.nav.scroll.clone();
            let pending = Rc::downgrade(pending);
            // Resolve wrapped text after layout at the actual window width.
            // A closed/replaced sheet or a manual scroll cancels this reveal.
            body = body.on_children_prepainted(move |_, w, _| {
                let Some(flag) = pending.upgrade() else { return };
                if !flag.replace(false) {
                    return;
                }
                let Some(pos) = measured.position_for_index(at) else {
                    return;
                };
                let viewport = scroll.bounds();
                let line = measured.line_height();
                if pos.y >= viewport.top() && pos.y + line <= viewport.bottom() {
                    return;
                }
                let current = scroll.offset();
                let mut next = current;
                next.y += viewport.center().y - pos.y - line * 0.5;
                next.y = next.y.clamp(-scroll.max_offset().y.max(px(0.)), px(0.));
                let live = pending.clone();
                let target = scroll.clone();
                w.on_next_frame(move |w, _| {
                    if live.upgrade().is_some() && target.offset() == current {
                        target.set_offset(next);
                        w.refresh();
                    }
                });
            });
        }
        body.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                if this.preview_revision != revision {
                    return;
                }
                w.prevent_default();
                w.focus(this.nav.handle(Stop::History), cx);
                this.invalidate_intent();
                this.sheet.moment = None;
                this.sheet.reveal = None;
                this.sheet.start_drag(e, layout.clone());
                cx.notify();
            }),
        )
        .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_sheet_drag))
        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_sheet_drag))
    }

    pub(super) fn detail(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.nav.palette;
        div()
            .id(("detail-sheet", self.preview_revision))
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            // At the smallest panel width the Unix unit buttons, result and
            // actions can take three lines. Let this temporary view use the
            // remaining list height so the selected source stays readable.
            .max_h(gpui::relative(if self.sheet.converting_time() {
                1.
            } else {
                MAX_HEIGHT
            }))
            .flex()
            .flex_col()
            .bg(p.panel)
            .border_t_1()
            .border_color(p.divider)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .px(px(18.))
                    .pt(px(9.))
                    .pb(px(7.))
                    .border_b_1()
                    .border_color(p.line)
                    .font_family("Consolas")
                    .text_color(p.muted)
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(4.))
                            .rounded(p.radius.min(px(8.)))
                            .bg(p.hover)
                            .text_size(px(10.5))
                            .child(item.stamp()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(9.5))
                            .text_ellipsis()
                            .child(item.detail_label()),
                    )
                    .when(matches!(item.kind(), Category::Text | Category::Link), |d| {
                        let action = RowAction { id: item.id, revision: self.intent };
                        d.child(self.task_button(action, false, cx))
                    }),
            )
            .when_some(self.moment_view(item, cx), |d, view| d.child(view))
            .child(
                div()
                    .id(("detail-body", self.preview_revision))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.nav.scroll)
                    .px(px(18.))
                    .pt(px(10.))
                    .pb(px(12.))
                    .font_family("Consolas")
                    .text_size(px(11.5))
                    .line_height(px(19.))
                    .when(self.sheet.load.is_some(), |d| d.child(tr("正在读取…")))
                    .when_some(self.sheet.error, |d, reason| d.child(platform_win::locale::tr_error(reason)))
                    .when(!self.sheet.text.is_empty(), |d| {
                        d.child(self.selectable(cx))
                    }),
            )
            .when_some(self.sheet.notice, |d, notice| d.child(home::note(notice)))
    }

    fn close_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.ocr == Some(true) {
            self.invalidate_intent();
            self.sheet = Sheet::default();
            self.sheet.initial_status = self.status;
            self.nav.scroll = gpui::ScrollHandle::new();
            self.extracted = None;
            self.ocr_note = None;
            if self.large.is_none()
                && let Some(request) = self.visible_preview()
            {
                self.request_preview(request, cx);
            }
        } else {
            self.toggle_preview(cx);
        }
        w.focus(self.nav.handle(Stop::History), cx);
        cx.notify();
    }

    pub(super) fn image_sheet(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.nav.palette;
        let revision = self.preview_revision;
        let ocr = self.sheet.ocr.is_some();
        let title = tr(if ocr { "提取文字" } else { "图片预览" });
        // These sheets replace the entire panel, including the usual
        // draggable header. Keep their buttons outside the caption hit area.
        let mut head = crate::window_frame::title_region()
            .flex()
            .items_center()
            .gap_2()
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            );
        if ocr {
            if let Some(action) = self.copy_action(true) {
                head = head.child(
                    self.copy_button(action, false, cx)
                        .occlude()
                        .bg(p.surface)
                        .border_color(p.divider)
                        .text_color(p.text)
                        .hover(move |s| s.bg(p.hover))
                        .when(self.publishing, |d| d.opacity(0.5).cursor_default()),
                );
                if item.ocr.is_none() {
                    head = head.child(
                        self.nav
                            .button(
                                Stop::KeepText,
                                ("keep-ocr", revision),
                                "收录识别文字",
                                false,
                            )
                            .occlude()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.preview_revision == revision && this.sheet.ocr.is_some() {
                                    this.keep_text(action.row.id, cx);
                                }
                            })),
                    );
                }
            } else {
                head = head.child(
                    button(p, "empty-ocr", "复制文本", false)
                        .occlude()
                        .opacity(0.5)
                        .cursor_default(),
                );
            }
        }
        let head = head.child(
            self.nav
                .button(
                    Stop::History,
                    (if ocr { "ocr-close" } else { "preview-close" }, revision),
                    "×",
                    false,
                )
                .occlude()
                .aria_label(if ocr {
                    tr("关闭提取结果")
                } else {
                    tr("关闭预览")
                })
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.preview_revision == revision && this.sheet.ocr.is_some() == ocr {
                        this.close_sheet(w, cx);
                    }
                })),
        );
        let body = div()
            .id((if ocr { "ocr-body" } else { "preview-body" }, revision))
            .flex_1()
            .min_h_0()
            .rounded(p.radius)
            .bg(p.panel)
            .border_1()
            .border_color(p.line);
        let loading = !ocr && self.scaling.current(Some(item.id), revision);
        let picture = if ocr {
            None
        } else {
            self.large
                .clone()
                .or_else(|| item.thumbnail.as_ref().cloned())
        };
        let failed = !ocr && !loading && picture.is_none();
        let body = if ocr {
            body.px(px(12.))
                .py(px(10.))
                .overflow_y_scroll()
                .track_scroll(&self.nav.scroll)
                .font_family("Consolas")
                .text_size(px(11.5))
                .line_height(px(17.25))
                .when(!self.sheet.text.is_empty(), |d| {
                    d.child(self.selectable(cx))
                })
                .when(self.sheet.text.is_empty(), |d| d.child(tr("未识别到文字")))
        } else {
            body.flex()
                .items_center()
                .justify_center()
                .p(px(10.))
                .overflow_hidden()
                .when(loading || failed, |d| d.bg(p.hover))
                .when(failed, |d| {
                    d.aria_label(tr("缩略图不可用")).child(
                        div()
                            .font_family("Segoe Fluent Icons")
                            .text_size(px(18.))
                            .text_color(p.muted)
                            .child("\u{e711}"),
                    )
                })
                .when_some(picture, |d, image| {
                    let size = image.size(0);
                    d.child(
                        gpui::img(image)
                            .size_full()
                            .max_w(px(2. * size.width.0 as f32))
                            .max_h(px(2. * size.height.0 as f32))
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                })
        };
        let mut meta = item.image_label(!ocr);
        if failed {
            meta.push_str(" · ");
            meta.push_str(tr("缩略图不可用"));
        }
        if ocr && self.sheet.lines > 0 {
            meta.push_str(&tr_format!(
                " · 识别到 {} 行文字", " · Lines detected {}", " · 辨識到 {} 行文字", self.sheet.lines
            ));
        }
        let message = if !ocr && self.recognition.current(Some(item.id), revision) {
            Some(tr(self.recognition.ocr_label(item.id, revision)).to_owned())
        } else if let Some(note) = self.ocr_note {
            Some(tr(note).to_owned())
        } else if !ocr
            && (self.image_busy
                || self.status != self.sheet.initial_status
                || self.table_notice.is_some())
        {
            Some(self.image_status())
        } else {
            None
        };
        let foot = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(home::note(meta).text_size(px(10.)).text_ellipsis())
            .when_some(message, |d, text| {
                d.child(
                    home::note(text)
                        .text_size(px(9.5))
                        .text_ellipsis(),
                )
            })
            .child(
                home::note(if ocr {
                    "Esc 关闭，文字可选中复制"
                } else {
                    "Space 预览，Space 或 Esc 关闭"
                })
                .text_size(px(9.)),
            );
        div()
            .id("clipboard")
            .key_context("ClipboardPanel")
            .role(Role::Dialog)
            .aria_label(title)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(14.))
            .bg(p.background)
            .text_color(p.text)
            .capture_key_down(cx.listener(Self::shortcut))
            .on_mouse_move(cx.listener(Self::move_sheet_drag))
            .child(head)
            .child(body)
            .when(!ocr, |v| v.child(self.image_actions(item.id, revision, cx)))
            .child(foot)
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
        let image = item.content.image();
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let text = !self.sheet.text.is_empty();
        if matches!(key, "enter" | "space")
            && (!mods.modified() || mods == Modifiers::shift())
            && self.nav.focused(w) == Some(Stop::MomentCopy)
        {
            // Match ordinary copy: bind the selection, target and Shift state
            // on the first key down. Never defer this to a stale activation.
            cx.stop_propagation();
            if !event.is_held
                && self.sheet.converting_time()
                && let Some(action) = self.copy_action(false)
            {
                self.copy_now(action, CopyMode::Moment(mods.shift), w, cx);
            }
            return true;
        }
        if key == "escape" && !mods.modified() && self.sheet.moment.is_some() {
            if !event.is_held {
                self.close_moment(w, cx);
            }
            cx.stop_propagation();
            return true;
        }
        if text
            && mods == Modifiers::control()
            && !self.search.focus_handle(cx).is_focused(w)
            && matches!(key, "a" | "c")
        {
            cx.stop_propagation();
            if key == "a" {
                self.invalidate_intent();
                self.sheet.moment = None;
                self.sheet.drag = None;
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
                if !self.publishing {
                    controls.push(Stop::CopyText);
                }
                if item.ocr.is_none() {
                    controls.push(Stop::KeepText);
                }
            } else if !ocr && !self.image_busy && !self.recognition.busy() {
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
        } else if ocr && !mods.modified() && matches!(key, "pageup" | "pagedown" | "home" | "end") {
            // Stop::History is also the dialog's close button. Never let
            // Home/End jump to a different record underneath an OCR result.
            self.scroll_sheet(key, cx);
        } else if ocr
            && (mods == Modifiers::control() || mods == Modifiers::control_shift())
            && key == "t"
        {
            return false;
        }
        cx.stop_propagation();
        true
    }
}

#[test]
fn task_uses_only_the_explicit_selection_in_a_partial_detail() {
    let mut sheet = Sheet::default();
    sheet.fill(Excerpt::new(&format!("内容📝\r\n{}", "无关".repeat(20_000)), "", false));
    assert!(sheet.task_text().is_err());
    sheet.anchor = "内容📝".len();
    sheet.caret = "内容".len();
    assert_eq!(sheet.task_text().unwrap(), "📝");
    sheet.anchor = 1;
    assert!(sheet.task_text().is_err());
}
