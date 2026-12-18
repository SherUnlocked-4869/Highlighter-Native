use super::*;
use crate::ai::{self, Assignment, Model, ModelSettings, Provider};
use platform_win::locale::tr;
use std::collections::{BTreeMap, HashSet};
use zeroize::Zeroize;

mod defaults;
mod dialog;
mod editor;
mod features;
mod plans;
mod wizard;

type Field = Entity<input::TextInput>;
const MAX_MODELS: usize = 100;
const FULL: &str = "每个供应商最多可保存 100 个模型";
const PROTOCOLS: [(&str, &str); 2] = [
    ("openai-chat", "OpenAI Chat Completions"),
    ("openai-responses", "OpenAI Responses"),
];

pub(super) struct Models {
    hit: Option<search::Highlight>,
    receipt: motion::Receipt,
    folded: Option<(String, motion::Pulse)>,
    hit_provider: Option<String>,
    saved: ModelSettings,
    cards: Vec<Card>,
    features: Option<features::Features>,
    parameters: Option<defaults::Parameters>,
    assignments: Option<Vec<Assignment>>,
    dialog: Option<dialog::Dialog>,
    trail: motion::Trail,
    notice: String,
    load_error: Option<String>,
}

pub(super) struct OpenToolbar;
impl gpui::EventEmitter<OpenToolbar> for Models {}

struct Card {
    base: Provider,
    expanded: bool,
    editor: Option<editor::Editor>,
}

impl Card {
    fn new(base: Provider) -> Self {
        Self {
            base,
            expanded: false,
            editor: None,
        }
    }

    fn open(&mut self, w: &mut Window, cx: &mut Context<Models>) -> &mut editor::Editor {
        self.expanded = true;
        self.editor
            .get_or_insert_with(|| editor::Editor::new(&self.base, w, cx))
    }

    fn read(&self, cx: &App) -> Result<Provider, String> {
        match &self.editor {
            Some(editor) => editor.read(&self.base, cx),
            None => Ok(self.base.clone()),
        }
    }
}

fn line() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .flex_none()
}
fn stack() -> Div {
    div().flex().flex_col().gap(px(9.)).min_w_0().flex_none()
}
fn panel() -> Div {
    stack()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xdce4ef))
        .rounded_lg()
}
fn bold(text: impl Into<NoteText>) -> Div {
    div()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into().0)
}
fn select(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    value: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    line()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(label))
        .h(px(32.))
        .rounded_md()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xd3dfec))
        .px(px(10.))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(0xf2f7ff)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(Into::<gpui::SharedString>::into(value)),
        )
        .child(icon("\u{e70d}").text_size(px(10.)))
}
fn field(
    label: &'static str,
    placeholder: &'static str,
    initial: &str,
    w: &mut Window,
    cx: &mut Context<Models>,
) -> Field {
    let input = input::field(cx, w, label, placeholder, 10, initial.to_owned());
    input.update(cx, |f, _| f.compact = true);
    input
}
fn textbox(field: &Field) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .rounded_md()
        .border_1()
        .px(px(5.))
        .bg(rgb(0xffffff))
        .border_color(rgb(0xd3dfec))
        .child(field.clone())
}
fn value<'a>(field: &'a Field, cx: &'a App) -> &'a str {
    field.read(cx).query().trim()
}

impl Models {
    pub(super) fn rail_model(&self) -> Option<String> {
        self.load_error
            .is_none()
            .then(|| super::chrome::assigned_model(&self.saved))
    }

