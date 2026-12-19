use super::*;

pub(super) struct Add {
    filter: Field,
    group: usize,
}
pub(super) struct Manual {
    provider: usize,
    id: Field,
    name: Field,
    error: String,
}
pub(super) enum Dialog {
    Add(Add),
    Import(Catalog),
    Manual(Manual),
    Plan(guide::Guide),
}
pub(super) struct Catalog {
    provider: String,
    base_url: String,
    name: String,
    filter: Field,
    available: Vec<Model>,
    selected: HashSet<usize>,
    remaining: usize,
    live: bool,
}
impl Models {
    pub(super) fn add_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cards.len() >= 20 {
            self.notice = "最多添加 20 个供应商".into();
        } else {
            let filter = field("搜索供应商或模型", "搜索供应商或模型", "", w, cx);
            w.focus(&filter.focus_handle(cx), cx);
            self.dialog = Some(Dialog::Add(Add { filter, group: 0 }));
        }
        cx.notify();
    }
    fn add_preset(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let p = &presets::ALL[i];
        let mut name = tr(p.name).to_owned();
        let mut number = 2;
        while self.cards.iter().any(|c| c.base.name == name) {
            name = format!("{} {number}", tr(p.name));
            number += 1;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let base = Provider {
            id: format!("provider-{:012x}", now.as_micros() & 0xffff_ffff_ffff),
            preset_id: p.id.into(),
            name,
            base_url: p.url.into(),
            protocol: PROTOCOLS[usize::from(p.id == "openai")].0.into(),
            enabled: true,
            models: p.models().take(1).collect(),
            headers: plans::get(p.id)
                .map(|plan| plan.headers())
                .unwrap_or_default(),
            ..Default::default()
        };
        self.dialog = None;
        self.cards.push(Card::new(base));
        let index = self.cards.len() - 1;
        self.activate(index, None, w, cx);
        let e = self.editor(index);
        w.focus(
            &if p.url.is_empty() || p.group == 5 {
                e.url.focus_handle(cx)
            } else {
                e.key.focus_handle(cx)
            },
            cx,
        );
    }
    pub(super) fn manual(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let e = self.editor(i);
        if e.models.len() >= MAX_MODELS {
            e.feedback = FULL.into();
            cx.notify();
            return;
        }
        if !e.flush(cx) {
            cx.notify();
            return;
        }
        let id = field("模型 ID", "模型 ID", "", w, cx);
        let name = field("显示名称", "默认使用模型 ID", "", w, cx);
        w.focus(&id.focus_handle(cx), cx);
        self.dialog = Some(Dialog::Manual(Manual {
            provider: i,
            id,
            name,
            error: String::new(),
        }));
        cx.notify();
    }
    fn submit_manual(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Manual(mut m)) = self.dialog.take() else {
            return;
        };
        let e = self.editor(m.provider);
        let id = value(&m.id, cx);
        let name = value(&m.name, cx);
        if id.is_empty()
            || e.ids(cx).contains(id)
            || id.chars().count() > 256
            || name.chars().count() > 256
        {
            m.error = if id.is_empty() {
                "模型 ID 不能为空"
            } else if e.ids(cx).contains(id) {
                "模型 ID 重复"
            } else {
                "模型 ID 和名称最多 256 个字符"
            }
            .into();
            self.dialog = Some(Dialog::Manual(m));
        } else {
            let capabilities = presets::recommended(value(&e.url, cx), id);
            let model = Model {
                id: id.into(),
                name: if name.is_empty() { id } else { name }.into(),
                capabilities,
            };
            e.append([model], w, cx);
        }
        cx.notify();
    }
    pub(super) fn import_dialog(
        &mut self,
        provider: Provider,
        mut models: Vec<Model>,
        live: bool,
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
        if !editor.flush(cx) {
            return;
        }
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
        let base_url = value(&editor.url, cx).to_owned();
        let filter = field("搜索模型名称或 ID", "搜索模型名称或 ID", "", w, cx);

        w.focus(&filter.focus_handle(cx), cx);
        self.dialog = Some(Dialog::Import(Catalog {
            provider: provider.id,
            base_url,
            name: provider.name,
            filter,
            remaining,
            live,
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
            if catalog.live && editor.ids(cx).len() > old_count {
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
            Self::Add(add) => {
                let query = value(&add.filter, cx).to_lowercase();
                let groups = line().flex_wrap().gap(px(4.)).children(
                    presets::GROUPS.iter().enumerate().map(|(k, &label)| {
                        control(("group", k), label, add.group == k)
                            .px_2()
                            .h(px(28.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Dialog::Add(a)) = &mut this.dialog {
                                    a.group = k;
                                }
                                cx.notify();
                            }))
                    }),
                );
                let choices: Vec<_> = presets::ALL
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| (add.group == 0 || add.group == p.group) && p.matches(&query))
                    .collect();
                let mut list = stack()
                    .id("presets")
                    .max_h((w.viewport_size().height - px(256.)).min(px(410.)))
                    .overflow_y_scroll();
                if choices.is_empty() {
                    list = list.child(note("未找到匹配项"));
                }
                for chunk in choices.chunks(3) {
                    let mut row = line();
                    for &(i, p) in chunk {
                        row = row.child(
                            panel()
                                .id(("preset", i))
                                .role(Role::Button)
                                .aria_label(tr(p.name))
                                .tab_index(0)
                                .flex_row()
                                .items_center()
                                .p_2()
                                .h(px(64.))
                                .flex_1()
                                .cursor_pointer()
                                .hover(|v| v.bg(rgb(0xf2f7ff)).border_color(rgb(0x155fb0)))
                                .child(p.badge(if w.viewport_size().width < px(900.) {
                                    23.
                                } else {
                                    28.
                                }))
                                .child(
                                    stack()
                                        .gap(px(2.))
                                        .flex_1()
                                        .child(bold(p.name).text_size(px(13.)).text_ellipsis())
                                        .child(
                                            note(presets::GROUPS[p.group])
                                                .text_size(px(12.))
                                                .text_ellipsis(),
                                        ),
                                )
                                .on_click(
                                    cx.listener(move |this, _, w, cx| this.add_preset(i, w, cx)),
                                ),
                        );
                    }
                    for _ in chunk.len()..3 {
                        row = row.child(div().flex_1().px_2());
                    }
                    list = list.child(row);
                }
                (
                    tr("添加供应商").to_owned(),
                    stack()
                        .child(line().child(textbox(&add.filter)))
                        .child(groups)
                        .child(list),
                )
            }
            Self::Manual(m) => {
                let body =
                    stack()
                        .child(
                            line()
                                .child(note("模型 ID").w(px(92.)))
                                .child(textbox(&m.id)),
                        )
                        .child(
                            line()
                                .child(note("显示名称").w(px(92.)))
                                .child(textbox(&m.name)),
                        )
                        .when(!m.error.is_empty(), |v| {
                            v.child(
                                note(platform_win::locale::tr_error(&m.error))
                                    .text_color(rgb(0xb33d31)),
                            )
                        })
                        .child(
                            line()
                                .justify_end()
                                .child(control("cancel-model", "取消", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.dialog = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(control("create-model", "添加并配置", true).on_click(
                                    cx.listener(|this, _, w, cx| this.submit_manual(w, cx)),
                                )),
                        );
                (tr("手动添加模型").to_owned(), body)
            }
            Self::Import(catalog) => (tr("获取可用模型").to_owned(), catalog.view(w, cx)),
            Self::Plan(wizard) => wizard.view(w, picker, cx),
        };
        body = panel()
            .p(px(18.))
            .w(px(676.).min(w.viewport_size().width - px(44.)))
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
                match &this.dialog {
                    Some(Dialog::Manual(m)) => {
                        if m.id.read(cx).composing() || m.name.read(cx).composing() {
                            return;
                        }
                        if event.keystroke.key == "enter" {
                            cx.stop_propagation();
                            this.submit_manual(w, cx);
                            return;
                        }
                        if event.keystroke.key == "tab" {
                            let next = if m.id.focus_handle(cx).is_focused(w) {
                                &m.name
                            } else {
                                &m.id
                            };
                            w.focus(&next.focus_handle(cx), cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                    Some(Dialog::Add(a)) if a.filter.read(cx).composing() => return,
                    _ => {}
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
        let mut visible = Vec::new();
        for (i, model) in matched {
            count += 1;
            if count > 80 {
                continue;
            }
            visible.push(i);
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
                .child(detail::tags(model, &self.base_url))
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
            .child(
                line()
                    .justify_between()
                    .child(note(platform_win::tr_format!(
                        "显示 {} 个，共 {count} 个匹配",
                        "Showing {} of {count} matches",
                        "顯示 {} 個，共 {count} 個符合項目",
                        count.min(80)
                    )))
                    .child(
                        control(
                            "bulk",
                            if !visible.is_empty()
                                && visible.iter().all(|j| self.selected.contains(j))
                            {
                                "取消全选"
                            } else {
                                "全选当前页"
                            },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Dialog::Import(c)) = &mut this.dialog {
                                if visible.iter().all(|j| c.selected.contains(j)) {
                                    c.selected.retain(|n| !visible.contains(n));
                                } else {
                                    for &j in &visible {
                                        if c.selected.len() >= c.remaining {
                                            break;
                                        }
                                        c.selected.insert(j);
                                    }
                                }
                            }
                            cx.notify();
                        })),
                    ),
            )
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
