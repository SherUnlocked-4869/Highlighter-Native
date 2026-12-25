use super::*;
use dialog::Dialog;

struct Choice {
    feature: String,
    caption: features::Caption,
    selected: bool,
    model: Option<usize>,
}

pub(crate) struct Guide {
    provider: Provider,
    rows: Vec<Choice>,
    focus: FocusHandle,
    error: String,
    notice: String,
}

impl Models {
    pub(super) fn guide_plan(
        &mut self,
        provider: Provider,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let labels = match features::labels() {
            Ok(labels) => labels,
            Err(reason) => {
                self.notice.push_str(&platform_win::tr_format!(
                    "。暂时无法分配功能。{reason}",
                    ". Cannot assign features yet. {reason}",
                    "。暫時無法分配功能。{reason}"
                ));
                return;
            }
        };
        let rows = labels
            .into_iter()
            .map(|(feature, caption)| {
                let model = provider
                    .models
                    .iter()
                    .position(|m| features::available(m, &feature));
                Choice {
                    feature,
                    caption,
                    // Never replace existing assignments by accepting a pre-checked list.
                    selected: false,
                    model,
                }
            })
            .collect();
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        self.dialog = Some(Dialog::Plan(Guide {
            provider,
            rows,
            focus,
            error: String::new(),
            notice: self.notice.clone(),
        }));
    }

    fn apply_plan(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Plan(guide)) = &mut self.dialog else {
            return;
        };
        let choices: Vec<_> = guide
            .rows
            .iter()
            .filter(|row| row.selected)
            .filter_map(|row| {
                Some(Assignment {
                    feature: row.feature.clone(),
                    provider_id: guide.provider.id.clone(),
                    model: guide.provider.models.get(row.model?)?.id.clone(),
                })
            })
            .collect();
        // The provider is already saved. Only checked assignments are
        // committed here, independently of any other unsaved tab edits.
        let merge = |assignments: &mut Vec<Assignment>| {
            for choice in &choices {
                if let Some(old) = assignments.iter_mut().find(|a| a.feature == choice.feature) {
                    old.clone_from(choice);
                } else {
                    assignments.push(choice.clone());
                }
            }
        };
        if !choices.is_empty() {
            let mut next = self.saved.clone();
            merge(&mut next.assignments);
            match ai::save_models(&next) {
                Ok(saved) => self.saved = saved,
                Err(error) => {
                    guide.error = error;
                    cx.notify();
                    return;
                }
            }
            if let Some(draft) = &mut self.assignments {
                merge(draft);
            }
            self.notice = "功能模型已更新".into();
        }
        self.dialog = None;
        cx.notify();
    }
}

impl Guide {
    pub(super) fn view(
        &self,
        w: &Window,
        picker: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> (String, Div) {
        let mut rows = stack()
            .id("plan-features")
            .max_h((w.viewport_size().height - px(276.)).max(px(80.)))
            .overflow_y_scroll()
            .gap(px(0.));
        for (i, row) in self.rows.iter().enumerate() {
            let allowed_models: Vec<usize> = self
                .provider
                .models
                .iter()
                .enumerate()
                .filter(|(_, model)| features::available(model, &row.feature))
                .map(|(index, _)| index)
                .collect();
            let model_options: Vec<(Option<String>, String)> = allowed_models
                .iter()
                .map(|index| {
                    (
                        Some(index.to_string()),
                        self.provider.models[*index].name.clone(),
                    )
                })
                .collect();
            let label = row
                .model
                .map(|j| self.provider.models[j].name.clone())
                .unwrap_or_else(|| tr("无兼容模型").to_owned());
            let toggle = line()
                .id(("plan-choose", i))
                .role(Role::Button)
                .aria_label(row.caption.name())
                .aria_toggled(if row.selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .flex_1()
                .child(
                    div()
                        .size(px(17.))
                        .rounded_sm()
                        .border_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_color(rgb(0xc0d0e1))
                        .when(row.selected, |v| {
                            v.bg(rgb(0x155fb0)).text_color(rgb(0xffffff)).child("✓")
                        }),
                )
                .child(
                    stack()
                        .gap(px(2.))
                        .flex_1()
                        .child(bold(row.caption.name()).text_ellipsis())
                        .child(note(row.caption.hint()).text_ellipsis()),
                )
                .when(row.model.is_some(), |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Dialog::Plan(guide)) = &mut this.dialog {
                                guide.rows[i].selected = !guide.rows[i].selected;
                                cx.notify();
                            }
                        }))
                });
            rows = rows.child(
                line()
                    .py_2()
                    .pr_2()
                    .border_b_1()
                    .border_color(rgb(0xe6edf4))
                    .child(toggle)
                    .child(
                        picker
                            .button(
                                format!("plan-model-{i}"),
                                tr("选择模型").to_owned(),
                                label,
                                180.,
                                row.model.is_some(),
                                row.model.map(|model| model.to_string()),
                                move || model_options,
                                move |this, key, _w, cx| {
                                    let Some(model) = key
                                        .and_then(|key| key.parse::<usize>().ok())
                                        .filter(|model| allowed_models.contains(model))
                                    else {
                                        return;
                                    };
                                    let Some(Dialog::Plan(guide)) = this.dialog.as_mut() else {
                                        return;
                                    };
                                    let Some(row) = guide.rows.get_mut(i) else {
                                        return;
                                    };
                                    row.model = Some(model);
                                    cx.notify();
                                },
                                cx,
                            )
                            .w(gpui::relative(0.42)),
                    ),
            );
        }
        let body = stack()
            .child(
                note(self.notice.clone()).text_color(rgb(if self.provider.models_verified {
                    0x21673a
                } else {
                    0x965415
                })),
            )
            .child(note(
                "勾选要使用该套餐的功能并选择模型。未勾选的功能保持原配置，也可以直接跳过。",
            ))
            .child(rows)
            .child(note("Coding Plan 有额度窗口限制，建议只把常用功能切过来。"))
            .when(!self.error.is_empty(), |v| {
                v.child(note(platform_win::locale::tr_error(&self.error)).text_color(rgb(0xb33d31)))
            })
            .child(
                line()
                    .justify_end()
                    .child(
                        control("plan-skip", "跳过", false)
                            .track_focus(&self.focus)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        control("plan-apply", "应用功能模型", true)
                            .on_click(cx.listener(|this, _, _, cx| this.apply_plan(cx))),
                    ),
            );
        (
            platform_win::tr_format!(
                "把功能切换到 {}？",
                "Switch features to {}?",
                "將功能切換到 {}？",
                self.provider.name
            ),
            body,
        )
    }
}
