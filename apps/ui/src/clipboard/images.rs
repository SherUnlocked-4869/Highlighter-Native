use super::*;
use gpui::{Pixels, Point};
use highlighter_host::image_pin::ImagePin;
use std::sync::atomic::{AtomicBool, Ordering};

// Owned by the panel only during recognition. Cancelling a request must
// not interrupt a save the user already confirmed in the native dialog.
pub(super) struct TableOcr(Arc<AtomicBool>);

impl Drop for TableOcr {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Menu {
    pub(super) id: usize,
    pub(super) position: Point<Pixels>,
    pub(super) active: usize,
}

impl Menu {
    pub(super) fn step(&mut self, backward: bool) {
        let delta = if backward { ACTIONS.len() - 1 } else { 1 };
        self.active = (self.active + delta) % ACTIONS.len();
    }
}

#[derive(Clone, Copy)]
enum Action {
    Ocr,
    Table,
    Pin,
}
const ACTIONS: [(Action, &str); 3] = [
    (Action::Ocr, "提取文字"),
    (Action::Table, "识别为表格"),
    (Action::Pin, "固定为贴图"),
];

impl Panel {
    pub(super) fn image_status(&self) -> String {
        if self.status == "表格已保存" && let Some(file) = &self.table_notice {
            return tr_format!("已保存表格：{file}", "Saved table · {file}", "已儲存表格：{file}");
        }
        tr(self.status).to_owned()
    }

    pub(super) fn menu_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.menu.as_mut() else {
            return false;
        };
        cx.stop_propagation();
        match event.keystroke.key.as_str() {
            "up" | "down" | "tab" => {
                let backward =
                    event.keystroke.key.as_str() == "up" || event.keystroke.modifiers.shift;
                menu.step(backward);
            }
            "home" => menu.active = 0,
            "end" => menu.active = ACTIONS.len() - 1,
            "enter" | "space" if !event.is_held => {
                let m = *menu;
                self.run_image(m.id, ACTIONS[m.active].0, w, cx);
            }
            "escape" => {
                self.menu = None;
                w.focus(self.nav.handle(Stop::History), cx);
            }
            _ => {}
        }
        cx.notify();
        true
    }

