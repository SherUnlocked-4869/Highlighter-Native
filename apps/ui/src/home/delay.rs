//! A delay is confirmed explicitly. The dialog never sends capture commands.
use super::*;
use platform_win::locale::pick;

#[derive(Clone)]
pub(super) struct Finish(pub Option<u16>);

pub(super) struct Dialog {
    field: Entity<input::TextInput>,
    ok: FocusHandle,
    cancel: FocusHandle,
    error: bool,
    trail: motion::Trail,
}

impl gpui::EventEmitter<Finish> for Dialog {}

impl Dialog {
    pub(super) fn new(trail: motion::Trail, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = input::field(cx, w, "延迟秒数", "", 0, "3".into());
        field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
        cx.observe(&field, |this, field, cx| {
            if this.error && field.read(cx).query().trim().parse::<u16>().is_ok() {
                this.error = false;
                cx.notify();
            }
        })
        .detach();
        Self {
            field,
            ok: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            error: false,
            trail,
        }
    }

    fn confirm(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.field.read(cx).composing() {
            return;
        }
        match self.field.read(cx).query().trim().parse::<u16>() {
            Ok(seconds) => cx.emit(Finish(Some(seconds))),
            Err(_) => {
                self.error = true;
                self.field
                    .update(cx, |field, cx| field.focus_and_select_all(w, cx));
                cx.notify();
            }
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.field.read(cx).composing() {
            return;
        }
        match e.keystroke.key.as_str() {
            "tab" => {
                let input = self.field.focus_handle(cx);
                let order = [&input, &self.ok, &self.cancel];
                let i = order
                    .iter()
                    .position(|handle| handle.is_focused(w))
                    .unwrap_or(0);
                w.focus(
                    order[(i + if e.keystroke.modifiers.shift { 2 } else { 1 }) % 3],
                    cx,
                );
            }
            "escape" => cx.emit(Finish(None)),
            "enter" if e.is_held => {}
            "enter" if self.cancel.is_focused(w) => cx.emit(Finish(None)),
            "enter" if self.ok.is_focused(w) || self.field.focus_handle(cx).is_focused(w) => {
                self.confirm(w, cx);
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tones = general::colors();
        let border = if self.error {
            gpui::rgb(tones.danger)
        } else if self.field.focus_handle(cx).is_focused(w) {
            field_focus_color()
        } else {
            gpui::rgb(tones.outline)
        };
        let hint = if self.error {
            tr("请输入 0 到 65535 之间的整数")
        } else {
            pick(
                "输入 0 立即截图，最长 65535 秒。",
                "Enter 0 to capture now. Maximum 65535 seconds.",
                "輸入 0 立即截圖，最長 65535 秒。",
            )
        };
        let panel = div()
            .w(px(376.).min(w.viewport_size().width - px(32.)))
            .p_4()
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(general::radius())
            .bg(rgb(0xffffff))
            .shadow_lg()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("延迟秒数")),
            )
            .child(
                div()
                    .px_2()
                    .rounded(general::edge(6.))
                    .border_1()
                    .border_color(border)
                    .child(self.field.clone()),
            )
            .child(
                note(hint)
                    .id("delay-hint")
                    .role(Role::Status)
                    .min_h(px(20.))
                    .when(self.error, |d| d.text_color(gpui::rgb(tones.danger))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        control("delay-ok", "确定", true)
                            .track_focus(&self.ok)
                            .on_click(cx.listener(|this, _, w, cx| this.confirm(w, cx))),
                    )
                    .child(
                        control("delay-cancel", "取消", false)
                            .track_focus(&self.cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Finish(None)))),
                    ),
            );
        let dialog = div()
            .id("capture-delay")
            .role(Role::Dialog)
            .aria_label(tr("延迟截图"))
            .tab_group()
            .occlude()
            .capture_key_down(cx.listener(Self::key))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .w(w.viewport_size().width)
            .h(w.viewport_size().height)
            .bg(gpui::rgba(0x13263666))
            .flex()
            .items_center()
            .justify_center()
            .child(self.trail.track(panel));
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(enter(dialog, "delay-in", Effect::Overlay)),
        )
        .priority(2)
    }
}

#[cfg(all(test, todo_view_tests))]
mod fixture {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn tab_wraps_inside_dialog_and_enter_on_cancel_never_submits() {
        let mut app = TestAppContext::single();
        app.update(input::bind);
        let (dialog, cx) = app.add_window_view(|w, cx| Dialog::new(Default::default(), w, cx));
        let mut events = cx.events(&dialog);
        cx.simulate_resize(size(px(680.), px(450.)));
        cx.simulate_keystrokes("tab");
        cx.update(|w, cx| assert!(dialog.read(cx).ok.is_focused(w)));
        cx.simulate_keystrokes("tab tab");
        cx.update(|w, cx| assert!(dialog.read(cx).field.focus_handle(cx).is_focused(w)));
        cx.simulate_keystrokes("shift-tab");
        cx.update(|w, cx| assert!(dialog.read(cx).cancel.is_focused(w)));
        cx.simulate_keystrokes("enter");
        assert_eq!(events.try_recv().unwrap().0, None);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn empty_or_invalid_input_never_starts_capture_and_zero_is_explicit() {
        let mut app = TestAppContext::single();
        app.update(input::bind);
        let (dialog, cx) = app.add_window_view(|w, cx| Dialog::new(Default::default(), w, cx));
        let mut events = cx.events(&dialog);
        cx.simulate_resize(size(px(680.), px(450.)));
        cx.run_until_parked();
        let ok = cx.debug_bounds("delay-ok").unwrap();
        for text in ["", "-1", "65536", "1.5"] {
            cx.update(|w, cx| input::sync_text(&dialog.read(cx).field.clone(), text, w, cx));
            cx.simulate_click(ok.center(), Default::default());
            cx.run_until_parked();
            assert!(events.try_recv().is_err());
            cx.update(|w, cx| {
                assert!(dialog.read(cx).error);
                assert!(dialog.read(cx).field.focus_handle(cx).is_focused(w));
            });
            assert_eq!(cx.debug_bounds("delay-ok"), Some(ok));
        }
        cx.update(|w, cx| input::sync_text(&dialog.read(cx).field.clone(), "0", w, cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(events.try_recv().unwrap().0, Some(0));
    }
}
