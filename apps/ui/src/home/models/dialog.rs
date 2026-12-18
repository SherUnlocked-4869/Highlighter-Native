use super::*;

const PRESETS: [(&str, &str); 7] = [
    ("OpenAI", "https://api.openai.com/v1"),
    ("DeepSeek", "https://api.deepseek.com"),
    ("OpenRouter", "https://openrouter.ai/api/v1"),
    (
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ),
    ("Ollama", "http://127.0.0.1:11434/v1"),
    ("LM Studio", "http://127.0.0.1:1234/v1"),
    ("自定义", ""),
];

pub(super) enum Dialog {
    Add(FocusHandle),
    Import(Catalog),
    Plan(wizard::Wizard),
}

pub(super) struct Catalog {
    provider: String,
    name: String,
    filter: Field,
    available: Vec<Model>,
    selected: HashSet<usize>,
    remaining: usize,
}

impl Models {
    pub(super) fn add_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cards.len() >= 20 {
            self.notice = "最多添加 20 个供应商".into();
            cx.notify();
            return;
        }
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        self.dialog = Some(Dialog::Add(focus));
        cx.notify();
    }

    fn add_preset(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let (name, url) = PRESETS[i];
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let mut card = Card::new(Provider {
            id: format!("provider-{:012x}", now.as_micros() & 0xffff_ffff_ffff),
            name: if url.is_empty() { "新供应商" } else { name }.into(),
            base_url: url.into(),
            protocol: PROTOCOLS[usize::from(i == 0)].0.into(),
            enabled: true,
            ..Provider::default()
        });
        for existing in &mut self.cards {
            existing.expanded = false;
        }
        let editor = card.open(w, cx);
        let focus = if url.is_empty() || url.starts_with("http://127.0.0.1:") {
            &editor.url
        } else {
            &editor.key
        };
        w.focus(&focus.focus_handle(cx), cx);
        self.cards.push(card);
        self.dialog = None;
        self.notice.clear();
        cx.notify();
    }

    pub(super) fn import_dialog(
        &mut self,
        provider: Provider,
        mut models: Vec<Model>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .cards
            .iter_mut()
            .find(|c| c.base.id == provider.id)
            .and_then(|c| c.editor.as_mut())
        else {
            return;
        };
        if let Some(plan) = plans::get(&provider.preset_id) {
            models = plan.filter(models, 2000);
        }
        let mut existing = editor.ids(cx);
        let remaining = MAX_MODELS.saturating_sub(existing.len());
        models.retain(|m| !m.id.is_empty() && existing.insert(m.id.clone()));
        if models.is_empty() || remaining == 0 {
            editor.feedback = if remaining == 0 {
                FULL
            } else {
                "没有新的模型可导入"
            }
            .into();
            return;
        }
        let filter = field("搜索模型名称或 ID", "搜索模型名称或 ID", "", w, cx);
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        w.focus(&filter.focus_handle(cx), cx);
        self.dialog = Some(Dialog::Import(Catalog {
            provider: provider.id,
            name: provider.name,
            filter,
            remaining,
            available: models,
            selected: HashSet::new(),
        }));
    }

    fn import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Import(catalog)) = self.dialog.take() else {
            return;
        };
        if let Some(editor) = self
            .cards
            .iter_mut()
            .find(|c| c.base.id == catalog.provider)
            .and_then(|c| c.editor.as_mut())
        {
            let additions = catalog
                .available
                .into_iter()
                .enumerate()
                .filter_map(|(i, m)| catalog.selected.contains(&i).then_some(m));
            let old_count = editor.ids(cx).len();
            editor.append(additions, w, cx);
            if editor.ids(cx).len() > old_count {
                editor.models_verified = true;
            }
        }
        cx.notify();
    }
}

