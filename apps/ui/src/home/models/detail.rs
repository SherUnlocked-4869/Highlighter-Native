use super::*;

const LENGTHS: &[(&str, u32)] = &[
    ("自动", 0),
    ("8K", 8192),
    ("16K", 16384),
    ("32K", 32768),
    ("64K", 65536),
    ("128K", 131072),
    ("256K", 262144),
    ("512K", 524288),
    ("1M", 1048576),
    ("自定义", 0),
];
fn length(n: Option<u32>) -> String {
    match n {
        None => tr("自动").to_owned(),
        Some(1_000_000) => "1M".to_owned(),
        Some(n) => LENGTHS
            .iter()
            .find(|(_, v)| *v == n)
            .map(|x| x.0.to_owned())
            .unwrap_or_else(|| n.to_string()),
    }
}
fn chip(text: String, color: u32, bg: u32) -> Div {
    note(text)
        .text_size(px(11.))
        .text_color(rgb(color))
        .rounded_md()
        .px(px(6.))
        .py(px(2.))
        .bg(rgb(bg))
}
pub(super) fn tags(m: &Model, url: &str) -> Div {
    let caps = &m.capabilities;
    let mut tags =
        line()
            .gap(px(4.))
            .flex_wrap()
            .child(chip(length(caps.context), 0x526174, 0xe9edf5));
    if caps.vision {
        tags = tags.child(chip(tr("图片").to_owned(), 0x137952, 0xe3f6ed));
    }
    if caps.supports_thinking(url, &m.id) {
        tags = tags.child(chip(tr("思考").to_owned(), 0x7051b3, 0xf0ecff));
    }
    tags
}

