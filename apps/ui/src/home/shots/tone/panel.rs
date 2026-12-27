use super::*;
use gpui::{MouseButton, point};
use platform_win::locale::pick;

impl View {
    /// Final bounds include the monitor scale, centering and scroll offset.
    pub(in crate::home::shots) fn measure(&self) -> impl IntoElement + use<> {
        let area = self.area.clone();
        gpui::canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

impl Gallery {
    fn zoom_tone(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.preview else { return };
        let Some(view) = &p.tone else { return };
        let area = view.area.get();
        if area.size.width <= px(0.) || area.size.height <= px(0.) {
            return;
        }
        let at = if let Some(Sample { at: (x, y), .. }) = view.sample {
            area.origin
                + point(
                    area.size.width * ((x as f32 + 0.5) / p.width as f32),
                    area.size.height * ((y as f32 + 0.5) / p.height as f32),
                )
        } else {
            area.center()
        };
        self.toggle_zoom(at, area.size, w, cx);
    }

    pub(in crate::home::shots) fn tone_footer(
        &self,
        p: &Preview,
        percent: String,
        usual: String,
        cx: &Context<Self>,
    ) -> Div {
        let actions = div().flex().flex_none().flex_wrap().items_center().gap_1();
        let Some(view) = p.tone.as_ref() else {
            return actions
                .child(note(usual).flex_1().min_w_0())
                .when(p.tone_available(), |d| {
                    d.child(
                        action_button(
                            "tone-enter",
                            pick("按颜色看", "Inspect colors", "按顏色看").into(),
                            false,
                            !self.busy,
                        )
                        .h(px(26.))
                        .px_2()
                        .text_size(px(12.))
                        .on_click(cx.listener(|this, _, w, cx| this.enable_tone(w, cx))),
                    )
                });
        };
        let ready = !self.busy;
        let small = |id: &'static str, title: &'static str, active: bool, enabled: bool| {
            action_button(id, title.into(), active, enabled)
                .h(px(26.))
                .px_2()
                .text_size(px(12.))
        };
        let mut actions = actions.child(
            small(
                "tone-reset",
                pick("灰度", "Gray", "灰階"),
                view.sample.is_none(),
                ready,
            )
            .on_click(cx.listener(|this, _, _, cx| this.tune_tone(None, cx))),
        );
        for (id, text, nearby) in [
            ("tone-exact", pick("严格", "Exact", "嚴格"), false),
            ("tone-close", pick("近似", "Similar", "近似"), true),
        ] {
            actions = actions.child(
                small(id, text, view.nearby == nearby, ready)
                    .on_click(cx.listener(move |this, _, _, cx| this.tune_tone(Some(nearby), cx))),
            );
        }
        let zoom = if p.zoom {
            pick("适应窗口", "Fit", "適應視窗")
        } else {
            pick("原尺寸", "Actual size", "原尺寸")
        };
        let compare = pick("按住对照成品", "Hold for original", "按住對照成品");
        let actions = actions
            .child(
                small("tone-hold", compare, view.held, view.filtered.is_some())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.hold_tone(true, cx)),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.hold_tone(false, cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.hold_tone(false, cx)),
                    ),
            )
            .child(
                small("tone-zoom", zoom, false, ready)
                    .on_click(cx.listener(|this, _, w, cx| this.zoom_tone(w, cx))),
            )
            .child(note(format!("{percent}%")))
            .when_some(view.sample, |d, s| {
                let t = general::colors();
                // The swatch is image data. Do not run it through the UI palette.
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .child(
                            div()
                                .size(px(16.))
                                .rounded(general::edge(4.))
                                .border_1()
                                .border_color(gpui::rgb(t.outline))
                                .bg(gpui::rgb(s.color.rgb())),
                        )
                        .child(note(s.color.label()).text_color(gpui::rgb(t.ink))),
                )
            })
            .child(div().flex_1())
            .child(
                small(
                    "tone-exit",
                    pick("退出按颜色看", "Exit colors", "退出按顏色看"),
                    false,
                    true,
                )
                .on_click(cx.listener(|this, _, w, cx| this.exit_tone(w, cx))),
            );
        let help = if !self.message.is_empty() {
            platform_win::locale::tr_error(&self.message)
        } else if view.worker.is_some() {
            pick(
                "正在处理，暂时显示成品…",
                "Processing. Showing original…",
                "正在處理，暫時顯示成品…",
            )
            .into()
        } else if view.sample.is_none() {
            pick(
                "灰度预览。点图例或线段取色，再点可换色。Esc 退出。",
                "Grayscale preview. Click a legend or line to pick a color. Esc to exit.",
                "灰階預覽。點圖例或線段取色，再點可換色。Esc 退出。",
            )
            .into()
        } else {
            pick("可再次点图换色。同色文字也会突出，交叉处只按可见颜色判断。","Click again to resample. Matching text is included. Crossings use visible colors only.","可再次點圖換色。同色文字也會突顯，交叉處只按可見顏色判斷。").into()
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .child(actions)
            .child(note(help))
    }
}
