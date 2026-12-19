use super::*;
use crate::ai;
use platform_win::locale::tr;

type Menus = std::collections::BTreeMap<String, Option<(String, ai::ThinkingOptions)>>;

fn builtin_picker_width() -> f32 {
    platform_win::locale::pick(114., 168., 114.)
}

pub(super) struct Prompts {
    efforts: Option<Menus>,
    pub(super) settings: Result<ai::Toolbar, String>,
    pub(super) custom: Vec<custom::Editor>,
    pub(super) scroll: gpui::ScrollHandle,
    pub(super) translate: Entity<input::TextInput>,
    pub(super) explain: Entity<input::TextInput>,
    pub(super) engine: Option<u8>,
    persist: bool,
    pub(super) notice: Option<Result<&'static str, String>>,
}
impl Prompts {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let settings = ai::toolbar();
        let mut field = |label, index, content| {
            let field = input::field(cx, w, label, "", index, content);
            field.update(cx, |v, _| v.multiline(4));
            custom::Editor::observe(&field, 6000, w, cx);
            field
        };
        let translate = field(
            "翻译提示词",
            5,
            settings
                .as_ref()
                .map(|s| s.translate.clone())
                .unwrap_or_default(),
        );
        let explain = field(
            "解释提示词",
            6,
            settings
                .as_ref()
                .map(|s| s.explain.clone())
                .unwrap_or_default(),
        );
        let custom = settings
            .as_ref()
            .map(|s| {
                s.custom
                    .iter()
                    .map(|a| custom::Editor::new(a, w, cx))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            efforts: Self::load_efforts(),
            custom,
            scroll: gpui::ScrollHandle::new(),
            settings,
            translate,
            explain,
            engine: None,
            persist: ai::transcript::enabled(),
            notice: None,
        }
    }

    // Keep only the assigned model labels and choices. No credential reads in render.
    fn load_efforts() -> Option<Menus> {
        let models = ai::models().ok()?;
        Some(
            models
                .assignments
                .iter()
                .filter(|a| a.feature.starts_with("toolbar:") || a.feature.starts_with("custom:"))
                .map(|a| {
                    let entry = models
                        .thinking_options(&a.feature)
                        .map(|(name, options)| (name.to_owned(), options));
                    (a.feature.clone(), entry)
                })
                .collect(),
        )
    }

    pub(super) fn refresh_efforts(&mut self) {
        self.efforts = Self::load_efforts();
    }

    pub(super) fn effort_picker(
        &self,
        picker: &filter_popup::Picker,
        feature: &str,
        label: &'static str,
        saved: usize,
        cx: &mut Context<Home>,
        apply: impl Fn(&mut Home, usize, &mut Context<Home>) + 'static,
    ) -> (Stateful<Div>, String) {
        let custom = feature.starts_with("custom:");
        let assigned = self.efforts.as_ref().and_then(|menus| {
            // New custom actions inherit the explanation assignment until explicitly assigned.
            menus
                .get(feature)
                .or_else(|| {
                    if custom {
                        menus.get("toolbar:explain")
                    } else {
                        None
                    }
                })
                .and_then(Option::as_ref)
        });
        let mut choices = Vec::new();
        let (current, caption, hint) = match assigned {
            None => {
                let caption = if self.efforts.is_none() {
                    "读取失败"
                } else {
                    "无可用模型"
                };
                (
                    None,
                    caption,
                    tr("请在「功能模型」中分配已启用的模型。").to_owned(),
                )
            }
            Some((model, opts)) => match opts.resolve(saved) {
                None => (
                    None,
                    "不支持思考",
                    format!("{} · {}", model, tr("不支持思考")),
                ),
                Some(active) => {
                    choices.extend(
                        opts.levels
                            .iter()
                            .map(|&v| (v.index(), effort_name(opts.mode, v))),
                    );
                    let hint = if opts.mode == ai::ReasoningMode::Fixed {
                        "始终开启思考，模型不支持调节强度。"
                    } else if active.index() != saved {
                        "原档位不可用，当前按显示的档位调用。"
                    } else {
                        "可选档位由供应商中的模型配置决定。"
                    };
                    (
                        Some(active.index()),
                        effort_name(opts.mode, active),
                        format!("{} · {}", model, tr(hint)),
                    )
                }
            },
        };
        let allowed: Vec<_> = choices.iter().map(|&(id, _)| id).collect();
        let button = picker.button(
            format!("selection-effort-{feature}"),
            tr(label).to_owned(),
            tr(caption).to_owned(),
            if custom {
                platform_win::locale::pick(124., 176., 124.)
            } else {
                builtin_picker_width()
            },
            choices.len() > 1,
            current.map(|id| id.to_string()),
            move || {
                choices
                    .into_iter()
                    .map(|(id, name)| (Some(id.to_string()), tr(name).to_owned()))
                    .collect()
            },
            move |this, key, _, cx| {
                if let Some(id) = key
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|v| allowed.contains(v) && *v != saved)
                {
                    apply(this, id, cx);
                }
            },
            cx,
        );
        (button, hint)
    }
}

