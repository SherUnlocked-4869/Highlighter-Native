use super::*;
use crate::ai::image_translate as image;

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
        if assignment.feature == image::FEATURE {
            if !image::valid_choice(providers, assignment) {
                *assignment = image::unassigned();
            }
            return true;
        }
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
        // Keep image routing out of the provider setup wizard: its checked
        // suggestions should never change a screenshot destination.
        let mut labels = labels()?;
        labels.insert(
            3,
            (
                image::FEATURE.into(),
                Caption::BuiltIn(
                    "图片翻译",
                    "默认 bilibili 35B。其他模型请先在供应商中开启「支持图片输入」。",
                ),
            ),
        );
        let rows = labels
            .iter()
            .map(|(feature, _)| {
                if feature == image::FEATURE {
                    let prior = self
                        .image_draft
                        .as_ref()
                        .map(std::slice::from_ref)
                        .unwrap_or(&self.saved.assignments);
                    return image::assignment(&providers, prior);
                }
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

    fn changed_feature(&mut self, index: usize) {
        let Some(features) = &self.features else {
            return;
        };
        let Some(row) = features.rows.get(index) else {
            return;
        };
        if row.feature == image::FEATURE {
            self.image_draft = Some(row.clone());
        } else {
            self.assignments = Some(features.rows.clone());
        }
        self.notice.clear();
    }

    fn save_features(&mut self) -> Result<(), String> {
        let Some(features) = &self.features else {
            return Ok(());
        };
        let next = features.merged(
            &self.saved,
            self.assignments.is_some(),
            self.image_draft.as_ref(),
        )?;
        self.saved = ai::save_models(&next)?;
        self.assignments = None;
        self.image_draft = None;
        Ok(())
    }
}

impl Features {
    fn merged(
        &self,
        saved: &ModelSettings,
        text_edited: bool,
        image_draft: Option<&Assignment>,
    ) -> Result<ModelSettings, String> {
        let mut next = saved.clone();
        for (i, row) in self.rows.iter().enumerate() {
            // Do not create or rewrite chat/OCR/custom defaults when only
            // switching image translation, even with a vision-only catalog.
            if row.feature == image::FEATURE {
                let Some(draft) = image_draft else { continue };
                if draft != row || !image::valid_choice(&next.providers, row) {
                    return Err("请先保存供应商配置，再保存功能模型".into());
                }
            } else if image_draft.is_some() && !text_edited {
                continue;
            }
            if row.feature == image::FEATURE && row.provider_id.is_empty() {
                next.assignments.retain(|a| a.feature != image::FEATURE);
                next.assignments.push(image::unassigned());
                continue;
            }
            if row.model.is_empty() {
                return Err(platform_win::tr_format!(
                    "“{}”没有可用模型，请更换供应商",
                    "No model available for “{}”. Choose another provider.",
                    "「{}」沒有可用模型，請更換供應商",
                    self.labels[i].1.name()
                ));
            }
            let committed = next.providers.iter().find(|p| p.id == row.provider_id);
            let draft = self.providers.iter().find(|p| p.id == row.provider_id);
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
        Ok(next)
    }
}

fn choose_provider(providers: &[Provider], row: &mut Assignment, id: String) -> bool {
    if row.feature == image::FEATURE && row.provider_id == id {
        return false;
    }
    if row.feature == image::FEATURE && id.is_empty() {
        *row = image::unassigned();
        return true;
    }
    let Some(p) = providers.iter().find(|p| p.id == id) else {
        return false;
    };
    let candidate = if row.feature == image::FEATURE {
        p.models
            .iter()
            .filter(|m| image::available(p, m))
            .min_by_key(|m| !m.id.eq_ignore_ascii_case(image::DEFAULT_MODEL))
    } else {
        p.models.iter().find(|m| available(m, &row.feature))
    };
    row.provider_id = id;
    row.model = candidate.map(|m| m.id.clone()).unwrap_or_default();
    true
}

#[test]
fn image_only_save_leaves_text_defaults_and_existing_ocr_assignments_untouched() {
    let saved = ModelSettings::default();
    let mut image_row = image::assignment(&saved.providers, &saved.assignments);
    image_row.model = "Index-Translate-9B".into();
    let mut features = Features {
        providers: saved.providers.clone(),
        rows: vec![
            Assignment {
                feature: "chat".into(),
                ..Default::default()
            },
            Assignment {
                feature: "ocr-translate".into(),
                provider_id: image_row.provider_id.clone(),
                model: image::DEFAULT_MODEL.into(),
            },
            image_row.clone(),
        ],
        labels: Vec::new(),
    };
    let next = features.merged(&saved, false, Some(&image_row)).unwrap();
    assert_eq!(
        image::assignment(&next.providers, &next.assignments).model,
        "Index-Translate-9B"
    );
    assert!(next.assignments.starts_with(&saved.assignments));
    assert_eq!(next.assignments.len(), saved.assignments.len() + 1);
    let unchanged = next.clone();
    features.rows[2] = image::unassigned();
    assert!(features.merged(&next, false, Some(&image_row)).is_err());
    let off = features
        .merged(&next, false, Some(&image::unassigned()))
        .unwrap();
    assert!(
        image::assignment(&off.providers, &off.assignments)
            .provider_id
            .is_empty()
    );
    assert!(next == unchanged);
}

#[test]
fn image_assignment_survives_unrelated_changes_and_never_fails_over() {
    let mut settings = ModelSettings::default();
    let mut row = image::assignment(&settings.providers, &settings.assignments);
    assert_eq!(row.model, image::DEFAULT_MODEL);
    settings.providers.push(Provider {
        id: "local".into(),
        models: vec![
            Model {
                id: "text-only".into(),
                ..Default::default()
            },
            Model {
                id: "vision".into(),
                capabilities: ai::ModelCapabilities {
                    vision: Some(true),
                    ..Default::default()
                },
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    assert!(choose_provider(
        &settings.providers,
        &mut row,
        "local".into()
    ));
    assert_eq!(row.model, "vision");
    settings.assignments.push(row);
    repair(&settings.providers, &mut settings.assignments);
    assert_eq!(
        image::assignment(&settings.providers, &settings.assignments).model,
        "vision"
    );
    settings.providers.pop();
    repair(&settings.providers, &mut settings.assignments);
    assert!(
        image::assignment(&settings.providers, &settings.assignments)
            .model
            .is_empty()
    );
    assert!(
        settings
            .assignments
            .iter()
            .any(|a| a.feature == "ocr-translate" && a.provider_id == "deepseek")
    );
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
            let direct = row.feature == image::FEATURE;
            let provider = self.providers.iter().find(|p| p.id == row.provider_id);
            let models = provider.into_iter().flat_map(|p| &p.models);
            let model = models
                .clone()
                .find(|m| m.id == row.model)
                .map(|m| {
                    if m.name.is_empty() {
                        m.id.clone()
                    } else {
                        m.name.clone()
                    }
                })
                .unwrap_or_else(|| {
                    tr(if direct && provider.is_none() {
                        "未配置"
                    } else {
                        "该供应商无适用模型"
                    })
                    .to_owned()
                });
            let model_options: Vec<(Option<String>, String)> = models
                .filter(|model| {
                    if direct {
                        provider.is_some_and(|p| image::available(p, model))
                    } else {
                        available(model, &row.feature)
                    }
                })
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
            let provider_options = if direct {
                std::iter::once((Some(String::new()), tr("未配置").to_owned()))
                    .chain(
                        self.providers
                            .iter()
                            .filter(|p| p.models.iter().any(|m| image::available(p, m)))
                            .map(|p| (Some(p.id.clone()), provider_label(p))),
                    )
                    .collect()
            } else {
                provider_choices.clone()
            };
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
                                provider
                                    .map(provider_label)
                                    .unwrap_or_else(|| tr("未配置").to_owned()),
                                180.,
                                true,
                                Some(row.provider_id.clone()),
                                move || provider_options,
                                move |this, key, _w, cx| {
                                    let Some(provider_id) = key else {
                                        return;
                                    };
                                    {
                                        let Some(features) = this.features.as_mut() else {
                                            return;
                                        };
                                        let Some(row) = features.rows.get_mut(i) else {
                                            return;
                                        };
                                        if !choose_provider(&features.providers, row, provider_id) {
                                            return;
                                        }
                                    }
                                    this.changed_feature(i);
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
                                    {
                                        let Some(features) = this.features.as_mut() else {
                                            return;
                                        };
                                        let Some(row) = features.rows.get_mut(i) else {
                                            return;
                                        };
                                        row.model = model;
                                    }
                                    this.changed_feature(i);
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
