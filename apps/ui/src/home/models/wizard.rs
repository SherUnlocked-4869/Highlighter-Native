use super::*;
use dialog::Dialog;
use plans::Plan;
mod guide;

pub(super) enum Wizard {
    Pick(FocusHandle),
    Configure(Form),
    Assign(guide::Guide),
}

pub(super) struct Form {
    plan: &'static Plan,
    key: Field,
    name: Field,
    pending: bool,
    error: String,
}

fn heading(plan: &Plan) -> Div {
    stack()
        .flex_1()
        .gap(px(3.))
        .child(line().child(bold(plan.name)).child(plans::badge()))
        .child(note(plan.tagline))
}

fn picker(focus: &FocusHandle, cx: &mut Context<Models>) -> Div {
    stack()
        .track_focus(focus)
        .child(note(
            "选择套餐后只需填写 API 密钥，API 地址、协议与模型目录会自动配置。",
        ))
        .children(plans::PRESETS.iter().enumerate().map(|(index, plan)| {
            panel()
                .id(("coding-plan", index))
                .p_3()
                .flex_row()
                .items_center()
                .role(Role::Button)
                .aria_label(plan.name)
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(0xa0bde6)).bg(rgb(0xf5f9ff)))
                .child(heading(plan))
                .child(
                    control(("plan-docs", index), "查看文档", false).on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.open_url(plan.docs);
                        },
                    )),
                )
                .on_click(cx.listener(move |this, _, w, cx| this.plan_form(plan, w, cx)))
        }))
}

