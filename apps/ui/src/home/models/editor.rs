use super::*;

fn normalized(url: &str) -> Result<String, String> {
    Ok(ai::endpoint(url)?.as_str().trim_end_matches('/').to_owned())
}

fn headers(text: &str) -> Result<BTreeMap<String, String>, String> {
    const INVALID: &str = "请求头格式无效。请检查名称、值、重复项和凭据字段。";
    let mut names = HashSet::new();
    let mut headers = BTreeMap::new();
    for line in text.lines().filter(|s| !s.trim().is_empty()) {
        let (name, val) = line.split_once(':').ok_or(INVALID)?;
        let (name, val) = (name.trim(), val.trim());
        if headers.len() == 10
            || !ai::valid_header(name, val)
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(INVALID.into());
        }
        headers.insert(name.to_owned(), val.to_owned());
    }
    Ok(headers)
}

fn defaults(url: &str) -> &'static [(&'static str, &'static str)] {
    let url = url.to_ascii_lowercase();
    if url.contains("deepseek") {
        &[("deepseek-v4-flash", "DeepSeek V4 Flash")]
    } else if url.contains("openai.com") || url.contains("api.openai") {
        &[
            ("gpt-4o-mini", "GPT-4o mini"),
            ("gpt-4o", "GPT-4o"),
            ("gpt-4.1", "GPT-4.1"),
        ]
    } else {
        &[]
    }
}

impl Card {
    pub(super) fn status(&self, cx: &App) -> (&'static str, u32) {
        let (enabled, url, key, any) = match &self.editor {
            Some(editor) => {
                let url = value(&editor.url, cx);
                let retained =
                    self.base.has_api_key && normalized(url) == normalized(&self.base.base_url);
                (
                    editor.enabled,
                    url,
                    retained || !value(&editor.key, cx).is_empty(),
                    editor
                        .models
                        .iter()
                        .any(|row| !value(&row.id, cx).is_empty()),
                )
            }
            None => (
                self.base.enabled,
                self.base.base_url.as_str(),
                self.base.has_api_key,
                !self.base.models.is_empty(),
            ),
        };
        if !enabled {
            ("已停用", 0x98a4b3)
        } else if url.is_empty() || !any {
            ("未完成配置", 0x98a4b3)
        } else if !key && !ai::endpoint(url).is_ok_and(|url| ai::local(&url)) {
            ("未配置 API 密钥", 0xcb8524)
        } else {
            ("已启用", 0x199361)
        }
    }
}

struct ModelRow {
    id: Field,
    name: Field,
    capabilities: ai::ModelCapabilities,
    vision: FocusHandle,
    details: bool,
}
impl ModelRow {
    fn new(model: &Model, w: &mut Window, cx: &mut Context<Models>) -> Self {
        let id = field("模型 ID", "模型 ID", &model.id, w, cx);
        let name = field("模型显示名称", "显示名称", &model.name, w, cx);
        for input in [&id, &name] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        Self {
            id,
            name,
            capabilities: model.capabilities.clone(),
            vision: cx.focus_handle().tab_stop(true),
            details: false,
        }
    }
    fn read(&self, cx: &App) -> Model {
        let id = value(&self.id, cx);
        let name = value(&self.name, cx);
        Model {
            id: id.to_owned(),
            name: if name.is_empty() { id } else { name }.to_owned(),
            capabilities: self.capabilities.clone(),
        }
    }
}

pub(super) struct Editor {
    pub(super) name: Field,
    pub(super) url: Field,
    pub(super) key: Field,
    headers: Field,
    enabled: bool,
    protocol: usize,
    advanced: bool,
    models: Vec<ModelRow>,
    selected: String,
    pending: Option<bool>,
    pub(super) models_verified: bool,
    preset_id: String,
    pub(super) feedback: String,
}

