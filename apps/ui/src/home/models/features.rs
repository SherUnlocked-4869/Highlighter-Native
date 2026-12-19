use super::*;

const FEATURES: [(&str, &str, &str); 5] = [
    ("chat", "默认对话模型", "用于图片理解，模型需支持图像输入"),
    (
        "translation",
        "翻译模型",
        "未分配默认对话模型时，也是图片理解的候选模型",
    ),
    ("ocr-translate", "截图 OCR 翻译", "截图识别文字后调用翻译"),
    ("toolbar:translate", "划词翻译", "划词工具栏“翻译”按钮"),
    ("toolbar:explain", "划词解释", "划词工具栏“解释”按钮"),
];

pub(super) struct Features {
    providers: Vec<Provider>,
    rows: Vec<Assignment>,
    labels: Vec<(String, Caption)>,
}

pub(super) fn available(model: &Model, feature: &str) -> bool {
    model.supports(feature)
}

fn provider_label(p: &Provider) -> String {
    if p.enabled {
        p.name.clone()
    } else {
        platform_win::tr_format!("{}（已停用）", "{} (disabled)", "{}（已停用）", p.name)
    }
}
// Repair only existing assignments when a provider or model is deleted.
// New choices stay in the feature draft until that tab's own save button is used.
pub(super) fn repair(providers: &[Provider], assignments: &mut Vec<Assignment>) {
    assignments.retain_mut(|assignment| {
        let current = providers.iter().find(|p| p.id == assignment.provider_id);
        if current.is_some_and(|p| {
            p.models
                .iter()
                .any(|m| m.id == assignment.model && available(m, &assignment.feature))
        }) {
            return true;
        }
        for provider in current.into_iter().chain(providers) {
            if let Some(model) = provider
                .models
                .iter()
                .find(|m| available(m, &assignment.feature))
            {
                assignment.provider_id.clone_from(&provider.id);
                assignment.model.clone_from(&model.id);
                return true;
            }
        }
        false
    });
}

// The same draft can remain open across a language change. Translate the
// built-in labels at render time and keep custom names exactly as entered.
pub(super) enum Caption {
    BuiltIn(&'static str, &'static str),
    Custom(String),
}
impl Caption {
    pub(super) fn name(&self) -> gpui::SharedString {
        match self {
            Self::BuiltIn(name, _) => tr(*name).into(),
            Self::Custom(name) => {
                platform_win::tr_format!("划词 · {name}", "Selection · {name}", "劃詞 · {name}")
                    .into()
            }
        }
    }

    pub(super) fn hint(&self) -> gpui::SharedString {
        match self {
            Self::BuiltIn(_, hint) => tr(*hint).into(),
            Self::Custom(name) => platform_win::tr_format!(
                "自定义划词功能“{name}”",
                "Custom selection action “{name}”",
                "自訂劃詞功能「{name}」"
            )
            .into(),
        }
    }
}

pub(super) fn labels() -> Result<Vec<(String, Caption)>, String> {
    let mut labels: Vec<_> = FEATURES
        .into_iter()
        .map(|(key, label, desc)| (key.to_owned(), Caption::BuiltIn(label, desc)))
        .collect();
    let settings = ai::toolbar()?;
    labels.extend(
        settings
            .custom
            .iter()
            .map(|action| (action.feature(), Caption::Custom(action.name.clone()))),
    );
    Ok(labels)
}

impl Models {
    pub(super) fn open_features(&mut self, cx: &App) -> Result<(), String> {
        let providers = self.providers(cx)?;
        let mut previous = self
            .assignments
            .as_ref()
            .unwrap_or(&self.saved.assignments)
            .clone();
        self.follow_renames(&providers, &mut previous);
        let labels = labels()?;
        let rows = labels
            .iter()
            .map(|(feature, _)| {
                let selected = previous.iter().find(|a| a.feature == *feature).or_else(|| {
                    if feature.starts_with("custom:") {
                        previous.iter().find(|a| a.feature == "toolbar:explain")
                    } else {
                        None
                    }
                });
                let provider = selected
                    .and_then(|a| providers.iter().find(|p| p.id == a.provider_id))
                    .unwrap_or(&providers[0]);
                let mut options = provider.models.iter().filter(|m| available(m, feature));
                let model = options
                    .clone()
                    .find(|m| selected.is_some_and(|a| a.model == m.id))
                    .or_else(|| options.next());
                Assignment {
                    feature: feature.to_owned(),
                    provider_id: provider.id.clone(),
                    model: model.map(|m| m.id.clone()).unwrap_or_default(),
                }
            })
            .collect();
        self.features = Some(Features {
            providers,
            rows,
            labels,
        });
        Ok(())
    }