impl Wizard {
    pub(super) fn key(
        &self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Models>,
    ) -> bool {
        let Self::Configure(form) = self else {
            return false;
        };
        if form.key.read(cx).composing() || form.name.read(cx).composing() {
            return true;
        }
        if event.keystroke.key != "tab" {
            return false;
        }
        if !form.pending {
            let key = form.key.focus_handle(cx);
            let next = if key.is_focused(w) {
                form.name.focus_handle(cx)
            } else {
                key
            };
            w.focus(&next, cx);
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn view(
        &self,
        w: &Window,
        chooser: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> (String, Div) {
        let title = tr("添加 Coding Plan").to_owned();
        let body = match self {
            Self::Pick(focus) => picker(focus, cx),
            Self::Configure(form) => form.view(cx),
            Self::Assign(guide) => return guide.view(w, chooser, cx),
        };
        (
            title,
            stack().child(
                body.id("plan-body")
                    .max_h(w.viewport_size().height - px(130.))
                    .overflow_y_scroll(),
            ),
        )
    }
}

impl Form {
    fn view(&self, cx: &mut Context<Models>) -> Div {
        let row = |label: &'static str, hint: &'static str, field: &Field| {
            line()
                .child(
                    stack()
                        .w(gpui::relative(0.4))
                        .gap(px(3.))
                        .child(bold(label))
                        .child(note(hint)),
                )
                .child(textbox(field))
        };
        let readonly = |label: &'static str, value: &'static str| {
            line().child(note(label).w(px(84.))).child(
                div()
                    .font_family("Consolas")
                    .text_size(px(12.))
                    .flex_1()
                    .child(value),
            )
        };
        stack()
            .child(line().child(heading(self.plan)))
            .child(row("API 密钥", "通过系统安全存储加密保存在本机", &self.key))
            .child(row("显示名称", "可选，留空使用套餐名称", &self.name))
            .child(stack().bg(rgb(0xf4f7fb)).rounded_md().p_3()
                .child(readonly("API 地址", self.plan.url))
                .child(readonly("API 协议", "openai-chat")))
            .child(note("保存时自动验证连接并获取实时模型目录。获取失败时仍保存内置模型清单。Coding Plan 通常有额度窗口限制。"))
            .when(!self.error.is_empty(), |d| d.child(note(platform_win::locale::tr_error(&self.error)).text_color(rgb(0xb33d31))))
            .child(line().justify_end()
                .child(control("plan-back", "返回", false)
                    .when(self.pending, |d| d.opacity(0.5))
                    .when(!self.pending, |d| d.on_click(cx.listener(|this, _, w, cx| this.plan_picker(w, cx)))))
                .child(control("plan-save", if self.pending { "正在保存并验证…" } else { "保存并验证" }, true)
                    .when(self.pending, |d| d.opacity(0.6))
                    .when(!self.pending, |d| d.on_click(cx.listener(|this, _, w, cx| this.save_plan(w, cx))))))
    }
}

impl Models {
    pub(super) fn plan_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        control("add-coding-plan", "添加 Coding Plan", false)
            .flex()
            .items_center()
            .gap(px(5.))
            .flex_row_reverse()
            .child(icon("\u{e945}").text_size(px(12.)))
            .on_click(cx.listener(|this, _, w, cx| this.plan_picker(w, cx)))
    }

    fn plan_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cards.len().max(self.saved.providers.len()) >= 20 {
            self.notice = "最多添加 20 个供应商".into();
        } else {
            let focus = cx.focus_handle();
            w.focus(&focus, cx);
            self.dialog = Some(Dialog::Plan(Wizard::Pick(focus)));
        }
        cx.notify();
    }

    fn plan_form(&mut self, plan: &'static Plan, w: &mut Window, cx: &mut Context<Self>) {
        let key = field("API 密钥", "sk-…", "", w, cx);
        key.update(cx, |input, _| input.set_password(true));
        let name = field("显示名称", plan.name, plan.name, w, cx);
        w.focus(&key.focus_handle(cx), cx);
        self.dialog = Some(Dialog::Plan(Wizard::Configure(Form {
            plan,
            key,
            name,
            pending: false,
            error: String::new(),
        })));
        cx.notify();
    }

    fn save_plan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Plan(Wizard::Configure(form))) = &mut self.dialog else {
            return;
        };
        if form.pending || form.key.read(cx).composing() || form.name.read(cx).composing() {
            return;
        }
        let key = value(&form.key, cx);
        let name = value(&form.name, cx);
        if key.is_empty() || key.len() > 512 || !key.bytes().all(|c| c.is_ascii_graphic()) {
            form.error = "请填写有效的 API 密钥".into();
            w.focus(&form.key.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        if name.chars().count() > 100 {
            form.error = "显示名称最多 100 个字符".into();
            w.focus(&form.name.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        let plan = form.plan;
        let draft_name = name.to_owned();
        let mut name = if name.is_empty() { plan.name } else { name }.to_owned();
        if name == plan.name {
            let mut ordinal = 2;
            while self.saved.providers.iter().any(|p| p.name == name) {
                name = format!("{} {ordinal}", plan.name);
                ordinal += 1;
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let mut provider = Provider {
            id: format!("provider-{:012x}", now.as_micros() & 0xffff_ffff_ffff),
            name,
            preset_id: plan.id.into(),
            base_url: plan.url.into(),
            protocol: "openai-chat".into(),
            enabled: true,
            headers: plan.headers(),
            api_key: key.to_owned(),
            ..Provider::default()
        };
        let token = form.key.entity_id();
        form.pending = true;
        form.error.clear();
        cx.notify();
        // The only network action in this wizard follows Save and verify.
        // A rejected or empty discovery never discards the bundled catalog.
        let request = cx.background_spawn(async move {
            let result = ai::fetch_models(&provider).and_then(|models| {
                provider.models = plan.filter(models, MAX_MODELS);
                if provider.models.is_empty() {
                    return Err("未获取到兼容的模型".into());
                }
                ai::connect(&provider)
            });
            provider.models_verified = result.is_ok();
            if result.is_err() {
                provider.models = plan
                    .fallback
                    .iter()
                    .map(|&(id, name)| Model {
                        id: id.into(),
                        name: name.into(),
                        ..Default::default()
                    })
                    .collect();
            }
            let key = zeroize::Zeroizing::new(std::mem::take(&mut provider.api_key));
            (provider, key, result.err())
        });
        cx.spawn_in(w, async move |this, cx| {
            let (mut provider, key, warning) = request.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(Dialog::Plan(Wizard::Configure(form))) = &mut this.dialog else {
                    return;
                };
                if form.key.entity_id() != token {
                    return;
                }
                form.pending = false;
                cx.notify();
                if value(&form.key, cx) != key.as_str() || value(&form.name, cx) != draft_name {
                    form.error = "输入已更改，请重新保存".into();
                    return;
                }
                let count = provider.models.len();
                let name = provider.name.clone();
                let id = provider.id.clone();
                let mut settings = this.saved.clone();
                provider.api_key.clone_from(&key);
                settings.providers.push(provider);
                let stored = ai::save_models(&settings);
                settings.providers.last_mut().unwrap().api_key.zeroize();
                let saved = match stored {
                    Ok(saved) => saved,
                    Err(err) => {
                        form.error = err;
                        return;
                    }
                };
                let Some(provider) = saved.providers.iter().find(|p| p.id == id).cloned() else {
                    form.error = "未找到刚保存的供应商".into();
                    return;
                };
                this.saved = saved;
                this.notice = match warning {
                    Some(reason) => {
                        let reason = platform_win::locale::tr_error(&reason);
                        platform_win::tr_format!(
                            "已添加 {name}，使用内置模型清单。{reason}",
                            "Added {name} with the built-in model list. {reason}",
                            "已新增 {name}，使用內建模型清單。{reason}"
                        )
                    }
                    None => platform_win::tr_format!(
                        "已添加 {name}，获取到 {count} 个模型",
                        "Added {name} and fetched {count} models",
                        "已新增 {name}，取得 {count} 個模型"
                    ),
                };
                for card in &mut this.cards {
                    card.expanded = false;
                }
                let mut card = Card::new(provider.clone());
                card.open(w, cx);
                this.cards.push(card);
                this.dialog = None;
                this.guide_plan(provider, w, cx);
            });
        })
        .detach();
    }
}
