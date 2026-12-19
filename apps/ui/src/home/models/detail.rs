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
fn effort(key: &str) -> &'static str {
    match key {
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" => "极高",
        "max" => "最大",
        _ => "自动",
    }
}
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
pub(super) fn tags(m: &Model) -> Div {
    let caps = &m.capabilities;
    let mut tags =
        line()
            .gap(px(4.))
            .flex_wrap()
            .child(chip(length(caps.context), 0x526174, 0xe9edf5));
    if caps.vision {
        tags = tags.child(chip(tr("图片").to_owned(), 0x137952, 0xe3f6ed));
    }
    if let Some(t) = caps.thinking.as_ref().filter(|t| t.supported) {
        let label = if !t.enabled {
            tr("思考关").to_owned()
        } else if t.effort == "auto" {
            tr("思考").to_owned()
        } else {
            format!("{} · {}", tr("思考"), tr(effort(&t.effort)))
        };
        tags = tags.child(chip(label, 0x7051b3, 0xf0ecff));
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
        let mode = ai::reasoning_mode(url, id);
        let inherited = self.caps.thinking.is_none();
        let t = self
            .caps
            .thinking
            .clone()
            .or_else(|| presets::recommended(url, id).thinking)
            .unwrap_or_default();
        let enabled = t.enabled || mode.fixed();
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
                        &["支持思考模型"],
                        line()
                            .justify_between()
                            .flex_1()
                            .child(note("支持思考模型"))
                            .child(switch("cap-think", "支持思考模型", t.supported).on_click(
                                cx.listener({
                                    let old = t.clone();
                                    move |this, _, _, cx| {
                                        let mut next = old.clone();
                                        next.supported = !old.supported;
                                        next.enabled = next.supported;
                                        if let Some(d) = &mut this.editor(i).detail {
                                            d.caps.thinking = Some(next);
                                        }
                                        cx.notify();
                                    }
                                }),
                            )),
                    )),
            );
        if t.supported {
            let mut controls = line()
                .flex_wrap()
                .border_t_1()
                .border_color(rgb(0xe0e6ee))
                .pt_2()
                .child(note("启用思考"));
            if mode.fixed() {
                controls = controls.child(note("始终开启").text_color(rgb(0x155fb0)));
            } else {
                let old = t.clone();
                controls = controls.child(switch("think", "启用思考", enabled).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let mut next = old.clone();
                        next.enabled = !enabled;
                        if let Some(d) = &mut this.editor(i).detail {
                            d.caps.thinking = Some(next);
                        }
                        cx.notify();
                    }),
                ));
            }
            if enabled && !mode.levels().is_empty() {
                let mut levels = line().flex_wrap().gap(px(3.)).child(note("思考强度"));
                for (idx, &key) in mode.levels().iter().enumerate() {
                    let selected =
                        t.effort == key || (key == "auto" && !mode.levels().contains(&t.effort.as_str()));
                    levels = levels.child(
                        control(("effort", idx), effort(key), selected && !inherited)
                            .px(px(8.))
                            .h(px(27.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.editor(i).detail {
                                    d.caps.thinking = Some(ai::Thinking {
                                        supported: true,
                                        enabled: true,
                                        effort: key.to_owned(),
                                    });
                                }
                                cx.notify();
                            })),
                    );
                }
                controls = controls.child(levels);
            }
            view = view.child(search::mark(hit, &["思考强度", "启用思考"], controls));
        }
        view.child(
            line()
                .flex_wrap()
                .when(inherited, |v| {
                    v.child(note("沿用原有思考设置").text_size(px(12.)))
                })
                .when(!inherited, |v| {
                    v.child(
                        control("inherit-thinking", "沿用原有思考设置", false)
                            .h(px(27.))
                            .px_2()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.editor(i).detail {
                                    d.caps.thinking = None;
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(div().flex_1())
                .child(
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