impl Editor {
    pub(super) fn new(base: &Provider, w: &mut Window, cx: &mut Context<Models>) -> Self {
        let name = field("显示名称", "例如：DeepSeek", &base.name, w, cx);
        let url = field(
            "API 地址",
            "https://api.example.com/v1",
            &base.base_url,
            w,
            cx,
        );
        let key = field(
            "API 密钥",
            if base.has_api_key {
                "已配置——输入新值可替换"
            } else {
                "sk-…"
            },
            "",
            w,
            cx,
        );
        key.update(cx, |f, _| f.set_password(true));
        let text = base
            .headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let headers = field("自定义请求头", "X-Title: Highlighter", &text, w, cx);
        headers.update(cx, |f, _| f.multiline(3));
        for input in [&name, &url, &key] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        Self {
            name,
            url,
            key,
            headers,
            enabled: base.enabled,
            protocol: usize::from(base.protocol == PROTOCOLS[1].0),
            advanced: false,
            models: base
                .models
                .iter()
                .map(|model| ModelRow::new(model, w, cx))
                .collect(),
            selected: String::new(),
            pending: None,
            models_verified: base.models_verified,
            preset_id: base.preset_id.clone(),
            feedback: String::new(),
        }
    }
    pub(super) fn read(&self, base: &Provider, cx: &App) -> Result<Provider, String> {
        let name = value(&self.name, cx);
        let url = value(&self.url, cx);
        let key = value(&self.key, cx);
        if name.is_empty() {
            return Err("供应商显示名称不能为空".into());
        }
        if url.is_empty() {
            return Err("API 地址不能为空".into());
        }
        if name.chars().count() > 100 || url.len() > 2048 || key.chars().count() > 512 {
            return Err("请将名称、API 地址和密钥分别限制在 100、2048、512 个字符以内".into());
        }
        let base_url = normalized(url)?;
        let same = normalized(&base.base_url).as_ref() == Ok(&base_url);
        if base.has_api_key && !same && key.is_empty() {
            return Err("API 地址已更改，请重新输入 API 密钥".into());
        }
        let mut ids = HashSet::new();
        let mut models = Vec::new();
        for row in &self.models {
            let model = row.read(cx);
            if model.id.is_empty() {
                if !model.name.is_empty() {
                    return Err("模型 ID 不能为空".into());
                }
                continue;
            }
            if !ids.insert(model.id.clone()) {
                return Err(platform_win::tr_format!(
                    "模型 ID 重复：{}",
                    "Duplicate model ID · {}",
                    "模型 ID 重複：{}",
                    model.id
                ));
            }
            models.push(model);
        }
        Ok(Provider {
            id: base.id.clone(),
            preset_id: self.preset_id.clone(),
            models_verified: !self.preset_id.is_empty()
                && self.models_verified
                && same
                && base.protocol == PROTOCOLS[self.protocol].0,
            name: name.to_owned(),
            base_url,
            protocol: PROTOCOLS[self.protocol].0.to_owned(),
            enabled: self.enabled,
            api_key: String::new(),
            has_api_key: base.has_api_key && same,
            headers: headers(value(&self.headers, cx))?,
            models,
        })
    }

    pub(super) fn has_rows(&self) -> bool { !self.models.is_empty() }

    pub(super) fn reveal(&mut self, target: &str, w: &mut Window, cx: &mut Context<Models>) {
        let field = match target {
            "API 地址" => Some(&self.url),
            "API 密钥" => Some(&self.key),
            "自定义请求头" => {
                self.advanced = true;
                Some(&self.headers)
            }
            "模型 ID" => self.models.first().map(|m| &m.id),
            "支持图像输入" => {
                if let Some(model) = self.models.first() { w.focus(&model.vision, cx); }
                None
            }
            _ => None,
        };
        if let Some(field) = field { w.focus(&field.focus_handle(cx), cx); }
    }

    pub(super) fn ids(&self, cx: &App) -> HashSet<String> {
        self.models
            .iter()
            .map(|row| value(&row.id, cx))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect()
    }
    pub(super) fn append(
        &mut self,
        models: impl IntoIterator<Item = Model>,
        w: &mut Window,
        cx: &mut Context<Models>,
    ) {
        self.models
            .retain(|row| !value(&row.id, cx).is_empty() || !value(&row.name, cx).is_empty());
        let mut existing = self.ids(cx);
        let count = self.models.len();
        for model in models {
            if self.models.len() == MAX_MODELS {
                break;
            }
            if existing.insert(model.id.clone()) {
                self.models.push(ModelRow::new(&model, w, cx));
            }
        }
        self.feedback = if count == MAX_MODELS {
            FULL.into()
        } else if count == self.models.len() {
            "没有新的模型可导入".into()
        } else {
            platform_win::tr_format!(
                "已导入 {} 个模型",
                "Imported {} models",
                "已匯入 {} 個模型",
                self.models.len() - count
            )
        };
    }

