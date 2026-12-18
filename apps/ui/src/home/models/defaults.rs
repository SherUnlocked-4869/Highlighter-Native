use super::*;

const LANGUAGES: [&str; 5] = ["中文", "英文", "日文", "韩文", "繁体中文"];

pub(super) struct Parameters {
    saved: ai::Defaults,
    tokens: Field,
    temperature: Field,
    _listeners: Vec<gpui::Subscription>,
}

impl Models {
    pub(super) fn open_defaults(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.features.is_none() {
            self.providers(cx)?;
        }
        let saved = ai::defaults()?;
        let tokens = field("最大 Token", "", &saved.max_tokens.to_string(), w, cx);
        let temperature = field(
            "Temperature",
            "0 – 2",
            &saved.temperature.to_string(),
            w,
            cx,
        );
        let mut listeners = Vec::new();
        for input in [&tokens, &temperature] {
            listeners.push(cx.on_blur(&input.focus_handle(cx), w, |this, _, cx| {
                this.apply_defaults(None, cx);
            }));
        }
        self.features = None;
        self.parameters = Some(Parameters {
            saved,
            tokens,
            temperature,
            _listeners: listeners,
        });
        Ok(())
    }

    fn apply_defaults(&mut self, language: Option<usize>, cx: &mut Context<Self>) {
        if let Some(parameters) = &mut self.parameters {
            self.notice = parameters.save(language, cx).err().unwrap_or_default();
            cx.notify();
        }
    }
}

impl Parameters {
    fn save(&mut self, language: Option<usize>, cx: &App) -> Result<(), String> {
        let max_tokens = value(&self.tokens, cx)
            .parse::<u32>()
            .ok()
            .filter(|&x| x > 0)
            .ok_or("最大 Token 需要填写正整数")?;
        let temperature = value(&self.temperature, cx)
            .parse::<f64>()
            .ok()
            .filter(|x| (0.0..=2.0).contains(x))
            .ok_or("Temperature 需要填写 0 到 2 之间的数值")?;
        let target_language = language
            .map(|i| LANGUAGES[i].to_owned())
            .unwrap_or_else(|| self.saved.target_language.clone());
        let next = ai::Defaults {
            max_tokens,
            temperature,
            target_language,
        };
        if next != self.saved {
            ai::save_defaults(&next)?;
            self.saved = next;
        }
        Ok(())
    }

    pub(super) fn focus(&self, name: &str, w: &mut Window, cx: &mut Context<Models>) {
        let input = match name {
            "最大 Token" => &self.tokens,
            "Temperature" => &self.temperature,
            _ => return,
        };
        w.focus(&input.focus_handle(cx), cx);
    }

    pub(super) fn view(
        &self,
        hit: Option<&search::Highlight>,
        picker: &crate::home::Picker,
        cx: &mut Context<Models>,
    ) -> Div {
        let selected = LANGUAGES
            .iter()
            .position(|&l| l == self.saved.target_language)
            .unwrap_or(0);
        let mut content = panel().p_3();
        for (label, field) in [
            ("最大 Token", &self.tokens),
            ("Temperature", &self.temperature),
        ] {
            let handle = field.focus_handle(cx);
            content = content.child(
                search::mark(hit, &[label], line()).child(bold(label).flex_1()).child(
                    line()
                        .w(px(168.))
                        .child(textbox(field))
                        .on_mouse_down_out(cx.listener(move |this, _, w, cx| {
                            if handle.is_focused(w) {
                                this.apply_defaults(None, cx);
                            }
                        }))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if event.keystroke.key == "enter" {
                                this.apply_defaults(None, cx);
                            }
                        })),
                ),
            );
        }
        content = content
            .child(
                search::mark(hit, &["默认翻译目标语言"], line()).child(bold("默认翻译目标语言").flex_1()).child(
                    picker.button(
                        "defaults-language",
                        tr("默认翻译目标语言").to_owned(),
                        tr(LANGUAGES[selected]).to_owned(),
                        168.,
                        true,
                        Some(selected.to_string()),
                        move || {
                            LANGUAGES
                                .iter()
                                .enumerate()
                                .map(|(index, language)| {
                                    (Some(index.to_string()), tr(*language).to_owned())
                                })
                                .collect()
                        },
                        move |this, key, _w, cx| {
                            let Some(index) = key
                                .and_then(|key| key.parse::<usize>().ok())
                                .filter(|index| *index < LANGUAGES.len())
                            else {
                                return;
                            };
                            this.apply_defaults(Some(index), cx);
                        },
                        cx,
                    ),
                ),
            )
            .child(
                line()
                    .border_t_1()
                    .border_color(rgb(0xe7ecf2))
                    .pt(px(10.))
                    .child(
                        note("划词翻译/解释的提示词与思考强度在「设置 → 划词工具」中调整。")
                            .flex_1(),
                    )
                    .child(
                        control("open-toolbar", "划词工具", false)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenToolbar))),
                    ),
            );
        stack()
            .child(bold("默认参数"))
            .child(note(
                "这些参数作用于所有 AI 功能。单个功能使用哪个模型在「功能模型」页签指定。",
            ))
            .child(content)
    }
}
