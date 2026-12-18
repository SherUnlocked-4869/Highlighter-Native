use platform_win::locale::tr;
use super::*;
use crate::ai;

pub(super) struct Prompts {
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
}
pub(super) const THINKING: [&str; 4] = ["关", "低", "高", "最高"];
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
        let s = match &p.settings {
            Ok(s) => s,
            Err(e) => {
                return page.child(row().child(note(platform_win::locale::tr_error(e)).flex_1()).child(
                    control("reload-prompts", "重新加载", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.prompts = Some(Prompts::new(w, cx));
                            cx.notify();
                        },
                    )),
                ));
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
        for (id, label, hint, names, current) in [
            (
                0usize,
                "翻译思考强度",
                "“翻译”功能请求 AI 时的思考深度，关闭时响应更快",
                &THINKING[..],
                s.translation_thinking,
            ),
            (
                1,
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
                3,
                "解释思考强度",
                "“解释”功能请求 AI 时的思考深度，强度越高分析越深入",
                &THINKING[..],
                s.explanation_thinking,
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
                platform_win::locale::pick(114., 168., 114.),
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
                                0 => v.translation_thinking = next,
                                1 => v.source = next,
                                2 => v.target = next,
                                3 => v.explanation_thinking = next,
                                _ => v.limit = next,
                            },
                            match id {
                                0 => "翻译思考强度已更新",
                                1 => "翻译原语言已更新",
                                2 => "翻译目标语言已更新",
                                3 => "解释思考强度已更新",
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