impl Dialog {
    pub(super) fn view(
        &self,
        trail: &motion::Trail,
        w: &Window,
        picker: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> impl IntoElement + use<> {
        let (label, mut body) = match self {
            Self::Add(focus) => {
                let choices = stack()
                    .id("presets")
                    .max_h(w.viewport_size().height - px(150.))
                    .overflow_y_scroll()
                    .children(PRESETS.chunks(2).enumerate().map(|(pair, choices)| {
                        line().children(choices.iter().enumerate().map(|(offset, &(name, url))| {
                            let i = pair * 2 + offset;
                            panel()
                                .id(("preset", i))
                                .role(Role::Button)
                                .aria_label(tr(name))
                                .cursor_pointer()
                                .p_3()
                                .flex_1()
                                .gap(px(3.))
                                .hover(|d| d.bg(rgb(0xf2f7ff)))
                                .child(bold(name))
                                .child(
                                    note(if url.is_empty() {
                                        "填写自定义兼容 API 地址"
                                    } else {
                                        url
                                    })
                                    .text_ellipsis(),
                                )
                                .on_click(
                                    cx.listener(move |this, _, w, cx| this.add_preset(i, w, cx)),
                                )
                        }))
                    }));
                (
                    tr("添加供应商").to_owned(),
                    stack().track_focus(focus).child(choices),
                )
            }
            Self::Import(catalog) => (tr("获取可用模型").to_owned(), catalog.view(w, cx)),
            Self::Plan(wizard) => wizard.view(w, picker, cx),
        };
        body = panel()
            .p(px(18.))
            .w(px(596.).min(w.viewport_size().width - px(44.)))
            .shadow_lg()
            .child(
                line()
                    .justify_between()
                    .child(bold(label).text_size(px(16.)))
                    .child(
                        control("close-dialog", "×", false)
                            .aria_label(tr("关闭"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body);
        let picker_open = picker.is_open();
        let shade = div()
            .id("model-dialog")
            .occlude()
            .w(w.viewport_size().width)
            .h(w.viewport_size().height)
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x13263666))
            .child(trail.track(body))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                if picker_open {
                    return;
                }
                if let Some(Dialog::Plan(wizard)) = &this.dialog
                    && wizard.key(event, w, cx)
                {
                    return;
                }
                if event.keystroke.key == "escape" {
                    if let Some(Dialog::Import(catalog)) = &this.dialog
                        && catalog.filter.read(cx).composing()
                    {
                        return;
                    }
                    this.dialog = None;
                    cx.stop_propagation();
                    cx.notify();
                } else if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                }
            }));
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(enter(shade, "models-dialog-in", Effect::Overlay)),
        )
        .priority(2)
    }
}

impl Catalog {
    fn view(&self, w: &Window, cx: &mut Context<Models>) -> Div {
        let query = value(&self.filter, cx).to_lowercase();
        let matched = self.available.iter().enumerate().filter(|(_, model)| {
            query.is_empty()
                || model.id.to_lowercase().contains(&query)
                || model.name.to_lowercase().contains(&query)
        });
        let mut list = stack()
            .id("catalog-options")
            .gap(px(0.))
            .max_h((w.viewport_size().height - px(268.)).min(px(376.)))
            .overflow_y_scroll()
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .rounded_md();
        let mut count: usize = 0;
        let total = self.selected.len();
        for (i, model) in matched {
            count += 1;
            if count > 80 {
                continue;
            }
            let checked = self.selected.contains(&i);
            let disabled = !checked && total >= self.remaining;
            let name = if model.name.is_empty() {
                &model.id
            } else {
                &model.name
            };
            let option = line()
                .id(("option", i))
                .role(Role::Button)
                .aria_label(name.clone())
                .aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .px_3()
                .py_2()
                .when(disabled, |v| v.opacity(0.5))
                .child(
                    div()
                        .size(px(17.))
                        .rounded_sm()
                        .border_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_color(rgb(0xc0d0e1))
                        .when(checked, |v| {
                            v.bg(rgb(0x155fb0)).text_color(rgb(0xffffff)).child("✓")
                        }),
                )
                .child(
                    stack()
                        .flex_1()
                        .gap(px(0.))
                        .child(bold(name.clone()).text_ellipsis())
                        .when(name != &model.id, |v| {
                            v.child(note(model.id.clone()).text_ellipsis())
                        }),
                )
                .when(!disabled, |v| {
                    v.cursor_pointer()
                        .hover(|v| v.bg(rgb(0xf2f7ff)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Dialog::Import(catalog)) = &mut this.dialog {
                                if !catalog.selected.remove(&i)
                                    && catalog.selected.len() < catalog.remaining
                                {
                                    catalog.selected.insert(i);
                                }
                                cx.notify();
                            }
                        }))
                });
            list = list.child(option);
        }
        let apply = control("import", "导入所选模型", true)
            .child(format!("（{total}）"))
            .when(total == 0, |d| d.opacity(0.5))
            .when(total > 0, |d| {
                d.on_click(cx.listener(|this, _, w, cx| this.import(w, cx)))
            });
        stack()
            .child(note(self.name.clone()).text_ellipsis())
            .child(line().child(textbox(&self.filter)))
            .child(note(platform_win::tr_format!(
                "显示 {} 个，共 {count} 个匹配",
                "Showing {} of {count} matches",
                "顯示 {} 個，共 {count} 個符合項目",
                count.min(80)
            )))
            .child(list)
            .child(
                line()
                    .justify_end()
                    .child(control("cancel", "取消", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.dialog = None;
                            cx.notify();
                        },
                    )))
                    .child(apply),
            )
    }
}
