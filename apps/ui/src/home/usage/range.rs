//! The editor is a draft. Charts, exports and automatic refresh always use
//! the last applied period, including while an invalid date is being corrected.
use super::*;
use platform_win::locale::pick;

#[cfg(all(test, todo_view_tests))]
#[path = "range_fixture.rs"]
mod fixture;

impl Usage {
    pub(super) fn select_period(&mut self, period: Period, w: &mut Window, cx: &mut Context<Self>) {
        self.filters.close();
        if period == Period::Custom {
            if !self.custom_editing {
                let (from, to) = self
                    .requested_filter()
                    .custom_range
                    .clone()
                    .unwrap_or_else(Self::default_custom_range);
                input::sync_text(&self.custom_from, &from, w, cx);
                input::sync_text(&self.custom_to, &to, w, cx);
                self.custom_error = None;
                self.custom_editing = true;
            }
            self.custom_from
                .update(cx, |field, cx| field.focus_and_select_all(w, cx));
        } else {
            self.custom_editing = false;
            self.custom_error = None;
            self.change_filter(|next| next.period = period, cx);
        }
        cx.notify();
    }

    fn composing_date(&self, cx: &App) -> bool {
        self.custom_from.read(cx).composing() || self.custom_to.read(cx).composing()
    }

    fn close_range(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.custom_editing = false;
        self.custom_error = None;
        w.focus(&self.custom_button, cx);
        cx.notify();
    }

    fn apply_custom(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.custom_editing || self.composing_date(cx) {
            return;
        }
        let from = self.custom_from.read(cx).query().trim();
        let to = self.custom_to.read(cx).query().trim();
        match husage::time::resolve_period(
            Period::Custom,
            Some(from),
            Some(to),
            Self::tz(),
            Self::now(),
        ) {
            Ok(range) => {
                let dates = (range.from, range.to);
                self.close_range(w, cx);
                self.change_filter(
                    |next| {
                        next.custom_range = Some(dates);
                        next.period = Period::Custom;
                    },
                    cx,
                );
            }
            Err(error) => {
                let (key, start) = match error {
                    RangeError::Invalid => (RANGE_INVALID, husage::time::parse_day(from).is_none()),
                    RangeError::Order => (RANGE_ORDER, true),
                    RangeError::Future => (RANGE_FUTURE, false),
                    RangeError::Span => (RANGE_SPAN, false),
                };
                let field = if start {
                    &self.custom_from
                } else {
                    &self.custom_to
                };
                self.custom_error = Some((key, field.entity_id()));
                field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
                cx.notify();
            }
        }
    }

    pub(super) fn custom_range_row(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let row = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .min_w_0()
            .debug_selector(|| "usage-custom-range".into());
        let controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .min_h(px(32.));
        let hint = div()
            .min_h(px(18.))
            .line_height(px(18.))
            .text_size(px(12.))
            .text_color(muted());
        let target = self.requested_filter();
        // Keep the applied dates next to the live report. For a first custom
        // selection, reserve the confirmation line until its report arrives.
        let applied = self.filter.period == Period::Custom && self.loaded;
        let dates = if applied {
            &self.filter.custom_range
        } else {
            &target.custom_range
        };
        if !self.custom_editing
            && let Some((from, to)) = dates
        {
            return row
                .child(
                    controls
                        .child(div().text_size(px(13.)).child(format!("{from} – {to}")))
                        .child(
                            button("usage-range-edit", tr("编辑").into(), false, true).on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.select_period(Period::Custom, w, cx)
                                }),
                            ),
                        ),
                )
                .child(hint.when(applied, |d| {
                    d.child(
                        div()
                            .id("range-applied")
                            .debug_selector(|| "usage-range-applied".into())
                            .role(Role::Status)
                            .child(u("config.usage.range.applied")),
                    )
                }));
        }
        let tones = general::colors();
        let date = |key, id: &'static str, editor: &Entity<input::TextInput>| {
            let focused = editor.focus_handle(cx).is_focused(w);
            let border = if self
                .custom_error
                .is_some_and(|(_, id)| id == editor.entity_id())
            {
                gpui::rgb(tones.danger)
            } else if focused {
                gpui::rgb(tones.link)
            } else {
                line()
            };
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().text_size(px(12.)).text_color(muted()).child(u(key)))
                .child(
                    div()
                        .debug_selector(move || id.into())
                        .w(px(120.))
                        .h(px(30.))
                        .rounded(general::edge(6.))
                        .border_1()
                        .border_color(border)
                        .bg(rgb(0xffffff))
                        .child(editor.clone()),
                )
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if this.composing_date(cx) {
                        return;
                    }
                    match e.keystroke.key.as_str() {
                        "enter" if e.is_held => {}
                        "enter" => this.apply_custom(w, cx),
                        _ => return,
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                }))
        };
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .flex_none()
            .child(
                button(
                    "usage-range-apply",
                    u("config.usage.range.apply"),
                    true,
                    true,
                )
                .on_click(cx.listener(|this, _, w, cx| this.apply_custom(w, cx))),
            )
            .child(
                button(
                    "usage-range-cancel",
                    u("config.usage.range.reset"),
                    false,
                    true,
                )
                .on_click(cx.listener(|this, _, w, cx| this.close_range(w, cx))),
            );
        let hint = match self.custom_error {
            Some((key, _)) => hint
                .id("range-error")
                .debug_selector(|| "usage-range-error".into())
                .role(Role::Alert)
                .text_color(gpui::rgb(tones.danger))
                .child(u(key)),
            None => hint.id("range-hint").child(pick(
                "日期格式为 YYYY-MM-DD，应用后更新报表。",
                "Use YYYY-MM-DD. Select Apply to update the report.",
                "日期格式為 YYYY-MM-DD，套用後更新報表。",
            )),
        };
        row.capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
            if e.keystroke.key == "escape" && !this.composing_date(cx) {
                this.close_range(w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }
        }))
        .child(
            controls
                .child(date(
                    "config.usage.range.from",
                    "usage-from",
                    &self.custom_from,
                ))
                .child(date("config.usage.range.to", "usage-to", &self.custom_to))
                .child(actions),
        )
        .child(hint)
    }
}