    fn report_save(&mut self, result: Result<(), String>, success: &'static str, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.notice.clear();
                self.receipt.confirm(success, cx);
            }
            Err(error) => {
                self.receipt.clear();
                self.notice = error;
            }
        }
        cx.notify();
    }

    pub(super) fn clear_hit(&mut self) {
        self.hit = None;
        self.hit_provider = None;
    }

    pub(super) fn locate(
        &mut self, name: &'static str, scroll: &gpui::ScrollHandle,
        w: &mut Window, cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        self.clear_hit();
        let mut hint = None;
        let mut target = name;
        if self.load_error.is_some() {
            target = "重新加载";
        } else if self.dialog.is_some() {
            return Some("请先关闭当前对话框。");
        } else if matches!(name, "默认参数" | "默认翻译目标语言" | "最大 Token" | "Temperature") {
            if let Some(params) = &self.parameters {
                params.focus(name, w, cx);
            } else {
                target = "模型提示";
            }
        } else if self.cards.is_empty() {
            if name != "添加供应商" { hint = Some("请先添加供应商和模型。"); }
            target = "添加供应商";
        } else if name == "功能模型" {
            if self.features.is_none() { target = "模型提示"; }
        } else if name != "保存供应商配置" && name != "添加供应商" {
            let wants_row = matches!(name, "支持图像输入" | "模型 ID");
            // Prefer an expanded provider with a matching row. The provider ID
            // survives reordering and no credential or model name enters the index.
            let i = self.cards.iter().enumerate().min_by_key(|(_, card)| {
                let empty = card.editor.as_ref().map_or_else(
                    || card.base.models.is_empty(), |editor| !editor.has_rows(),
                );
                (wants_row && empty, !card.expanded)
            }).map_or(0, |(i, _)| i);
            let card = &mut self.cards[i];
            self.hit_provider = Some(card.base.id.clone());
            let editor = card.open(w, cx);
            if wants_row && !editor.has_rows() {
                hint = Some("请先在此供应商下添加模型。");
                target = "模型目录";
            } else if name == "供应商与 API 密钥" {
                target = "API 密钥";
            }
            editor.reveal(target, w, cx);
        }
        self.hit = Some(search::Highlight::new(target, Some(scroll), cx));
        cx.notify();
        hint
    }

    pub(super) fn show(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_hit();
        self.receipt.clear();
        if self.load_error.is_some() {
            return;
        }
        match tab {
            1 => {
                self.parameters = None;
                if !self.cards.is_empty() {
                    self.notice = self.open_features(cx).err().unwrap_or_default();
                }
            }
            2 => {
                if self.parameters.is_none() {
                    self.notice = self.open_defaults(w, cx).err().unwrap_or_default();
                }
            }
            _ => {
                self.parameters = None;
                self.features = None;
                self.notice.clear();
            }
        }
        cx.notify();
    }
    pub(super) fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        let (saved, load_error) = match ai::models() {
            Ok(settings) => (settings, None),
            Err(error) => (ModelSettings::default(), Some(error)),
        };
        Self {
            hit: None,
            receipt: Default::default(),
            folded: None,
            hit_provider: None,
            cards: saved.providers.iter().cloned().map(Card::new).collect(),
            saved,
            load_error,
            features: None,
            parameters: None,
            assignments: None,
            dialog: None,
            trail: Default::default(),
            notice: String::new(),
        }
    }

    fn providers(&self, cx: &App) -> Result<Vec<Provider>, String> {
        self.cards.iter().map(|card| card.read(cx)).collect()
    }

    fn save_providers(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let providers = self.providers(cx)?;
        let mut assignments = self.saved.assignments.clone();
        features::repair(&providers, &mut assignments);
        let mut request = ModelSettings {
            providers,
            assignments,
        };
        for (provider, card) in request.providers.iter_mut().zip(&self.cards) {
            if let Some(editor) = &card.editor {
                provider.api_key = value(&editor.key, cx).to_owned();
            }
        }
        let result = ai::save_models(&request);
        for p in &mut request.providers {
            p.api_key.zeroize();
        }
        self.saved = result?;
        // Rebuild only open editors. Do not retain the replacement key or its undo state.
        self.cards = self
            .saved
            .providers
            .iter()
            .map(|base| {
                let mut next = Card::new(base.clone());
                if self
                    .cards
                    .iter()
                    .any(|card| card.base.id == base.id && card.expanded)
                {
                    next.open(w, cx);
                }
                next
            })
            .collect();
        Ok(())
    }

    fn delete(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.cards.len() < 2 {
            self.notice = "至少保留一个供应商".into();
            cx.notify();
            return;
        }
        let card = &self.cards[i];
        let id = card.base.id.clone();
        let name = card
            .editor
            .as_ref()
            .map_or(card.base.name.as_str(), |e| value(&e.name, cx));
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            &platform_win::tr_format!(
                "确定删除供应商“{name}”？",
                "Delete the provider “{name}”?",
                "確定刪除供應商「{name}」？"
            ),
            None,
            &[tr("删除"), tr("取消")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.cards.len() > 1 {
                        this.cards.retain(|c| c.base.id != id);
                        this.assignments = None;
                        this.notice = "供应商已删除，请保存以生效".into();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn provider_tab(&self, cx: &mut Context<Self>) -> Div {
        let editing = self.cards.iter().any(|c| c.editor.is_some())
            || self.cards.len() != self.saved.providers.len();
        let mut view = stack()
            .child(
                line()
                    .flex_wrap()
                    .child(bold("供应商").flex_1())
                    .child(self.plan_button(cx))
                    .child(
                        search::mark(self.hit.as_ref(), &["添加供应商"], control("add-provider", "＋ 添加供应商", !editing))
                            .on_click(cx.listener(|this, _, w, cx| this.add_dialog(w, cx))),
                    ),
            )
            .child(note(
                "列表默认只显示名称，点击展开后配置显示名称、API 地址、API 协议、密钥和模型目录。",
            ));
        for (i, card) in self.cards.iter().enumerate() {
            let (status, color) = card.status(cx);
            let name = card
                .editor
                .as_ref()
                .map_or(card.base.name.as_str(), |e| value(&e.name, cx));
            let head = line()
                .id(("provider-head", i))
                .role(Role::Button)
                .aria_label(name.to_owned())
                .aria_expanded(card.expanded)
                .tab_index(0)
                .focus_visible(|d| d.border_1().border_color(rgb(0x20344a)))
                .cursor_pointer()
                .h(px(46.))
                .px(px(14.))
                .rounded_lg()
                .hover(|d| d.bg(rgb(0xf2f7ff)))
                .child(
                    icon(if card.expanded {
                        "\u{e70d}"
                    } else {
                        "\u{e76c}"
                    })
                    .text_size(px(11.)),
                )
                .child(
                    bold(
                        (if name.is_empty() {
                            tr("新供应商")
                        } else {
                            name
                        })
                        .to_owned(),
                    )
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis(),
                )
                .when(!card.base.preset_id.is_empty(), |v| v.child(plans::badge()))
                .when(
                    !card.base.preset_id.is_empty()
                        && !card
                            .editor
                            .as_ref()
                            .map_or(card.base.models_verified, |e| e.models_verified),
                    |v| {
                        v.child(
                            note("目录未验证")
                                .text_color(rgb(0xa7640c))
                                .bg(rgb(0xfff4dc))
                                .px_2()
                                .py_1()
                                .rounded_md(),
                        )
                    },
                )
                .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                .child(note(status))
                .on_click(cx.listener(move |this, _, w, cx| {
                    let card = &mut this.cards[i];
                    if card.expanded {
                        card.expanded = false;
                        let mut pulse = motion::Pulse::default();
                        pulse.start(cx);
                        this.folded = Some((card.base.id.clone(), pulse));
                    } else {
                        card.open(w, cx);
                    }
                    cx.notify();
                }));
            let head = if !card.expanded && let Some((_, pulse)) = self.folded.as_ref().filter(|(id, _)| id == &card.base.id) {
                pulse.row(head, field_focus_color(), 110.)
            } else { head };
            let mut item = panel().gap(px(0.)).id(("provider", i)).child(head);
            if card.expanded
                && let Some(editor) = &card.editor
            {
                let hit = self.hit.as_ref().filter(|_| self.hit_provider.as_ref() == Some(&card.base.id));
                item = item.child(enter(editor.view(i, hit, cx), "provider-in", Effect::Section));
            }
            view = view.child(item);
        }
        view.child(line().justify_end().child(
            search::mark(self.hit.as_ref(), &["保存供应商配置"], control("save-providers", "保存供应商配置", editing)).on_click(cx.listener(
                |this, _, w, cx| {
                    let result = this.save_providers(w, cx);
                    this.report_save(result, "供应商配置已保存", cx);
                    cx.notify();
                },
            )),
        ))
    }
}

impl Render for Models {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.load_error {
            return row().child(note(platform_win::locale::tr_error(error)).flex_1()).child(
                search::mark(self.hit.as_ref(), &["重新加载"], control("reload-models", "重新加载", false)).on_click(cx.listener(
                    |this, _, w, cx| {
                        *this = Self::new(w, cx);
                        cx.notify();
                    },
                )),
            );
        }
        let features = self.features.is_some();
        let defaults = self.parameters.is_some();
        let tabs = line()
            .flex_wrap()
            .my(px(8.))
            .child(
                control("models-providers", "供应商", !features && !defaults)
                    .on_click(cx.listener(|this, _, w, cx| this.show(0, w, cx))),
            )
            .child(
                search::mark(self.hit.as_ref(), &["功能模型"], control("models-features", "功能模型", features))
                    .on_click(cx.listener(|this, _, w, cx| this.show(1, w, cx))),
            )
            .child(
                search::mark(self.hit.as_ref(), &["默认参数"], control("models-defaults", "默认参数", defaults))
                    .on_click(cx.listener(|this, _, w, cx| this.show(2, w, cx))),
            );
        let content = if let Some(parameters) = &self.parameters {
            parameters.view(self.hit.as_ref(), cx)
        } else if self.cards.is_empty() {
            panel()
                .p_4()
                .items_center()
                .child(note("暂无供应商，请点击“添加供应商”创建。"))
                .child(self.plan_button(cx))
                .child(
                    search::mark(self.hit.as_ref(), &["添加供应商"], control("first-provider", "添加供应商", true))
                        .on_click(cx.listener(|this, _, w, cx| this.add_dialog(w, cx))),
                )
        } else if let Some(features) = &self.features {
            features.view(self.assignments.is_some(), cx)
        } else {
            self.provider_tab(cx)
        };
        stack()
            .w_full()
            .child(note(
                "管理供应商，为图片理解、截图翻译和划词工具指定模型。",
            ))
            .child(tabs)
            .child(enter(content, ("model-tab", if defaults { 2usize } else { usize::from(features) }), Effect::Section))
            .when(self.notice.is_empty(), |d| d.children(self.receipt.view(w, cx)))
            .when(!self.notice.is_empty(), |v| {
                v.child(
                    search::mark(self.hit.as_ref(), &["模型提示"], note(platform_win::locale::tr_error(&self.notice)))
                        .p_2()
                        .bg(rgb(0xe3edf9))
                        .rounded_md(),
                )
            })
            .children(self.trail.exit(self.dialog.is_some(), 90., rgb(0xffffff)))
            .when_some(self.dialog.as_ref(), |v, d| v.child(d.view(&self.trail, w, cx)))
    }
}
