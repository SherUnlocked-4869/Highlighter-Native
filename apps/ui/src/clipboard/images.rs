use super::*;
use gpui::{Pixels, Point};
use highlighter_host::image_pin::ImagePin;

#[derive(Clone, Copy)]
pub(super) struct Menu {
    pub(super) id: usize,
    pub(super) position: Point<Pixels>,
    pub(super) active: usize,
}

#[derive(Clone, Copy)]
enum Action {
    Ocr,
    Table,
    Pin,
}
const ACTIONS: [(Action, &str); 3] = [
    (Action::Ocr, "提取文字"),
    (Action::Table, "表格识别"),
    (Action::Pin, "贴图"),
];

impl Panel {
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
                menu.active =
                    (menu.active + if backward { ACTIONS.len() - 1 } else { 1 }) % ACTIONS.len();
            }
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
        let size = w.viewport_size();
        let height = 32. * ACTIONS.len() as f32 + 8.;
        div()
            .id(("image-actions", self.intent))
            .occlude()
            .absolute()
            .w(px(168.))
            .p(px(4.))
            .flex()
            .flex_col()
            .top(
                menu.position
                    .y
                    .min(size.height - px(height + 4.))
                    .max(px(4.)),
            )
            .left(menu.position.x.min(size.width - px(172.)).max(px(4.)))
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(0xd5dfe9))
            .shadow_lg()
            .rounded_lg()
            .on_mouse_down_out(
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            )
            .children(ACTIONS.into_iter().enumerate().map(|(i, (action, label))| {
                button(("menu", i), label, false)
                    .h(px(32.))
                    .justify_start()
                    .bg(rgb(if i == menu.active { 0xe5effc } else { 0xffffff }))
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
            .flex_wrap()
            .items_center()
            .flex_none()
            .gap(px(6.))
            .when(self.extracted.is_none(), |row| {
                row.child(
                    self.nav
                        .button(
                            Stop::Recognize,
                            ("ocr", revision),
                            self.recognition.ocr_label(id, revision),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.preview_revision == revision {
                                this.run_image(id, Action::Ocr, w, cx);
                            }
                        })),
                )
            })
            .when_some(self.copy_action(true), |row, action| {
                row.child(self.copy_button(action, false, cx)).child(
                    self.nav
                        .button(
                            Stop::KeepText,
                            ("keep-ocr", revision),
                            "收录识别文字",
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.preview_revision == revision {
                                this.keep_text(id, cx);
                            }
                        })),
                )
            })
            .child(
                self.nav
                    .button(Stop::Table, ("table", revision), "表格识别", false)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.preview_revision == revision {
                            this.run_image(id, Action::Table, w, cx);
                        }
                    })),
            )
            .when(self.session, |row| {
                row.child(
                    self.nav
                        .button(Stop::DesktopPin, ("desktop-pin", revision), "贴图", false)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.preview_revision == revision {
                                this.run_image(id, Action::Pin, w, cx);
                            }
                        })),
                )
            })
    }
    fn export_table(
        &mut self,
        id: usize,
        image: formats::Bitmap,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use highlighter_host::table::Workbook;
        let revision = self.intent;
        self.image_busy = true;
        self.status = "正在识别表格…";
        cx.spawn_in(w, async move |this, cx| {
            let answer = cx
                .background_spawn(async move {
                    Workbook::recognize(image.width(), image.height(), image.pixels(), false)
                })
                .await;
            let Ok(Some((workbook, owner))) = this.update_in(cx, |this, w, cx| {
                this.image_busy = false;
                cx.notify();
                if this.intent != revision || this.selected != Some(id) || !w.is_window_active() {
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
                let owner = home::handle(w)? as usize;
                this.file_dialog = true;
                this.image_busy = true;
                Some((workbook, owner))
            }) else {
                return;
            };
            // The native dialog disables its owner. Keep that activation change
            // separate from clicking away from an ordinary panel.
            let path = cx
                .background_spawn(async move { Workbook::choose(owner as _) })
                .await;
            let save = matches!(&path, Ok(Some(_)));
            let _ = this.update_in(cx, |this, _, cx| {
                this.file_dialog = false;
                this.image_busy = save;
                this.status = match &path {
                    Ok(None) => "已取消保存",
                    Err(reason) => *reason,
                    Ok(Some(_)) => "正在保存表格…",
                };
                cx.notify();
            });
            if let Ok(Some(path)) = path {
                let saved = cx
                    .background_spawn(async move { workbook.save(path) })
                    .await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.image_busy = false;
                    this.status = saved.err().unwrap_or("表格已保存");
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
            || self.publishing
            || self.selected != Some(id)
            || !self.search_ready(cx)
            || !w.is_window_active()
        {
            return;
        }
        let Some(Content::Image(image)) = self.history.get(id).map(|v| &v.content) else {
            return;
        };
        match action {
            Action::Ocr => {
                if !self.preview {
                    self.toggle_preview(cx);
                }
                self.recognize(id, cx);
            }
            Action::Table => {
                if self.recognition.busy() {
                    self.status = "请等待图片识字完成";
                    return;
                }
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
                            ImagePin::prepare(image.width(), image.height(), image.pixels())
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
                            this.status = if job
                                .zip(home::handle(w))
                                .is_some_and(|(job, hwnd)| job.send(hwnd))
                            {
                                "已贴图"
                            } else {
                                "贴图未确认"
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