// Only the expanded row owns text fields. Closed catalog entries stay plain data.
pub(super) struct Detail {
    pub index: usize,
    pub id: Field,
    name: Field,
    preset: usize,
    context: Field,
    output: Field,
    caps: ai::ModelCapabilities,
    vision: FocusHandle,
}
impl Detail {
    pub fn new(index: usize, m: &Model, w: &mut Window, cx: &mut Context<Models>) -> Self {
        let caps = m.capabilities.clone();
        let preset = LENGTHS
            .iter()
            .position(|(_, v)| *v == caps.context.unwrap_or(0))
            .unwrap_or(LENGTHS.len() - 1);
        Self {
            index,
            caps: caps.clone(),
            preset,
            id: field("模型 ID", "模型 ID", &m.id, w, cx),
            name: field("模型显示名称", "默认使用模型 ID", &m.name, w, cx),
            context: field(
                "上下文长度",
                "Token",
                &caps.context.map(|n| n.to_string()).unwrap_or_default(),
                w,
                cx,
            ),
            output: field(
                "最大输出",
                "自动",
                &caps.max_output.map(|n| n.to_string()).unwrap_or_default(),
                w,
                cx,
            ),
            vision: cx.focus_handle().tab_stop(true),
        }
    }
    pub fn focus(&self, name: &str, w: &mut Window, cx: &mut App) {
        match name {
            "模型 ID" => w.focus(&self.id.focus_handle(cx), cx),
            "最大输出" => w.focus(&self.output.focus_handle(cx), cx),
            "支持图像输入" => w.focus(&self.vision, cx),
            _ => {}
        }
    }
    pub fn read(&self, cx: &App) -> Result<Model, String> {
        let id = value(&self.id, cx);
        if id.is_empty() {
            return Err("模型 ID 不能为空".into());
        }
        let name = value(&self.name, cx);
        let mut capabilities = self.caps.clone();
        capabilities.context = if self.preset == 0 {
            None
        } else if self.preset == LENGTHS.len() - 1 {
            Some(
                value(&self.context, cx)
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("上下文长度需要填写正整数")?,
            )
        } else {
            Some(LENGTHS[self.preset].1)
        };
        capabilities.max_output = match value(&self.output, cx) {
            "" => None,
            n => Some(n.parse::<u32>().map_err(|_| "最大输出需要填写正整数")?),
        };
        capabilities.validate()?;
        Ok(Model {
            id: id.into(),
            name: if name.is_empty() { id } else { name }.to_owned(),
            capabilities,
        })
    }
    pub fn view(
        &self,
        i: usize,
        url: &str,
        hit: Option<&search::Highlight>,
        picker: &Picker,
        narrow: bool,
        cx: &mut Context<Models>,
    ) -> Div {
        let id = value(&self.id, cx);
        let options = self.caps.thinking_options(url, id);
        let supported = !options.levels.is_empty();
        let mode = options.mode;
        let mut context = line().flex_1().child(choose(
            picker,
            "context",
            "上下文长度",
            &LENGTHS.iter().map(|x| x.0).collect::<Vec<_>>(),
            self.preset,
            99.,
            move |this, k, w, cx| {
                if let Some(d) = &mut this.editor(i).detail {
                    d.preset = k;
                    if k == LENGTHS.len() - 1 {
                        w.focus(&d.context.focus_handle(cx), cx);
                    }
                }
            },
            cx,
        ));
        if self.preset == LENGTHS.len() - 1 {
            context = context.child(textbox(&self.context));
        }
        let pair = || {
            if narrow {
                stack().w_full()
            } else {
                line().w_full().gap(px(16.))
            }
        };
        let input = |label: &'static str, content: Div| {
            line()
                .flex_1()
                .child(note(label).w(px(78.)).flex_none())
                .child(content)
        };
        let mut view = stack()
            .bg(rgb(0xf5f9ff))
            .p_3()
            .child(
                pair()
                    .child(search::mark(
                        hit,
                        &["模型 ID"],
                        input("模型 ID", textbox(&self.id)),
                    ))
                    .child(input("显示名称", textbox(&self.name))),
            )
            .child(
                pair()
                    .child(search::mark(
                        hit,
                        &["上下文长度"],
                        input("上下文长度", context),
                    ))
                    .child(search::mark(
                        hit,
                        &["最大输出"],
                        input(
                            "最大输出",
                            line()
                                .flex_1()
                                .child(textbox(&self.output))
                                .child(note("Token")),
                        ),
                    )),
            )
            .child(
                pair()
                    .child(search::mark(
                        hit,
                        &["支持图像输入"],
                        line()
                            .justify_between()
                            .flex_1()
                            .child(note("支持图片输入"))
                            .child(
                                switch("vision", "支持图片输入", self.caps.vision)
                                    .track_focus(&self.vision)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(d) = &mut this.editor(i).detail {
                                            d.caps.vision = !d.caps.vision;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ))
                    .child(search::mark(
                        hit,
                        if supported {
                            &["支持思考模型"][..]
                        } else {
                            &["支持思考模型", "支持的思考档位"][..]
                        },
                        line()
                            .justify_between()
                            .flex_1()
                            .child(note("支持思考模型"))
                            .child(switch("cap-think", "支持思考模型", supported).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let e = this.editor(i);
                                    if let Some(d) = &mut e.detail {
                                        let cap = d
                                            .caps
                                            .thinking
                                            .get_or_insert_with(ai::Thinking::default);
                                        cap.supported = !supported;
                                        if cap.supported
                                            && !cap.levels.iter().any(|v| {
                                                *v != ai::Effort::Off && mode.levels().contains(v)
                                            })
                                        {
                                            cap.levels = mode.levels().to_vec();
                                        }
                                        e.feedback.clear();
                                    }
                                    cx.notify();
                                }),
                            )),
                    )),
            );
        if supported {
            let mut controls = stack()
                .gap(px(6.))
                .border_t_1()
                .border_color(rgb(0xe0e6ee))
                .pt_2();
            if mode == ai::ReasoningMode::Fixed {
                controls = controls.child(note("始终开启思考，模型不支持调节强度。"));
            } else {
                let mut levels = line().flex_wrap().gap(px(5.)).child(note("支持的思考档位"));
                for &level in mode.levels() {
                    let checked = options.levels.contains(&level);
                    let mut next = options.levels.clone();
                    if checked {
                        next.retain(|&v| v != level);
                    } else {
                        next.push(level);
                    }
                    let label = prompts::effort_name(mode, level);
                    let caption = if checked {
                        format!("✓ {}", tr(label))
                    } else {
                        tr(label).to_owned()
                    };
                    levels = levels.child(
                        action_button(("effort", level.index()), caption.into(), checked, true)
                            .aria_label(tr(label))
                            .aria_toggled(if checked {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .px(px(8.))
                            .h(px(27.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let e = this.editor(i);
                                if !next.iter().any(|&v| v != ai::Effort::Off) {
                                    e.feedback =
                                        "请至少保留一种开启档位，或关闭「支持思考模型」。".into();
                                } else if let Some(d) = &mut e.detail {
                                    d.caps.thinking = Some(ai::Thinking {
                                        supported: true,
                                        levels: mode
                                            .levels()
                                            .iter()
                                            .copied()
                                            .filter(|v| next.contains(v))
                                            .collect(),
                                    });
                                    e.feedback.clear();
                                }
                                cx.notify();
                            })),
                    );
                }
                controls = controls
                    .child(levels)
                    .child(note("可多选。划词工具只会显示勾选的档位。").text_size(px(12.)));
            }
            view = view.child(search::mark(hit, &["支持的思考档位"], controls));
        }
        view.child(
            line().justify_end().child(
                control("restore-model", "恢复推荐配置", false)
                    .h(px(27.))
                    .px_2()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let e = this.editor(i);
                        if let Some(d) = &e.detail {
                            let id = value(&d.id, cx).to_owned();
                            let mut capabilities = presets::recommended(value(&e.url, cx), &id);
                            capabilities.tasks.clone_from(&d.caps.tasks);
                            let m = Model {
                                id,
                                name: value(&d.name, cx).to_owned(),
                                capabilities,
                            };
                            e.detail = Some(Detail::new(d.index, &m, w, cx));
                        }
                        cx.notify();
                    })),
            ),
        )
    }
}