    pub(super) fn image_menu(
        &self,
        menu: Menu,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.nav.palette;
        let size = w.viewport_size();
        let height = 30. * ACTIONS.len() as f32 + 12.;
        div()
            .id(("image-actions", self.intent))
            .debug_selector(|| "clip-image-menu".into())
            .role(gpui::Role::Menu)
            .aria_label(locale::pick("图片操作", "Image actions", "圖片操作"))
            .occlude()
            .absolute()
            .w(px(168.).min((size.width - px(16.)).max(px(1.))))
            .max_h((size.height - px(16.)).max(px(32.)))
            .overflow_y_scroll()
            .p(px(5.))
            .flex()
            .flex_col()
            .top(
                menu.position
                    .y
                    .min(size.height - px(height + 8.))
                    .max(px(8.)),
            )
            .left(menu.position.x.min(size.width - px(176.)).max(px(8.)))
            .bg(p.surface)
            .border_1()
            .border_color(p.divider)
            .shadow_md()
            .rounded(p.radius.min(px(8.)))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
                this.menu = None;
                cx.notify();
            }))
            .children(ACTIONS.into_iter().enumerate().map(|(i, (action, label))| {
                let label = tr(label);
                let current = i == menu.active;
                div()
                    .id(("menu", i))
                    .role(gpui::Role::MenuItem)
                    .aria_label(label)
                    .aria_selected(current)
                    .debug_selector(|| format!("clip-image-action-{i}"))
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(p.radius.min(px(6.)))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .when(current, |row| {
                        row.bg(p.soft)
                            .text_color(p.on_soft)
                            .aria_active_descendant()
                    })
                    .when(!current, |row| row.text_color(p.text))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(open) = this.menu.as_mut()
                            && open.id == menu.id
                            && open.active != i
                        {
                            open.active = i;
                            cx.notify();
                        }
                    }))
                    .child(div().min_w_0().text_ellipsis().child(label))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.menu.is_some_and(|v| v.id == menu.id) {
                            this.run_image(menu.id, action, w, cx);
                        }
                    }))
            }))
    }
    pub(super) fn image_actions(&self, id: usize, revision: u64, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .when(self.image_busy || self.recognition.busy(), |row| {
                row.opacity(0.5)
            })
            .flex_wrap()
            .items_center()
            .flex_none()
            .gap(px(6.))
            .child(
                self.nav
                    .button(Stop::Recognize, ("ocr", revision), "提取文字", false)
                    .h(px(26.))
                    .text_size(px(11.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.preview_revision == revision {
                            this.run_image(id, Action::Ocr, w, cx);
                        }
                    })),
            )
            .child(
                self.nav
                    .button(Stop::Table, ("table", revision), "识别为表格", false)
                    .h(px(26.))
                    .text_size(px(11.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.preview_revision == revision {
                            this.run_image(id, Action::Table, w, cx);
                        }
                    })),
            )
            .when(self.session, |row| {
                row.child(
                    self.nav
                        .button(
                            Stop::DesktopPin,
                            ("desktop-pin", revision),
                            "固定为贴图",
                            false,
                        )
                        .h(px(26.))
                        .text_size(px(11.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.preview_revision == revision {
                                this.run_image(id, Action::Pin, w, cx);
                            }
                        })),
                )
            })
    }
    fn export_table(&mut self, id: usize, image: Content, w: &mut Window, cx: &mut Context<Self>) {
        use highlighter_host::table::Workbook;
        let revision = self.intent;
        let previous = if self.preview {
            self.sheet.initial_status
        } else {
            self.status
        };
        self.table_notice = None;
        self.image_busy = true;
        self.status = "正在识别表格…";
        let cancel = Arc::new(AtomicBool::new(false));
        self.table_ocr = Some(TableOcr(cancel.clone()));
        cx.spawn_in(w, async move |this, cx| {
            let answer = cx
                .background_spawn(async move {
                    // A queued task may already be stale. Avoid decrypting an
                    // archived original just to discard its recognition.
                    if cancel.load(Ordering::Acquire) {
                        return Err("表格识别已取消");
                    }
                    let image = image.original()?;
                    Workbook::recognize(
                        image.width(),
                        image.height(),
                        image.pixels(),
                        false,
                        &cancel,
                    )
                })
                .await;
            let Ok(Some((workbook, owner))) = this.update_in(cx, |this, w, cx| {
                // Keep the slot occupied until the worker has returned. A
                // late success after cancellation must never open a dialog.
                let cancelled = this.table_ocr.take().is_none();
                this.image_busy = false;
                cx.notify();
                if cancelled
                    || this.intent != revision
                    || this.selected != Some(id)
                    || this.parked
                    || !w.is_window_active()
                    || !this.history.get(id).is_some_and(|v| v.content.image())
                {
                    if this.status == "正在识别表格…" {
                        this.status = "表格识别已取消";
                    }
                    return None;
                }
                let workbook = match answer {
                    Ok(book) => book,
                    Err(reason) => {
                        this.status = reason;
                        return None;
                    }
                };
                let Some(owner) = home::handle(w) else {
                    this.status = previous;
                    return None;
                };
                this.file_dialog = true;
                this.image_busy = true;
                Some((workbook, owner as usize))
            }) else {
                return;
            };
            // The native dialog disables its owner. Keep that activation change
            // separate from clicking away from an ordinary panel.
            let (workbook, path) = cx
                .background_spawn(async move {
                    let path = workbook.preview(owner as _, false);
                    (workbook, path)
                })
                .await;
            let save = matches!(&path, Ok(Some(_)));
            let _ = this.update_in(cx, |this, _, cx| {
                this.file_dialog = false;
                this.image_busy = save;
                this.status = match &path {
                    Ok(None) => previous,
                    Err(reason) => *reason,
                    Ok(Some(_)) => "正在保存表格…",
                };
                cx.notify();
            });
            if let Ok(Some(path)) = path {
                let name = path
                    .file_name()
                    .map(|file| file.to_string_lossy().into_owned());
                let saved = cx
                    .background_spawn(async move { workbook.save(path) })
                    .await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.image_busy = false;
                    if this.status == "正在保存表格…" {
                        this.status = saved.err().unwrap_or("表格已保存");
                        if this.status == "表格已保存" && this.intent == revision && !this.parked
                        {
                            this.table_notice = name;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn run_image(&mut self, id: usize, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
        if self.image_busy
            || self.recognition.busy()
            || self.publishing
            || self.selected != Some(id)
            || !self.search_ready(cx)
            || !w.is_window_active()
        {
            return;
        }
        let Some(image) = self
            .history
            .get(id)
            .map(|v| &v.content)
            .filter(|c| c.image())
        else {
            return;
        };
        self.ocr_note = None;
        match action {
            Action::Ocr => {
                self.invalidate_intent();
                w.focus(self.nav.handle(Stop::History), cx);
                self.recognize(id, cx);
            }
            Action::Table => {
                self.export_table(id, image.clone(), w, cx);
            }
            Action::Pin => {
                if !self.session {
                    self.status = "请从托盘打开剪贴板";
                    return;
                }
                let image = image.clone();
                let revision = self.intent;
                self.image_busy = true;
                self.status = "正在贴图…";
                cx.spawn_in(w, async move |this, cx| {
                    let job = cx
                        .background_spawn(async move {
                            let image = image.original()?;
                            ImagePin::prepare(image.width(), image.height(), image.pixels())
                                .ok_or("贴图准备失败")
                        })
                        .await;
                    let _ = this.update_in(cx, |this, w, cx| {
                        this.image_busy = false;
                        if this.intent != revision
                            || this.selected != Some(id)
                            || !w.is_window_active()
                        {
                            if this.status == "正在贴图…" {
                                this.status = "已取消贴图";
                            }
                        } else {
                            this.status = match job {
                                Err(reason) => reason,
                                Ok(job) => {
                                    if home::handle(w).is_some_and(|hwnd| job.send(hwnd)) {
                                        "已贴图"
                                    } else {
                                        "贴图未确认"
                                    }
                                }
                            };
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }
}