    fn save_features(&mut self) -> Result<(), String> {
        let Some(features) = &self.features else {
            return Ok(());
        };
        let mut next = self.saved.clone();
        for (i, row) in features.rows.iter().enumerate() {
            if row.model.is_empty() {
                return Err(platform_win::tr_format!(
                    "“{}”没有可用模型，请更换供应商",
                    "No model available for “{}”. Choose another provider.",
                    "「{}」沒有可用模型，請更換供應商",
                    features.labels[i].1.name()
                ));
            }
            let committed = next.providers.iter().find(|p| p.id == row.provider_id);
            let draft = features.providers.iter().find(|p| p.id == row.provider_id);
            if !committed.zip(draft).is_some_and(|(p, d)| {
                p.base_url == d.base_url
                    && p.protocol == d.protocol
                    && p.connection.request_path == d.connection.request_path
                    && p.models.iter().any(|m| m.id == row.model)
            }) {
                return Err("请先保存供应商配置，再保存功能模型".into());
            }
            if let Some(old) = next
                .assignments
                .iter_mut()
                .find(|a| a.feature == row.feature)
            {
                old.clone_from(row);
            } else {
                next.assignments.push(row.clone());
            }
        }
        self.saved = ai::save_models(&next)?;
        self.assignments = None;
        Ok(())
    }
}

impl Features {
    pub(super) fn view(
        &self,
        dirty: bool,
        picker: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> Div {
        let provider_choices: Vec<(Option<String>, String)> = self
            .providers
            .iter()
            .map(|provider| (Some(provider.id.clone()), provider_label(provider)))
            .collect();
        let mut table = panel()
            .p_3()
            .child(bold("AI 功能列表"))
            .child(note("划词功能包含内置功能与自定义划词功能"));
        for (i, row) in self.rows.iter().enumerate() {
            let (_, caption) = &self.labels[i];
            let Some(provider) = self.providers.iter().find(|p| p.id == row.provider_id) else {
                continue;
            };
            let model = provider
                .models
                .iter()
                .find(|m| m.id == row.model)
                .map(|m| {
                    if m.name.is_empty() {
                        m.id.clone()
                    } else {
                        m.name.clone()
                    }
                })
                .unwrap_or_else(|| tr("该供应商无适用模型").to_owned());
            let model_options: Vec<(Option<String>, String)> = provider
                .models
                .iter()
                .filter(|model| available(model, &row.feature))
                .map(|model| {
                    let label = if model.name.is_empty() {
                        model.id.clone()
                    } else {
                        model.name.clone()
                    };
                    (Some(model.id.clone()), label)
                })
                .collect();
            let model_keys: Vec<String> = model_options
                .iter()
                .filter_map(|(key, _)| key.clone())
                .collect();
            let provider_options = provider_choices.clone();
            table = table.child(
                line()
                    .border_t_1()
                    .border_color(rgb(0xe7ecf2))
                    .pt(px(10.))
                    .child(
                        stack()
                            .w(gpui::relative(0.36))
                            .gap(px(2.))
                            .child(bold(caption.name()))
                            .child(note(caption.hint())),
                    )
                    .child(
                        picker
                            .button(
                                format!("feature-provider-{i}"),
                                tr("供应商").to_owned(),
                                provider_label(provider),
                                180.,
                                true,
                                Some(row.provider_id.clone()),
                                move || provider_options,
                                move |this, key, _w, cx| {
                                    let Some(provider_id) = key else {
                                        return;
                                    };
                                    let rows = {
                                        let Some(features) = this.features.as_mut() else {
                                            return;
                                        };
                                        let Some(row) = features.rows.get_mut(i) else {
                                            return;
                                        };
                                        let Some(provider) = features
                                            .providers
                                            .iter()
                                            .find(|provider| provider.id == provider_id)
                                        else {
                                            return;
                                        };
                                        row.provider_id = provider_id;
                                        row.model = provider
                                            .models
                                            .iter()
                                            .find(|model| available(model, &row.feature))
                                            .map(|model| model.id.clone())
                                            .unwrap_or_default();
                                        features.rows.clone()
                                    };
                                    this.assignments = Some(rows);
                                    this.notice.clear();
                                    cx.notify();
                                },
                                cx,
                            )
                            .flex_1(),
                    )
                    .child(
                        picker
                            .button(
                                format!("feature-model-{i}"),
                                tr("模型").to_owned(),
                                model,
                                180.,
                                !model_options.is_empty(),
                                Some(row.model.clone()),
                                move || model_options,
                                move |this, key, _w, cx| {
                                    let Some(model) =
                                        key.filter(|model| model_keys.contains(model))
                                    else {
                                        return;
                                    };
                                    let rows = {
                                        let Some(features) = this.features.as_mut() else {
                                            return;
                                        };
                                        let Some(row) = features.rows.get_mut(i) else {
                                            return;
                                        };
                                        row.model = model;
                                        features.rows.clone()
                                    };
                                    this.assignments = Some(rows);
                                    this.notice.clear();
                                    cx.notify();
                                },
                                cx,
                            )
                            .flex_1(),
                    ),
            );
        }
        stack()
            .child(bold("功能模型"))
            .child(note(
                "为每个 AI 功能单独指定供应商，模型选项来自该供应商的模型目录。",
            ))
            .child(table)
            .child(
                line().justify_end().child(
                    control(
                        "save-features",
                        if dirty {
                            "保存功能模型（有未保存更改）"
                        } else {
                            "保存功能模型"
                        },
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let result = this.save_features();
                        this.report_save(result, "功能模型已保存", cx);
                        cx.notify();
                    })),
                ),
            )
    }
}