pub(super) fn effort_name(mode: ai::ReasoningMode, effort: ai::Effort) -> &'static str {
    use ai::Effort::*;
    match effort {
        Off => "关",
        Auto if mode == ai::ReasoningMode::Toggle => "开",
        Auto if mode == ai::ReasoningMode::Fixed => "始终开启",
        Auto => "自动",
        Low => "低",
        Medium => "中",
        High => "高",
        XHigh => "极高",
        Max => "最大",
    }
}
const ENGINES: [&str; 3] = ["Bing", "百度", "Google"];
const TURNS: [&str; 4] = ["3 轮", "5 轮", "10 轮", "20 轮"];

impl Home {
    fn edit_prompts(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut ai::Toolbar),
        message: &'static str,
    ) {
        let Some(p) = &mut self.prompts else {
            return;
        };
        let Ok(current) = &p.settings else {
            return;
        };
        let mut next = current.clone();
        update(&mut next);
        p.notice = Some(match next.save() {
            Ok(()) => {
                p.settings = Ok(next);
                Ok(message)
            }
            Err(e) => Err(e),
        });
        cx.notify();
    }

    pub(super) fn prompt_settings(&self, mut page: Div, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.prompts else {
            return page;
        };
        let s =
            match &p.settings {
                Ok(s) => s,
                Err(e) => {
                    return page.child(
                        row()
                            .child(note(platform_win::locale::tr_error(e)).flex_1())
                            .child(control("reload-prompts", "重新加载", false).on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.prompts = Some(Prompts::new(w, cx));
                                    cx.notify();
                                }),
                            )),
                    );
                }
            };
        let mut group = toolbar::group();
        for (label, hint, field) in [
            ("翻译提示词", "用于划词工具栏的“翻译”功能", &p.translate),
            ("解释提示词", "用于划词工具栏的“解释”功能", &p.explain),
        ] {
            group = group.child(
                self.spot(
                    label,
                    toolbar::entry(false)
                        .items_start()
                        .flex_wrap()
                        .py(px(16.))
                        .gap(px(18.)),
                )
                .child(
                    div()
                        .w(px(180.))
                        .flex_none()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_size(px(14.))
                                .child(tr(label)),
                        )
                        .child(note(hint).mt(px(5.))),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_grow_1()
                        .flex_basis(px(288.))
                        .min_h(px(96.))
                        .border_1()
                        .rounded_md()
                        .overflow_hidden()
                        .border_color(rgb(0xd7e1ec))
                        .child(field.clone()),
                ),
            );
        }
        for (feature, label, saved, message) in [
            (
                "toolbar:translate",
                "翻译思考强度",
                s.translation_thinking,
                "翻译思考强度已更新",
            ),
            (
                "toolbar:explain",
                "解释思考强度",
                s.explanation_thinking,
                "解释思考强度已更新",
            ),
        ] {
            let (button, hint) = p.effort_picker(
                &self.picker,
                feature,
                label,
                saved,
                cx,
                move |this, next, cx| {
                    this.edit_prompts(
                        cx,
                        |v| {
                            if feature == "toolbar:translate" {
                                v.translation_thinking = next;
                            } else {
                                v.explanation_thinking = next;
                            }
                        },
                        message,
                    );
                },
            );
            group = group.child(
                self.spot(label, toolbar::entry(true))
                    .child(div().flex_1().min_w_0().child(tr(label)).child(note(hint)))
                    .child(button),
            );
        }
        for (id, label, hint, names, current) in [
            (
                1usize,
                "翻译原语言",
                "“翻译”功能的源语言，自动识别适合大多数场景",
                &ai::SOURCE[..],
                s.source,
            ),
            (
                2,
                "翻译目标语言",
                "“翻译”功能的结果输出语言",
                &ai::TARGET[..],
                s.target,
            ),
            (
                4,
                "搜索引擎",
                "“搜索”功能使用系统默认浏览器打开",
                &ENGINES[..],
                p.engine.unwrap_or(self.toolbar.engine) as usize,
            ),
            (
                5,
                "追问轮数",
                "单次会话最多追问几轮，超出后需重新划词",
                &TURNS[..],
                s.limit,
            ),
        ] {
            if id == 5 {
                page = page.child(group).child(toolbar::heading("划词追问"));
                group=toolbar::group().child(
                    self.spot("划词追问", toolbar::entry(false))
                        .child(div().flex_1().min_w_0().child(tr("追问开关")).child(note(
                            "在结果窗口底部显示输入区，可就该结果继续提问。关闭后只影响追问，翻译与解释本身不受影响。",
                        )))
                        .child(
                            switch("follow-up", "追问开关", s.follow_up).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.edit_prompts(
                                        cx,
                                        |v| v.follow_up = !v.follow_up,
                                        "追问开关已更新",
                                    );
                                },
                            )),
                        ),
                );
            }
            let enabled = id != 5 || s.follow_up;
            let button = self.picker.button(
                format!("selection-options-{id}"),
                tr(label).to_owned(),
                tr(names[current]).to_owned(),
                builtin_picker_width(),
                enabled,
                Some(current.to_string()),
                move || {
                    names
                        .iter()
                        .enumerate()
                        .map(|(index, name)| (Some(index.to_string()), tr(*name).to_owned()))
                        .collect()
                },
                move |this, key, _w, cx| {
                    let Some(next) = key
                        .and_then(|key| key.parse::<usize>().ok())
                        .filter(|next| *next < names.len())
                    else {
                        return;
                    };
                    if next == current {
                        return;
                    }
                    if id == 4 {
                        // Search engine belongs to the explicit editor
                        // save, unlike the immediately applied selectors.
                        if let Some(p) = &mut this.prompts {
                            p.engine = Some(next as u8);
                            p.notice = None;
                            cx.notify();
                        }
                    } else {
                        this.edit_prompts(
                            cx,
                            |v| match id {
                                1 => v.source = next,
                                2 => v.target = next,
                                _ => v.limit = next,
                            },
                            match id {
                                1 => "翻译原语言已更新",
                                2 => "翻译目标语言已更新",
                                _ => "追问轮数已更新",
                            },
                        );
                    }
                },
                cx,
            );
            group = group.child(
                self.spot(label, toolbar::entry(true))
                    .child(div().flex_1().min_w_0().child(tr(label)).child(note(hint)))
                    .child(button),
            );
        }
        group = group.child(
            self.spot("保存对话到本地", toolbar::entry(true))
                .child(div().flex_1().min_w_0().child(tr("保存对话到本地")).child(note(
                    "把已完成的划词对话存到本机，重启后仍可从托盘打开。关闭时会删除已保存的内容。",
                )))
                .child(
                    switch("save-conversations", "保存对话到本地", p.persist).on_click(
                        cx.listener(|this, _, w, cx| {
                            let Some(p) = this.prompts.as_mut() else {
                                return;
                            };
                            let enable = !p.persist;
                            let status =
                                Self::request(w, if enable { PERSIST_ON } else { PERSIST_OFF });
                            p.persist = ai::transcript::enabled();
                            p.notice = Some(match status {
                                1 if p.persist => Ok("将保存最近 20 条划词对话"),
                                1 => Ok("已关闭保存并删除本地对话"),
                                2 => Err("已关闭保存，部分本地对话未能删除。请稍后重试".into()),
                                _ => Err("暂时无法更新对话保存设置，请稍后重试".into()),
                            });
                            cx.notify();
                        }),
                    ),
                ),
        );
        self.custom_cards(page.child(group), cx).child(
            self.spot(
                "保存划词工具设置",
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap(px(10.))
                    .mt(px(10.)),
            )
            .children(p.notice.iter().map(|message| match message {
                Ok(text) => note(*text),
                Err(error) => note(platform_win::locale::tr_error(error)).text_color(rgb(0xad342f)),
            }))
            .child(
                control("save-selection", "保存划词工具设置", true).on_click(cx.listener(
                    |this, _, w, cx| {
                        this.change_custom(custom::Change::Save, w, cx);
                    },
                )),
            ),
        )
    }
}