    fn model_row(
        &self,
        i: usize,
        j: usize,
        row: &ModelRow,
        hit: Option<&search::Highlight>,
        cx: &mut Context<Models>,
    ) -> Stateful<Div> {
        let mut view = stack().id(("model-row", j)).child(
            line()
                .child(search::mark(hit, &["模型 ID"], textbox(&row.id)))
                .child(textbox(&row.name))
                .child(
                    control("details", if row.details { "⌄" } else { "›" }, false)
                        .aria_label(if row.details {
                            tr("收起模型详情")
                        } else {
                            tr("展开模型详情")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let row = &mut this.editor(i).models[j];
                            row.details = !row.details;
                            cx.notify();
                        })),
                )
                .child(
                    control("remove", "×", false)
                        .aria_label(tr("删除模型"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let editor = this.editor(i);
                            if editor.models.len() == 1
                                && !value(&editor.models[0].id, cx).is_empty()
                            {
                                editor.feedback = "每个供应商至少保留一个模型".into();
                            } else {
                                editor.models.remove(j);
                                editor.feedback.clear();
                            }
                            cx.notify();
                        })),
                ),
        );
        if row.details {
            let details = [
                ("模型 ID", value(&row.id, cx)),
                ("显示名称", value(&row.name, cx)),
                ("所属供应商", value(&self.name, cx)),
                ("API 协议", PROTOCOLS[self.protocol].0),
                ("API 地址", value(&self.url, cx)),
            ];
            view = view.child(enter(
                stack()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0xf5f8fb))
                    .children(details.map(|(k, v)| {
                        line().child(note(k).w(px(92.))).child(
                            bold(if v.is_empty() { tr("未填写") } else { v }.to_owned())
                                .min_w_0()
                                .text_ellipsis(),
                        )
                    })),
                "model-details-in", Effect::Section,
            ));
        }
        view.child(
            search::mark(hit, &["支持图像输入"], line())
                .child(note("支持图像输入").w(px(92.)))
                .child(
                    switch("model-vision", "支持图像输入", row.capabilities.vision)
                        .flex_none()
                        .track_focus(&row.vision)
                        .focus_visible(|s| s.border_1().border_color(rgb(0x155fb0)))
                        .on_key_down(cx.listener(
                            move |this, event: &KeyDownEvent, _, cx| {
                                if matches!(
                                    event.keystroke.key.as_str(),
                                    "space" | "enter"
                                ) && !event.keystroke.modifiers.modified()
                                    && !event.is_held
                                {
                                    this.toggle_vision(i, j, cx);
                                    cx.stop_propagation();
                                }
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_vision(i, j, cx);
                        })),
                )
                .child(
                    note(
                        "勾选后可用「图片转 Markdown / HTML」，需供应商支持多模态输入",
                    )
                    .flex_1()
                    .min_w_0(),
                ),
        )
    }

    pub(super) fn view(
        &self,
        i: usize,
        hit: Option<&search::Highlight>,
        picker: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> Div {
        let enabled = ["启用", "停用"];
        let expanded = self.advanced;
        let restore = plans::get(&self.preset_id)
            .map(|plan| plan.fallback)
            .unwrap_or_else(|| defaults(value(&self.url, cx)));
        let models: Vec<_> = self
            .models
            .iter()
            .map(|row| row.read(cx))
            .filter(|m| !m.id.is_empty())
            .collect();
        let selected = models
            .iter()
            .position(|m| m.id == self.selected)
            .unwrap_or(0);
        let count = models.len();
        let choices: Vec<_> = models
            .iter()
            .map(|m| {
                if m.name == m.id {
                    m.id.clone()
                } else {
                    format!("{} · {}", m.name, m.id)
                }
            })
            .collect();
        let model_ids: Vec<String> = models.iter().map(|model| model.id.clone()).collect();
        let test_caption = choices
            .get(selected)
            .cloned()
            .unwrap_or_else(|| tr("请先获取或手动添加模型").to_owned());
        let mut view = stack()
            .border_t_1()
            .border_color(rgb(0xe1e7ee))
            .p(px(14.))
            .child(
                line()
                    .child(bold("连接设置").flex_1())
                    .child(picker.button(
                        format!("provider-enabled-{i}"),
                        tr("启用状态").to_owned(),
                        tr(enabled[usize::from(!self.enabled)]).to_owned(),
                        108.,
                        true,
                        Some(usize::from(!self.enabled).to_string()),
                        move || {
                            enabled
                                .iter()
                                .enumerate()
                                .map(|(index, label)| {
                                    (Some(index.to_string()), tr(*label).to_owned())
                                })
                                .collect()
                        },
                        move |this, key, _w, cx| {
                            let Some(index) = key
                                .and_then(|key| key.parse::<usize>().ok())
                                .filter(|index| *index < enabled.len())
                            else {
                                return;
                            };
                            let e = this.editor(i);
                            e.enabled = index == 0;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        control("delete", "删除供应商", false)
                            .text_color(rgb(0xc1363a))
                            .on_click(cx.listener(move |this, _, w, cx| this.delete(i, w, cx))),
                    ),
            )
            .child(setting("显示名称", "", textbox(&self.name)))
            .child(setting(
                "API 地址",
                "填写服务的基础地址，例如 https://api.example.com/v1。",
                search::mark(hit, &["API 地址"], textbox(&self.url)),
            ))
            .child(setting(
                "API 协议",
                "",
                search::mark(
                    hit,
                    &["API 协议"],
                    picker.button(
                        format!("provider-protocol-{i}"),
                        tr("API 协议").to_owned(),
                        PROTOCOLS[self.protocol].1.to_owned(),
                        188.,
                        true,
                        Some(self.protocol.to_string()),
                        || {
                            PROTOCOLS
                                .iter()
                                .enumerate()
                                .map(|(index, (_, label))| {
                                    (Some(index.to_string()), (*label).to_owned())
                                })
                                .collect()
                        },
                        move |this, key, _w, cx| {
                            let Some(index) = key
                                .and_then(|key| key.parse::<usize>().ok())
                                .filter(|index| *index < PROTOCOLS.len())
                            else {
                                return;
                            };
                            let e = this.editor(i);
                            e.protocol = index;
                            cx.notify();
                        },
                        cx,
                    ),
                ),
            ))
            .child(setting(
                "API 密钥",
                "本机服务未启用鉴权时可留空。",
                search::mark(hit, &["API 密钥"], textbox(&self.key)),
            ))
            .child(
                line()
                    .id("advanced")
                    .role(Role::Button)
                    .aria_label(tr("高级连接设置"))
                    .cursor_pointer()
                    .child(icon(if expanded { "\u{e70d}" } else { "\u{e76c}" }).text_size(px(10.)))
                    .child(note("高级连接设置"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.editor(i).advanced = !expanded;
                        cx.notify();
                    })),
            );
        if expanded {
            view = view.child(setting(
                "自定义请求头",
                "每行填写一组名称和值，最多 10 个。密钥请填在 API 密钥栏。",
                search::mark(hit, &["自定义请求头"], textbox(&self.headers)),
            ));
        }
        view.child(setting(
            "连接测试模型",
            "",
            line()
                .flex_1()
                .child(picker.button(
                    format!("provider-test-model-{i}"),
                    tr("连接测试模型").to_owned(),
                    test_caption,
                    220.,
                    !choices.is_empty(),
                    Some(selected.to_string()),
                    move || {
                        choices
                            .iter()
                            .enumerate()
                            .map(|(index, label)| (Some(index.to_string()), label.clone()))
                            .collect()
                    },
                    move |this, key, _w, cx| {
                        let Some(index) = key
                            .and_then(|key| key.parse::<usize>().ok())
                            .filter(|index| *index < model_ids.len())
                        else {
                            return;
                        };
                        this.editor(i).selected = model_ids[index].clone();
                        cx.notify();
                    },
                    cx,
                ))
                .child(
                    control(
                        "connect",
                        if self.pending == Some(false) {
                            "测试中"
                        } else {
                            "测试"
                        },
                        false,
                    )
                    .when(count == 0 || self.pending.is_some(), |v| v.opacity(0.5))
                    .when(count != 0 && self.pending.is_none(), |v| {
                        v.on_click(cx.listener(move |this, _, w, cx| this.request(i, false, w, cx)))
                    }),
                ),
        ))
        .child(
            search::mark(hit, &["模型目录"], line())
                .mt(px(8.))
                .flex_wrap()
                .child(
                    stack()
                        .flex_1()
                        .gap(px(0.))
                        .child(bold("模型目录"))
                        .child(note(if count == 0 {
                            tr("尚未配置模型").into()
                        } else {
                            platform_win::tr_format!(
                                "{count} 个已添加模型",
                                "{count} models added",
                                "{count} 個已新增模型"
                            )
                        })),
                )
                .when(!restore.is_empty(), |v| {
                    v.child(
                        control("defaults", "添加默认模型", false).on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.editor(i).append(
                                    restore.iter().map(|&(id, name)| Model {
                                        id: id.into(),
                                        name: name.into(),
                                        ..Default::default()
                                    }),
                                    w,
                                    cx,
                                );
                                cx.notify();
                            },
                        )),
                    )
                })
                .child(
                    control(
                        "fetch",
                        if self.pending == Some(true) {
                            "获取中"
                        } else {
                            "获取可用模型"
                        },
                        false,
                    )
                    .when(self.pending.is_some(), |v| v.tab_stop(false).cursor_default().opacity(0.5))
                    .when(self.pending.is_none(), |v| {
                        v.on_click(cx.listener(move |this, _, w, cx| this.request(i, true, w, cx)))
                    }),
                )
                .child(control("add", "＋ 添加模型", false).on_click(cx.listener(
                    move |this, _, w, cx| {
                        let e = this.editor(i);
                        if e.models.len() >= MAX_MODELS {
                            e.feedback = FULL.into();
                        } else {
                            let row = ModelRow::new(&Model::default(), w, cx);
                            w.focus(&row.id.focus_handle(cx), cx);
                            e.models.push(row);
                            e.feedback.clear();
                        }
                        cx.notify();
                    },
                ))),
        )
        .when(!self.feedback.is_empty(), |v| {
            v.child(
                note(platform_win::locale::tr_error(&self.feedback))
                    .bg(rgb(0xeaf3ff))
                    .p_2()
                    .rounded_md(),
            )
        })
        .children(
            self.models
                .iter()
                .enumerate()
                .map(|(j, m)| self.model_row(i, j, m, hit.filter(|_| j == 0), cx)),
        )
    }
}

