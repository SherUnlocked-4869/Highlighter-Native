use super::*;
use model::DateRange;

impl Picker {
    fn shortcuts<V: Owner>(&self, cx: &Context<V>) -> Div {
        let mut presets = row().w_full().flex_none().gap(px(2.));
        for (i, (name, d)) in [
            ("今天", self.today),
            ("明天", self.today + 1),
            ("下周一", monday(self.today) + 7),
        ]
        .into_iter()
        .enumerate()
        {
            presets = presets.child(
                button(("picker-preset", i), name, "")
                    .when(i == 0, |d| d.track_focus(&self.start))
                    .flex_1()
                    .px(px(2.))
                    .h(px(26.))
                    .on_click(
                        cx.listener(move |this, _, _, cx| edit(this, cx, |p| p.pick(Pick::Day(d)))),
                    ),
            );
        }
        if self.reminder() {
            presets =
                presets.child(
                    button("in-ten", "10 分钟后", "")
                        .px(px(4.))
                        .h(px(26.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            edit(this, cx, |p| p.select(Some(now() + 10)))
                        })),
                );
        }
        presets
    }

    fn switch<V: Owner>(&self, cx: &Context<V>) -> Div {
        let c = colors();
        let tab = |clock, name, icon, value: String| {
            let active = self.clock == clock;
            let ink = if active { c.link } else { c.secondary };
            tap(name, tr(name))
                .h(px(29.))
                .flex_1()
                .justify_center()
                .aria_selected(active)
                .when(active, |d| d.bg(rgb(c.selected)))
                .child(glyph(icon, 13., rgb(ink)))
                .child(bold(value).text_color(rgb(ink)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    edit(this, cx, |p| {
                        p.drag = None;
                        p.clock = clock;
                    });
                }))
        };
        let label = self
            .value
            .map(|t| format_day(day(t)))
            .unwrap_or_else(|| tr("请选择日期").to_owned());
        let time = self.time();
        row()
            .gap(px(3.))
            .w_full()
            .flex_none()
            .child(tab(false, "选择日期", "\u{e787}", label))
            .when(!matches!(self.slot, Some(DateSlot::Plan(_))), |d| {
                d.child(tab(
                    true,
                    "选择时间",
                    "\u{e823}",
                    format!("{:02}:{:02}", time / 60, time % 60),
                ))
            })
    }

    pub(in crate::todo) fn view<V: Owner>(
        &self,
        w: &Window,
        cx: &Context<V>,
        error: Option<&str>,
    ) -> Div {
        let c = colors();
        let (name, submit) = self.slot.map_or(("截止日期", "确定"), |slot| {
            dialogs::caption(Dialog::When(slot))
        });
        let height = w.viewport_size().height - px(12.);
        let cell = ((f32::from(height) - 174.) / 6.).floor().clamp(18., 26.);
        let grid = if self.clock {
            self.clock_view(cx)
        } else {
            let selection = self.value.map(|t| DateRange::between(day(t), day(t)));
            let owner = cx.weak_entity();
            dates::month(
                self.first,
                self.today,
                selection,
                cell,
                0,
                false,
                move |pick, _, cx| {
                    let _ = owner.update(cx, |this, cx| edit(this, cx, |p| p.pick(pick)));
                },
            )
        };
        let panel = crate::home::popup::menu(column()).overflow_hidden()
            .occlude()
            .id("todo-picker")
            .on_mouse_down_out(
                cx.listener(|this: &mut V, e: &gpui::MouseDownEvent, w, cx| {
                    if e.button == MouseButton::Left {
                        w.prevent_default();
                        cx.stop_propagation();
                        this.finish_picker(false, w, cx);
                    }
                }),
            )
            .debug_selector(|| "date-picker".into())
            .aria_label(tr(name))
            .tab_group()
            .w(px(294.).min(w.viewport_size().width - px(12.)))
            .max_h(height)
            .p(px(6.))
            .gap(px(3.))
            .text_size(px(13.))
            .text_color(rgb(c.ink))
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drag_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::drag_end))
            .child(
                column()
                    .id("date-picker-scroll")
                    .overflow_y_scroll()
                    .child(self.shortcuts(cx))
                    .child(
                        row()
                            .w_full()
                            .flex_none()
                            .h(px(cell * 6. + 53.))
                            .child(grid),
                    ),
            )
            .child(line())
            .child(self.switch(cx))
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .id("picker-error")
                        .text_color(rgb(c.danger))
                        .text_size(px(12.))
                        .max_h(px(48.))
                        .overflow_y_scroll()
                        .child(platform_win::locale::tr_error(e)),
                )
            })
            .child(line())
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .gap(px(4.))
                    .child(
                        button("clear-date", "清除", "")
                            .h(px(28.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                edit(this, cx, |p| {
                                    p.select(None);
                                    p.clock = false;
                                })
                            })),
                    )
                    .child(fill())
                    .child(button("picker-cancel", "取消", "").h(px(28.)).on_click(
                        cx.listener(|this: &mut V, _, w, cx| this.finish_picker(false, w, cx)),
                    ))
                    .child(
                        primary("picker-confirm", submit, "")
                            .h(px(28.))
                            .track_focus(&self.end)
                            .on_click(cx.listener(|this: &mut V, _, w, cx| {
                                this.finish_picker(true, w, cx)
                            })),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .child(
                veil()
                    .bg(gpui::transparent_black())
                    .on_mouse_move(cx.listener(Self::drag_move)),
            )
            .child(dates::floating(self.anchor, panel))
    }
}
