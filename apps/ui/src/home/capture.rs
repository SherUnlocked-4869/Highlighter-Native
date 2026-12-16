use super::*;
use windows_sys::Win32::Foundation::POINT;

impl Home {
    pub(super) fn ask_delay(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.message = None;
        self.delay_toast = None;
        self.delay_error = false;
        let field = input::field(cx, w, "延迟秒数", "", 1, "3".into());
        field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
        self.delay = Some(field);
        cx.notify();
    }

    pub(super) fn finish_delay(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.delay.take() else {
            return;
        };
        if !accept {
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let value = field.read(cx).query().trim();
        let seconds = if value.is_empty() {
            0
        } else if let Ok(n) = value.parse::<u16>() {
            n
        } else {
            self.delay_error = true;
            field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
            self.delay = Some(field);
            cx.notify();
            return;
        };
        w.focus(&self.focus, cx);
        let cmd = if seconds == 0 {
            CAPTURE
        } else {
            REGION_DELAY | (usize::from(seconds) << 8)
        };
        self.send(cmd, w, cx);
        if seconds > 0 && self.message.is_none() {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(1500));
            let task = cx.spawn_in(w, async move |view, cx| {
                timer.await;
                let _ = view.update_in(cx, |this, _, cx| {
                    this.delay_toast = None;
                    cx.notify();
                });
            });
            self.delay_toast = Some((seconds, task));
        }
    }

    pub(super) fn delay_dialog(
        &self,
        field: &Entity<input::TextInput>,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let dialog = div()
            .id("capture-delay")
            .occlude()
            .w(w.viewport_size().width)
            .h(w.viewport_size().height)
            .bg(gpui::rgba(0x13263666))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(352.))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("延迟秒数"),
                    )
                    .child(
                        div()
                            .px_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if self.delay_error { 0xbc4343 } else { 0x3683cc }))
                            .child(field.clone()),
                    )
                    .when(self.delay_error, |v| {
                        v.child(note("请输入 0 到 65535 之间的整数").text_color(rgb(0xbc4343)))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(control("delay-ok", "确定", true).on_click(
                                cx.listener(|this, _, w, cx| this.finish_delay(true, w, cx)),
                            ))
                            .child(control("delay-cancel", "取消", false).on_click(
                                cx.listener(|this, _, w, cx| this.finish_delay(false, w, cx)),
                            )),
                    ),
            );
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(dialog),
        )
        .priority(2)
    }

    pub(super) fn direction(&self, cx: &Context<Self>) -> Div {
        let horizontal = self.states & (1 << 22) != 0;
        let label = if horizontal { "横向" } else { "纵向" };
        row()
            .child(div().flex_1().text_size(px(14.)).child("长截图默认方向"))
            .child(
                control("long-direction", label, false)
                    .aria_label(format!("长截图默认方向，{label}"))
                    .w(px(128.))
                    .justify_between()
                    .child(icon("\u{e70d}").text_size(px(11.)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let Some(hwnd) = handle(w) else {
                            return;
                        };
                        let current = usize::from(this.states & (1 << 22) != 0) + 1;
                        // A native popup keeps keyboard navigation, monitor
                        // clipping and dismissal outside the field consistent.
                        let choice = unsafe {
                            let mut p = POINT::default();
                            if GetCursorPos(&mut p) == 0 {
                                return;
                            }
                            let menu = CreatePopupMenu();
                            if menu.is_null() {
                                return;
                            }
                            for (id, text) in [(1, "纵向"), (2, "横向")] {
                                let flags = MF_STRING | if current == id { MF_CHECKED } else { 0 };
                                AppendMenuW(menu, flags, id, platform_win::wide(text).as_ptr());
                            }
                            let id = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
                                p.x,
                                p.y,
                                0,
                                hwnd,
                                std::ptr::null(),
                            );
                            DestroyMenu(menu);
                            id as usize
                        };
                        if matches!(choice, 1 | 2) && current != choice {
                            this.send(LONG_DIRECTION, w, cx);
                        }
                    })),
            )
    }
}