fn setting(label: &'static str, hint: &'static str, content: impl IntoElement) -> Div {
    line()
        .child(
            stack()
                .w(gpui::relative(0.34))
                .gap(px(2.))
                .child(bold(label))
                .when(!hint.is_empty(), |d| d.child(note(hint))),
        )
        .child(content)
}

impl Models {
    fn toggle_vision(&mut self, i: usize, j: usize, cx: &mut Context<Self>) {
        let row = &mut self.editor(i).models[j];
        row.capabilities.vision = !row.capabilities.vision;
        cx.notify();
    }

    fn editor(&mut self, index: usize) -> &mut Editor {
        self.cards[index].editor.as_mut().expect("open editor")
    }

    // Only the two explicit connection buttons dispatch network work.
    fn request(&mut self, i: usize, fetch: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor(i).pending.is_some() {
            return;
        }
        let mut provider = match self.cards[i].read(cx) {
            Ok(p) => p,
            Err(msg) => {
                self.editor(i).feedback = msg;
                cx.notify();
                return;
            }
        };
        if !fetch && provider.models.is_empty() {
            self.editor(i).feedback = "请先获取或手动添加模型".into();
            cx.notify();
            return;
        }
        let editor = self.editor(i);
        let selected = editor.selected.clone();
        let token = editor.key.entity_id();
        provider.api_key = value(&editor.key, cx).to_owned();
        editor.pending = Some(fetch);
        editor.feedback.clear();
        cx.notify();
        let task = cx.background_spawn(async move {
            let result = if fetch {
                ai::fetch_models(&provider)
            } else {
                let index = provider
                    .models
                    .iter()
                    .position(|m| m.id == selected)
                    .unwrap_or(0);
                provider.models.swap(0, index);
                let answer = ai::connect(&provider).map(|_| Vec::new());
                provider.models.swap(0, index);
                answer
            };
            let key = zeroize::Zeroizing::new(std::mem::take(&mut provider.api_key));
            (provider, key, selected, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (provider, key, selected, result) = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(card) = this.cards.iter_mut().find(|c| c.base.id == provider.id) else {
                    return;
                };
                let Some(editor) = card.editor.as_mut().filter(|e| e.key.entity_id() == token)
                else {
                    return;
                };
                editor.pending = None;
                cx.notify();
                if !card.expanded
                    || this.features.is_some()
                    || this.parameters.is_some()
                    || this.dialog.is_some()
                    || editor.selected != selected
                    || value(&editor.key, cx) != key.as_str()
                    || editor.read(&card.base, cx).as_ref() != Ok(&provider)
                {
                    return;
                }
                match result {
                    Err(msg) => editor.feedback = msg,
                    Ok(_) if !fetch => editor.feedback = "连接成功".into(),
                    Ok(models) if models.is_empty() => {
                        editor.feedback = "未获取到模型，已保留当前模型目录".into()
                    }
                    Ok(models) => this.import_dialog(provider, models, w, cx),
                }
            });
        })
        .detach();
    }
}
