use super::*;
use crate::ai::{self, Assignment, Model, ModelSettings, Provider};
use platform_win::locale::tr;
use std::collections::{BTreeMap, HashSet};
use zeroize::Zeroize;

mod defaults;
mod detail;
mod dialog;
mod editor;
mod features;
mod guide;
mod plans;
mod presets;

type Field = Entity<input::TextInput>;
const MAX_MODELS: usize = 100;
const FULL: &str = "每个供应商最多可保存 100 个模型";
const PROTOCOLS: [(&str, &str); 2] = [
    ("openai-chat", "OpenAI Chat Completions"),
    ("openai-responses", "OpenAI Responses"),
];

pub(super) struct Models {
    hit: Option<search::Highlight>,
    picker: filter_popup::Picker,
    receipt: motion::Receipt,
    hit_provider: Option<String>,
    saved: ModelSettings,
    cards: Vec<Card>,
    filter: Field,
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
    brand: &'static presets::Preset,
    expanded: bool,
    editor: Option<editor::Editor>,
}

impl Card {
    fn new(base: Provider) -> Self {
        Self {
            brand: presets::brand(&base),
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

    fn label<'a>(&'a self, cx: &'a App) -> &'a str {
        let name = self
            .editor
            .as_ref()
            .map_or(self.base.name.as_str(), |e| value(&e.name, cx));
        if name.is_empty() {
            tr("新供应商")
        } else {
            name
        }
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
fn field(
    label: &'static str,
    placeholder: &'static str,
    initial: &str,
    w: &mut Window,
    cx: &mut Context<Models>,
) -> Field {
    let input = input::field(cx, w, label, placeholder, 10, initial.to_owned());
    input.update(cx, |f, _| f.compact = true);
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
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

fn set_text(field: &Field, text: &str, w: &mut Window, cx: &mut Context<Models>) {
    field.update(cx, |f, cx| {
        if f.query() != text {
            let len = f.query().encode_utf16().count();
            f.replace_text_in_range(Some(0..len), text, w, cx);
        }
    });
}
fn choose(
    picker: &Picker,
    id: &'static str,
    label: &'static str,
    items: &[&'static str],
    selected: usize,
    width: f32,
    on_select: impl Fn(&mut Models, usize, &mut Window, &mut Context<Models>) + 'static,
    cx: &mut Context<Models>,
) -> Stateful<Div> {
    let len = items.len();
    picker.button(
        id,
        tr(label).to_owned(),
        tr(items[selected]).to_owned(),
        width,
        true,
        Some(selected.to_string()),
        || {
            items
                .iter()
                .enumerate()
                .map(|(i, l)| (Some(i.to_string()), tr(l).to_owned()))
                .collect()
        },
        move |this, key, w, cx| {
            if let Some(k) = key
                .and_then(|k| k.parse::<usize>().ok())
                .filter(|&k| k < len)
            {
                on_select(this, k, w, cx);
                cx.notify();
            }
        },
        cx,
    )
}

impl Models {
    pub(super) fn rail_model(&self) -> Option<String> {
        self.load_error
            .is_none()
            .then(|| super::chrome::assigned_model(&self.saved))
    }

    fn report_save(
        &mut self,
        result: Result<(), String>,
        success: &'static str,
        cx: &mut Context<Self>,
    ) {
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
        &mut self,
        name: &'static str,
        scroll: &gpui::ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        self.clear_hit();
        let mut hint = None;
        let mut target = name;
        if self.load_error.is_some() {
            target = "重新加载";
        } else if self.dialog.is_some() {
            return Some("请先关闭当前对话框。");
        } else if matches!(
            name,
            "默认参数" | "默认翻译目标语言" | "最大 Token" | "Temperature"
        ) {
            if let Some(params) = &self.parameters {
                params.focus(name, w, cx);
            } else {
                target = "模型提示";
            }
        } else if self.cards.is_empty() {
            if name != "添加供应商" {
                hint = Some("请先添加供应商和模型。");
            }
            target = "添加供应商";
        } else if name == "功能模型" {
            if self.features.is_none() {
                target = "模型提示";
            }
        } else if name != "保存供应商配置" && name != "添加供应商" {
            let wants_row = matches!(
                name,
                "支持图像输入"
                    | "模型 ID"
                    | "上下文长度"
                    | "最大输出"
                    | "启用思考"
                    | "思考强度"
                    | "支持思考模型"
            );
            // Prefer an expanded provider with a matching row. The provider ID
            // survives reordering and no credential or model name enters the index.
            let i = self.active();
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
        self.picker.close();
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
    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let picker = filter_popup::Picker::new(w, cx);
        let (saved, load_error) = match ai::models() {
            Ok(settings) => (settings, None),
            Err(error) => (ModelSettings::default(), Some(error)),
        };
        let mut cards: Vec<_> = saved.providers.iter().cloned().map(Card::new).collect();
        if let Some(c) = cards.first_mut() {
            c.open(w, cx);
        }
        Self {
            filter: field("搜索供应商或模型", "搜索供应商或模型", "", w, cx),
            hit: None,
            picker,
            receipt: Default::default(),
            hit_provider: None,
            cards,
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

    fn follow_renames(&self, providers: &[Provider], assignments: &mut [Assignment]) {
        for (card, p) in self.cards.iter().zip(providers) {
            if let Some(e) = &card.editor {
                e.follow_renames(p, assignments);
            }
        }
    }

    fn save_providers(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let providers = self.providers(cx)?;
        let mut assignments = self.saved.assignments.clone();
        for p in &providers {
            if p.enabled && p.models.is_empty() {
                return Err("请先获取或手动添加模型".into());
            }
        }
        self.follow_renames(&providers, &mut assignments);
        features::repair(&providers, &mut assignments);
        let mut draft = self.assignments.clone();
        if let Some(rows) = &mut draft {
            self.follow_renames(&providers, rows);
        }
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
        self.assignments = draft;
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
                    let old = self
                        .cards
                        .iter()
                        .find(|c| c.base.id == base.id)
                        .and_then(|c| c.editor.as_ref());
                    let index = old.and_then(|e| e.detail.as_ref()).map(|d| d.index);
                    let editor = next.open(w, cx);
                    if index != Some(0) {
                        editor.expand(index.unwrap_or(MAX_MODELS), w, cx);
                    }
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
                let _ = this.update_in(cx, |this, w, cx| {
                    if this.cards.len() > 1 {
                        this.cards.retain(|c| c.base.id != id);
                        this.activate(0, None, w, cx);
                        this.assignments = None;
                        this.notice = "供应商已删除，请保存以生效".into();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn editor(&mut self, i: usize) -> &mut editor::Editor {
        self.cards[i].editor.as_mut().expect("active editor")
    }
    fn active(&self) -> usize {
        self.cards.iter().position(|c| c.expanded).unwrap_or(0)
    }
    fn dirty(&self, cx: &App) -> bool {
        self.cards.len() != self.saved.providers.len()
            || self.cards.iter().zip(&self.saved.providers).any(|(c, s)| {
                c.base.id != s.id
                    || c.editor.as_ref().is_some_and(|e| {
                        !value(&e.key, cx).is_empty() || e.read(&c.base, cx).as_ref() != Ok(s)
                    })
            })
    }
    fn activate(&mut self, i: usize, model: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.picker.close();
        for (j, c) in self.cards.iter_mut().enumerate() {
            if i != j {
                c.expanded = false;
                c.editor = None;
            }
        }
        if let Some(c) = self.cards.get_mut(i) {
            let e = c.open(w, cx);
            if let Some(index) = model {
                e.expand(index, w, cx);
            }
        }
        self.notice.clear();
        self.receipt.clear();
        self.clear_hit();
        set_text(&self.filter, "", w, cx);
        cx.notify();
    }
    fn revert(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let active = self.cards.get(self.active()).map(|c| c.base.id.clone());
        self.cards = self
            .saved
            .providers
            .iter()
            .cloned()
            .map(Card::new)
            .collect();
        let i = self
            .cards
            .iter()
            .position(|c| Some(&c.base.id) == active.as_ref())
            .unwrap_or(0);
        self.activate(i, None, w, cx);
    }
    fn go(
        &mut self,
        target: Option<(String, Option<usize>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, m)) = target {
            if let Some(i) = self.cards.iter().position(|c| c.base.id == id) {
                self.activate(i, m, w, cx);
            }
        } else {
            self.add_dialog(w, cx);
        }
    }
    fn switch_to(
        &mut self,
        target: Option<(String, Option<usize>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dirty(cx)
            || target.as_ref().is_some_and(|(id, _)| {
                self.cards
                    .get(self.active())
                    .is_some_and(|c| c.base.id == *id)
            })
        {
            return self.go(target, w, cx);
        }
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("保存当前更改？"),
            None,
            &[tr("保存"), tr("不保存"), tr("取消")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let _ = this.update_in(cx, |this, w, cx| {
                match choice {
                    0 => {
                        if let Err(error) = this.save_providers(w, cx) {
                            this.report_save(Err(error), "", cx);
                            return;
                        }
                    }
                    1 => this.revert(w, cx),
                    _ => return,
                }
                this.go(target, w, cx);
            });
        })
        .detach();
    }

    fn provider_tab(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let i = self.active();
        let card = &self.cards[i];
        let narrow = w.viewport_size().width < px(990.);
        let small = w.viewport_size().width < px(900.);
        let dirty = self.dirty(cx);
        let query = value(&self.filter, cx).to_lowercase();
        let add = search::mark(
            self.hit.as_ref(),
            &["添加供应商"],
            control("add-provider", "＋ 添加供应商", true),
        )
        .on_click(cx.listener(|this, _, w, cx| this.switch_to(None, w, cx)));
        let mut rail = stack().gap(px(8.));
        if small {
            let values = self
                .cards
                .iter()
                .map(|c| (Some(c.base.id.clone()), c.label(cx).to_owned()))
                .collect::<Vec<_>>();
            rail = rail.child(
                line()
                    .child(card.brand.badge(28.))
                    .child(
                        self.picker
                            .button(
                                "provider-narrow",
                                tr("供应商").to_owned(),
                                card.label(cx).to_owned(),
                                174.,
                                true,
                                Some(card.base.id.clone()),
                                move || values,
                                |this, id, w, cx| {
                                    if let Some(id) = id {
                                        this.switch_to(Some((id, None)), w, cx)
                                    }
                                },
                                cx,
                            )
                            .flex_1(),
                    )
                    .child(add),
            );
        } else {
            rail = rail
                .w(px(162.))
                .child(
                    line()
                        .child(bold("供应商"))
                        .child(note(self.cards.len().to_string())),
                )
                .child(add);
        }
        if !small || !query.is_empty() {
            let mut list = stack()
                .id("providers")
                .gap(px(4.))
                .max_h(if small { px(140.) } else { px(418.) })
                .overflow_y_scroll();
            let mut count = 0;
            for enabled in [true, false] {
                let mut heading = false;
                for (j, c) in self.cards.iter().enumerate() {
                    let active = c.editor.as_ref().map_or(c.base.enabled, |e| e.enabled);
                    if enabled != active {
                        continue;
                    }
                    let models = c.editor.as_ref().map_or(&c.base.models, |e| &e.models);
                    let name = c.label(cx);
                    let match_name = name.to_lowercase().contains(&query);
                    let matched = (!query.is_empty())
                        .then(|| {
                            models.iter().position(|m| {
                                m.id.to_lowercase().contains(&query)
                                    || m.name.to_lowercase().contains(&query)
                            })
                        })
                        .flatten();
                    if !match_name && matched.is_none() {
                        continue;
                    }
                    if !heading {
                        list = list.child(
                            note(if enabled { "已启用" } else { "已停用" })
                                .text_size(px(12.))
                                .mt_1(),
                        );
                        heading = true;
                    }
                    count += 1;
                    let id = c.base.id.clone();
                    let item = stack()
                        .gap(px(0.))
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_ellipsis()
                                .child(name.to_owned()),
                        )
                        .when_some(matched, |d, k| {
                            d.child(
                                note(models[k].id.clone())
                                    .text_size(px(11.))
                                    .text_ellipsis(),
                            )
                        });
                    list = list.child(
                        line()
                            .id(("provider", j))
                            .role(Role::Button)
                            .tab_index(0)
                            .aria_label(name.to_owned())
                            .cursor_pointer()
                            .rounded_md()
                            .py_2()
                            .px_2()
                            .gap(px(6.))
                            .border_l_2()
                            .border_color(if i == j { rgb(0x155fb0) } else { gpui::rgba(0) })
                            .when(i == j, |v| v.bg(rgb(0xffffff)).shadow_sm())
                            .hover(|v| v.bg(rgb(0xe3edf9)))
                            .child(c.brand.badge(28.))
                            .child(item)
                            .child(note(models.len().to_string()).text_size(px(12.)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.switch_to(Some((id.clone(), matched)), w, cx)
                            })),
                    );
                }
            }
            if count == 0 {
                list = list.child(note("未找到匹配项"));
            }
            rail = rail.child(list);
        }
        let hit = self
            .hit
            .as_ref()
            .filter(|_| self.hit_provider.as_ref() == Some(&card.base.id));
        let Some(editor) = card.editor.as_ref() else {
            return rail;
        };
        let save = search::mark(
            self.hit.as_ref(),
            &["保存供应商配置"],
            action_button("save-providers", tr("保存配置").into(), true, dirty),
        )
        .when(dirty, |v| {
            v.on_click(cx.listener(|this, _, w, cx| {
                let i = this.active();
                let new_plan = this.cards.get(i).is_some_and(|c| {
                    plans::get(&c.base.preset_id).is_some()
                        && !this.saved.providers.iter().any(|p| p.id == c.base.id)
                });
                let result = this.save_providers(w, cx);
                if result.is_ok()
                    && new_plan
                    && let Some(p) = this.saved.providers.get(i).cloned()
                {
                    this.notice = tr("供应商配置已保存").to_owned();
                    this.guide_plan(p, w, cx);
                    cx.notify();
                    return;
                }
                this.report_save(result, "供应商配置已保存", cx);
            }))
        });
        let footer = line()
            .flex_wrap()
            .justify_end()
            .when(dirty, |v| {
                v.child(note("有未保存的更改").text_size(px(12.)).flex_1())
            })
            .child(
                action_button("cancel-provider", tr("取消").into(), false, dirty)
                    .when(dirty, |v| {
                        v.on_click(cx.listener(|this, _, w, cx| this.revert(w, cx)))
                    }),
            )
            .child(save);
        let content = editor
            .view(i, card, hit, &self.picker, narrow, cx)
            .child(footer);
        (if small {
            stack()
        } else {
            line().items_start().gap(px(16.))
        })
        .child(rail)
        .child(content)
    }
}

impl Render for Models {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.load_error {
            return row()
                .child(note(platform_win::locale::tr_error(error)).flex_1())
                .child(
                    search::mark(
                        self.hit.as_ref(),
                        &["重新加载"],
                        control("reload-models", "重新加载", false),
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        *this = Self::new(w, cx);
                        cx.notify();
                    })),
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
                search::mark(
                    self.hit.as_ref(),
                    &["功能模型"],
                    control("models-features", "功能模型", features),
                )
                .on_click(cx.listener(|this, _, w, cx| this.show(1, w, cx))),
            )
            .child(
                search::mark(
                    self.hit.as_ref(),
                    &["默认参数"],
                    control("models-defaults", "默认参数", defaults),
                )
                .on_click(cx.listener(|this, _, w, cx| this.show(2, w, cx))),
            );
        let content = if let Some(parameters) = &self.parameters {
            parameters.view(self.hit.as_ref(), &self.picker, cx)
        } else if self.cards.is_empty() {
            panel()
                .p_4()
                .items_center()
                .child(note("暂无供应商，请点击“添加供应商”创建。"))
                .child(
                    search::mark(
                        self.hit.as_ref(),
                        &["添加供应商"],
                        control("first-provider", "添加供应商", true),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.add_dialog(w, cx))),
                )
        } else if let Some(features) = &self.features {
            features.view(self.assignments.is_some(), &self.picker, cx)
        } else {
            self.provider_tab(w, cx)
        };
        let tabs = tabs.when(!features && !defaults, |v| {
            v.child(div().flex_1())
                .child(div().w(px(188.)).child(textbox(&self.filter)))
        });
        stack()
            .w_full()
            .child(tabs)
            .child(enter(
                content,
                (
                    "model-tab",
                    if defaults {
                        2usize
                    } else {
                        usize::from(features)
                    },
                ),
                Effect::Section,
            ))
            .when(self.notice.is_empty(), |d| {
                d.children(self.receipt.view(w, cx))
            })
            .when(!self.notice.is_empty(), |v| {
                v.child(
                    search::mark(
                        self.hit.as_ref(),
                        &["模型提示"],
                        note(platform_win::locale::tr_error(&self.notice)),
                    )
                    .p_2()
                    .bg(rgb(0xe3edf9))
                    .rounded_md(),
                )
            })
            .children(self.trail.exit(self.dialog.is_some(), 90., rgb(0xffffff)))
            .when_some(self.dialog.as_ref(), |v, d| {
                v.child(d.view(&self.trail, w, &self.picker, cx))
            })
    }
}
