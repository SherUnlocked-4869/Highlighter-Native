//! Read-only prices share column weights with their headings. Narrow panes
//! move the rates below the model so the commands remain reachable.
use super::*;
use platform_win::locale::pick;
#[cfg(all(test, todo_view_tests))]
#[path = "price_fixture.rs"]
mod fixture;

const RATES: [&str; 4] = [
    "config.usage.dashboard.input-no-cache",
    "config.usage.dashboard.cache-read",
    "config.usage.dashboard.price-cached-write",
    "config.usage.table.output",
];

fn group() -> Div {
    div().flex().items_center().min_w_0().gap(px(8.))
}

fn label(key: &str) -> Div {
    div().text_size(px(12.)).text_color(muted()).child(u(key))
}

fn field(key: &str, input: &Entity<input::TextInput>, invalid: bool, w: &Window, cx: &App) -> Div {
    let tone = if invalid {
        general::colors().danger
    } else if input.focus_handle(cx).is_focused(w) {
        general::colors().link
    } else {
        general::colors().outline
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(label(key))
        .child(
            div()
                .w_full()
                .h(px(30.))
                .rounded(general::edge(6.))
                .border_1()
                .border_color(gpui::rgb(tone))
                .bg(rgb(0xffffff))
                .child(input.clone()),
        )
}

fn rate_values(row: &husage::PriceVersion) -> [String; 4] {
    [
        row.input.to_string(),
        row.cached.to_string(),
        row.cached_write
            .map_or_else(|| "—".into(), |n| n.to_string()),
        row.output.to_string(),
    ]
}

fn effective(row: &husage::PriceVersion) -> String {
    if row.effective_from.is_empty() {
        u("config.usage.dashboard.price-always")
    } else {
        row.effective_from.clone()
    }
}

fn value(id: usize, text: String) -> Stateful<Div> {
    div()
        .id(("usage-price-cell", id))
        .debug_selector(move || format!("price-value-{id}"))
        .min_w_0()
        .text_ellipsis()
        .child(text.clone())
        .tooltip(move |_, cx| {
            cx.new(|_| crate::panel_chrome::Tooltip(text.clone().into()))
                .into()
        })
}

impl Usage {
    pub(super) fn price_notice(&self) -> Option<Stateful<Div>> {
        let message = self
            .price_save_error
            .clone()
            .or_else(|| Self::price_error_message(self.price_errors))?;
        Some(
            div()
                .id("price-error")
                .role(Role::Alert)
                .debug_selector(|| "price-error".into())
                .text_size(px(13.))
                .text_color(gpui::rgb(general::colors().danger))
                .child(platform_win::locale::tr_error(&message)),
        )
    }

    fn price_editor(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let errors = self.price_errors;
        let invalid_key = errors.duplicate;
        let enabled = !self.jobs.busy();
        let model = field(
            "config.usage.dashboard.model",
            &self.price_model,
            invalid_key || errors.model,
            w,
            cx,
        );
        let date = field(
            "config.usage.dashboard.price-effective",
            &self.price_effective,
            invalid_key || errors.effective,
            w,
            cx,
        );
        let rates = [
            (&self.price_input, errors.input),
            (&self.price_cached, errors.cached),
            (&self.price_write, errors.write),
            (&self.price_output, errors.output),
        ];
        let fields = RATES
            .into_iter()
            .zip(rates)
            .map(|(key, (input, error))| field(key, input, error, w, cx));
        let actions = group()
            .w_full()
            .justify_end()
            .flex_wrap()
            .child(
                button(
                    "usage-price-save",
                    u("config.usage.dashboard.price-save"),
                    true,
                    enabled,
                )
                .when(enabled, |d| {
                    d.on_click(cx.listener(|this, _, w, cx| this.save_price_form(w, cx)))
                }),
            )
            .child(
                button("usage-price-cancel", tr("取消").to_owned(), false, enabled)
                    .when(enabled, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.cancel_price_form(cx)))
                    }),
            );
        let editor = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .bg(gpui::rgb(general::colors().raised))
            .rounded(general::edge(8.));
        if self.jobs.active() == Some(Operation::Prices) {
            return editor
                .min_h(px(170.))
                .items_center()
                .justify_center()
                .child(u("config.usage.dashboard.price-saving"));
        }
        editor
            .child(group().child(model).child(date))
            .child(group().items_end().children(fields))
            .child(actions)
            .children(self.price_notice())
    }

    pub(super) fn ask_price_removal(
        &mut self,
        target: husage::PriceVersion,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.price_receipt.clear();
        self.price_save_error = None;
        self.price_removal = Some(target);
        self.price_delete_return = None;
        w.focus(&self.price_cancel_focus, cx);
        cx.notify();
    }

    fn cancel_price_removal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.price_removal.take() else {
            return;
        };
        if self.price_editing.is_some() {
            w.focus(&self.price_input.focus_handle(cx), cx);
        } else {
            self.price_delete_return = self.prices.iter().position(|row| row == &target);
            w.focus(&self.price_cancel_focus, cx);
        }
        cx.notify();
    }

    fn removal_prompt(&self, row: &husage::PriceVersion, cx: &Context<Self>) -> Div {
        let target = row.clone();
        let enabled = !self.jobs.busy();
        let name = row.model.clone();
        group()
            .w_full()
            .flex_wrap()
            .p(px(8.))
            .rounded(general::edge(6.))
            .bg(gpui::rgb(general::colors().danger_soft))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.cancel_price_removal(w, cx),
                    "enter" | "space" if event.is_held => {}
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .id("price-remove-name")
                    .text_ellipsis()
                    .child(name.clone())
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::panel_chrome::Tooltip(name.clone().into()))
                            .into()
                    }),
            )
            .child(div().flex_none().child(effective(row)))
            .child(
                button("price-remove-cancel", tr("取消").into(), false, true)
                    .track_focus(&self.price_cancel_focus)
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, w, cx| {
                        if event.click_count() <= 1 {
                            this.cancel_price_removal(w, cx);
                        }
                    })),
            )
            .child(
                button(
                    "price-remove-confirm",
                    pick("确认删除", "Confirm deletion", "確認刪除").into(),
                    false,
                    enabled,
                )
                .text_color(gpui::rgb(general::colors().danger))
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        // The first click replaced a row in place. A second
                        // click at that point must not authorize a deletion.
                        if event.click_count() > 1
                            || this.jobs.busy()
                            || this.price_removal.as_ref() != Some(&target)
                        {
                            return;
                        }
                        this.price_removal = None;
                        let Some(index) = this.prices.iter().position(|p| p == &target) else {
                            this.price_save_error = Some(Self::price_conflict());
                            cx.notify();
                            return;
                        };
                        let mut next = this.prices.clone();
                        next.remove(index);
                        this.commit_prices(next, cx);
                    }))
                }),
            )
    }

    fn price_actions(&self, i: usize, enabled: bool, cx: &Context<Self>) -> Div {
        let target = self.prices[i].clone();
        group()
            .flex_none()
            .w(px(276.))
            .justify_end()
            .gap(px(4.))
            .child(
                button(("usage-price-edit", i), tr("编辑").into(), false, enabled).when(
                    enabled,
                    |d| {
                        d.on_click(cx.listener(move |this, _, w, cx| {
                            this.open_price_form(Some(i), None, w, cx)
                        }))
                    },
                ),
            )
            .child(
                button(("usage-price-delete", i), tr("删除").into(), false, enabled).when(
                    enabled,
                    |d| {
                        d.text_color(gpui::rgb(general::colors().danger))
                            .when(self.price_delete_return == Some(i), |d| {
                                d.track_focus(&self.price_cancel_focus)
                            })
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if event.click_count() > 1
                                    || this.jobs.busy()
                                    || this.price_editing.is_some()
                                    || this.price_removal.is_some()
                                    || this.prices.get(i) != Some(&target)
                                {
                                    return;
                                }
                                this.ask_price_removal(target.clone(), w, cx);
                            }))
                    },
                ),
            )
            .child(
                button(
                    ("usage-price-add", i),
                    u("config.usage.dashboard.price-add-version"),
                    false,
                    enabled,
                )
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        let model = this.prices.get(i).map(|r| r.model.clone());
                        this.open_price_form(None, model, w, cx);
                    }))
                }),
            )
    }

    pub(super) fn price_table(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let narrow = Self::content_width(w) < px(964.);
        let enabled =
            !self.jobs.busy() && self.price_editing.is_none() && self.price_removal.is_none();
        let mut table = div().flex().flex_col().gap(px(4.)).w_full().min_w_0();
        if !narrow && !self.prices.is_empty() {
            table = table.child(
                group()
                    .min_h(px(32.))
                    .child(label("config.usage.dashboard.model").flex_1().min_w_0())
                    .child(label("config.usage.dashboard.price-effective").w(px(104.)))
                    .child(
                        group()
                            .w(px(372.))
                            .children(RATES.map(|key| label(key).flex_1().min_w_0().text_right())),
                    )
                    .child(div().w(px(276.))),
            );
        }
        for (i, row) in self.prices.iter().enumerate() {
            if self.price_removal.as_ref() == Some(row) {
                table = table.child(self.removal_prompt(row, cx));
                continue;
            }
            if self.price_editing == Some(i) {
                table = table.child(self.price_editor(w, cx));
                continue;
            }
            let actions = self.price_actions(i, enabled, cx);
            let name = value(i * 8, row.model.clone())
                .flex_1()
                .font_weight(gpui::FontWeight::SEMIBOLD);
            let date = value(i * 8 + 1, effective(row))
                .w(px(104.))
                .text_color(muted());
            let rates = group()
                .when(narrow, |d| d.w_full())
                .when(!narrow, |d| d.w(px(372.)))
                .children(rate_values(row).into_iter().enumerate().map(|(k, text)| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .when(narrow, |d| d.child(label(RATES[k])))
                        .child(value(i * 8 + 2 + k, text))
                }));
            let row = group()
                .id(("usage-price-row", i))
                .w_full()
                .py(px(4.))
                .border_t_1()
                .border_color(line())
                .text_size(px(12.))
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|d| d.bg(rgb(0xe3edf7))).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.open_price_form(Some(i), None, w, cx)
                        }),
                    )
                });
            table = table.child(if narrow {
                row.flex_col()
                    .child(group().w_full().child(name).child(date).child(actions))
                    .child(rates)
            } else {
                row.child(name).child(date).child(rates).child(actions)
            });
        }
        if self.price_editing == Some(usize::MAX) {
            table = table.child(self.price_editor(w, cx));
        }
        table
    }
}
