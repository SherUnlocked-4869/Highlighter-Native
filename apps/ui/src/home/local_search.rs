//! 设置 → 本地搜索. Owns only the settings draft; actual queries and
//! file previews live in the standalone search window.
use super::*;
use highlighter_host::home::LOCAL_SEARCH;
use highlighter_host::local_search as host_search;
use highlighter_host::settings::search::{self as search_settings, Category, SearchSettings};
#[cfg(all(test, todo_view_tests))]
mod fixture;

const INVALID_LIMIT: &str = "请输入 100 到 2000 之间的整数";
const SAVE_ERROR: &str = "无法保存本地搜索设置";
type SaveCategories = fn(&SearchSettings, Vec<Category>) -> Option<Vec<Category>>;

#[derive(Clone, Copy)]
enum CategoryField { Label, Rule }

impl CategoryField {
    fn error(self, value: &str) -> Option<&'static str> {
        let value = value.trim();
        match self {
            Self::Label if value.is_empty() => Some("请输入分类名称，要移除此行请点删除"),
            Self::Label if !search_settings::valid_category_label(value) =>
                Some("名称最多 256 字节，不能含控制字符"),
            Self::Rule if !search_settings::valid_category_rule(value) =>
                Some("规则最多 2048 字节，不能含控制字符"),
            _ => None,
        }
    }
}

struct CategoryError {
    editor: gpui::EntityId,
    message: &'static str,
    _observer: gpui::Subscription,
}

fn result_limit(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| {
        (search_settings::MAX_RESULTS_MIN..=search_settings::MAX_RESULTS_MAX).contains(n)
    })
}

#[test]
fn only_whole_limits_inside_the_settings_range_are_accepted() {
    for invalid in ["", " ", "-100", "99", "2001", "100.5", "1e3", "NaN", "无限"] {
        assert_eq!(result_limit(invalid), None, "{invalid}");
    }
    for value in [100, 601, 2000] {
        assert_eq!(result_limit(&format!(" {value} ")), Some(value));
    }
}

struct DraftCategory {
    id: String,
    original_label: String,
    default_text: String,
    label: Entity<input::TextInput>,
    rule: Entity<input::TextInput>,
    moved: motion::Pulse,
}

#[derive(Clone)]
struct DragCategory(Entity<input::TextInput>);

// A drag or another click can change the order between paint and dispatch.
fn removal_index<K: Eq>(mut keys: impl ExactSizeIterator<Item = K>, key: K) -> Option<usize> {
    if keys.len() <= 1 { return None; }
    keys.position(|current| current == key)
}

#[test]
fn category_deletion_follows_the_editor_and_preserves_the_last_draft() {
    assert_eq!(removal_index([2, 1].into_iter(), 1), Some(1));
    assert_eq!(removal_index([2, 3].into_iter(), 1), None);
    assert_eq!(removal_index([1].into_iter(), 1), None);
}

impl Render for DragCategory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.0.read(cx).query().trim();
        let name = if name.is_empty() { tr("新分类") } else { name };
        row()
            .w(px(165.))
            .shadow_md()
            .child(toolbar::drag_handle())
            .child(div().min_w_0().text_ellipsis().child(name.to_owned()))
    }
}

pub(super) struct Page {
    home: gpui::WeakEntity<Home>,
    scroll: gpui::ScrollHandle,
    settings: SearchSettings,
    categories: Vec<DraftCategory>,
    store_categories: SaveCategories,
    category_error: Option<CategoryError>,
    pending_reset: Option<gpui::Task<()>>,
    max_results: Entity<input::TextInput>,
    limit_error: Option<&'static str>,
    status: Option<host_search::Status>,
    visible: bool,
    checking: bool,
    task: Option<gpui::Task<()>>,
    next_custom: u32,
    language: platform_win::locale::Language,
    message: Option<String>,
    receipt: motion::Receipt,
    pub(super) hit: Option<search::Highlight>,
    focus: FocusHandle,
}

impl Page {
    pub(super) fn save_receipt(&self) -> Option<&motion::Receipt> {
        self.message.is_none().then_some(&self.receipt)
    }

    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        home: gpui::WeakEntity<Home>,
    ) -> Self {
        Self::from_settings(w, cx, home, SearchSettings::load(),
            SearchSettings::save_max_results, SearchSettings::save_categories)
    }

    pub(super) fn from_settings(
        w: &mut Window,
        cx: &mut Context<Self>,
        home: gpui::WeakEntity<Home>,
        settings: SearchSettings,
        save_limit: fn(&SearchSettings, u32) -> Option<u32>,
        store_categories: SaveCategories,
    ) -> Self {
        let max_results = input::field(
            cx,
            w,
            "单次结果上限",
            "100 - 2000",
            0,
            settings.max_results.to_string(),
        );
        max_results.update(cx, |field, _| field.compact = true);
        cx.on_blur(&max_results.focus_handle(cx), w, move |this: &mut Self, w, cx| {
            this.commit_max_results(w, save_limit, cx);
        })
        .detach();
        cx.observe(&max_results, |this, field, cx| {
            if this.limit_error == Some(INVALID_LIMIT)
                && !field.read(cx).composing() && result_limit(field.read(cx).query()).is_some()
            {
                this.limit_error = None;
                cx.notify();
            }
        }).detach();
        cx.observe_window_activation(w, |this: &mut Self, w, cx| {
            if this.visible && w.is_window_active() {
                this.refresh_status(w, cx);
            }
        }).detach();
        let mut page = Self {
            home,
            scroll: gpui::ScrollHandle::new(),
            settings: settings.clone(),
            categories: Vec::new(),
            store_categories,
            category_error: None,
            pending_reset: None,
            max_results,
            limit_error: None,
            status: None,
            visible: false,
            checking: false,
            task: None,
            next_custom: 1,
            language: platform_win::locale::current(),
            message: None,
            receipt: Default::default(),
            hit: None,
            focus: cx.focus_handle(),
        };
        page.rebuild_drafts(w, cx, &settings.categories);
        page
    }

    pub(super) fn scroll_handle(&self) -> gpui::ScrollHandle {
        self.scroll.clone()
    }

    fn rebuild_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>, categories: &[Category]) {
        self.category_error = None;
        self.categories.clear();
        // Equal tab indices let focus follow the displayed order after a move.
        for category in categories {
            let label_text = tr(&category.label).to_owned();
            let label = input::field(cx, w, "名称", "名称", 0, label_text.clone());
            label.update(cx, |field, _| field.compact = true);
            let rule = input::field(
                cx,
                w,
                "规则，如 ext:pdf 或 folder:",
                "规则，如 ext:pdf 或 folder:",
                0,
                category.rule.clone(),
            );
            rule.update(cx, |field, _| field.compact = true);
            self.categories.push(DraftCategory {
                id: category.id.clone(),
                original_label: category.label.clone(),
                default_text: label_text,
                label,
                rule,
                moved: Default::default(),
            });
        }
    }

    pub(super) fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        let language = platform_win::locale::current();
        if language != self.language {
            self.language = language;
            for category in &mut self.categories {
                if category.original_label.is_empty() {
                    continue;
                }
                let next = tr(&category.original_label).to_owned();
                if next != category.default_text
                    && category.label.read(cx).query() == category.default_text
                {
                    input::sync_text(&category.label, &next, w, cx);
                }
                category.default_text = next;
            }
        }
        self.refresh_status(w, cx);
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.task = None;
        self.pending_reset = None;
        self.checking = false;
        self.hit = None;
        self.receipt.clear();
        cx.notify();
    }

    pub(super) fn focus_hit(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.hit = None;
        if name == "本地搜索" {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            w.refresh();
            return;
        }
        self.hit = Some(search::Highlight::new(name, Some(&self.scroll), cx));
        if name == "单次结果上限" {
            w.focus(&self.max_results.focus_handle(cx), cx);
        }
        cx.notify();
        w.refresh();
    }

    fn begin_check(&mut self) -> bool {
        if self.checking { return false; }
        // Connection checks must never discard edits or validation feedback.
        // Retain the capability flags while the next snapshot is in flight.
        self.checking = true;
        true
    }

    fn refresh_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.begin_check() { return; }
        cx.notify();
        let task = cx.spawn_in(w, async move |this, cx| {
            let status = cx.background_spawn(async { host_search::status() }).await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.status = Some(status);
                this.checking = false;
                this.task = None;
                cx.notify();
            });
        });
        self.task = Some(task);
    }

    fn commit_max_results(
        &mut self, w: &mut Window, save: fn(&SearchSettings, u32) -> Option<u32>, cx: &mut Context<Self>,
    ) {
        let field = self.max_results.read(cx);
        if field.composing() { return; }
        self.limit_error = match result_limit(field.query()) {
            None => Some(INVALID_LIMIT),
            Some(value) if value == self.settings.max_results => {
                input::sync_text(&self.max_results, &value.to_string(), w, cx);
                None
            }
            Some(value) => {
                if let Some(saved) = save(&self.settings, value) {
                    self.settings.max_results = saved;
                    input::sync_text(&self.max_results, &saved.to_string(), w, cx);
                    self.receipt.confirm("上限已保存", cx);
                    None
                } else {
                    Some(SAVE_ERROR)
                }
            }
        };
        if self.limit_error.is_some() { self.receipt.clear(); }
        input::notify_after_edit(cx);
    }

    fn toggle(&mut self, which: &'static str, cx: &mut Context<Self>) {
        let ok = match which {
            "match-path" => {
                let next = !self.settings.match_path;
                let saved = self.settings.save_match_path(next);
                if saved {
                    self.settings.match_path = next;
                }
                saved
            }
            "bundled" if self.status.as_ref().is_some_and(|s| s.bundled_available) => {
                let next = !self.settings.use_bundled_everything;
                let saved = self.settings.save_use_bundled(next);
                if saved {
                    self.settings.use_bundled_everything = next;
                }
                saved
            }
            _ => false,
        };
        self.message = (!ok).then(|| "无法保存本地搜索设置".to_owned());
        cx.notify();
    }

    fn add_category(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.categories.len() >= search_settings::MAX_CATEGORIES { return; }
        let id = loop {
            let id = format!("custom-{}", self.next_custom);
            self.next_custom = self.next_custom.wrapping_add(1).max(1);
            if self.categories.iter().all(|category| category.id != id) {
                break id;
            }
        };
        let label = input::field(cx, w, "名称", "名称", 0, tr("新分类").to_owned());
        label.update(cx, |field, _| field.compact = true);
        let rule = input::field(
            cx,
            w,
            "规则，如 ext:pdf 或 folder:",
            "规则，如 ext:pdf 或 folder:",
            0,
            "ext:".to_owned(),
        );
        rule.update(cx, |field, _| field.compact = true);
        label.update(cx, |field, cx| field.focus_and_select_all(w, cx));
        self.categories.push(DraftCategory {
            id,
            original_label: String::new(),
            default_text: String::new(),
            label,
            rule,
            moved: Default::default(),
        });
        self.message = None;
        self.receipt.clear();
        cx.notify();
    }

    fn move_category(&mut self, key: gpui::EntityId, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.categories.iter().position(|c| c.label.entity_id() == key) else {
            return;
        };
        if from == to || to >= self.categories.len() {
            return;
        }
        // Keep both live editors and the original category ID together until Save.
        let mut category = self.categories.remove(from);
        category.moved.start(cx);
        self.categories.insert(to, category);
        self.message = None;
        self.receipt.clear();
        cx.notify();
    }

    fn category_snapshot(&self, cx: &App) -> Option<Vec<Category>> {
        self.categories.iter().map(|category| {
            let label = category.label.read(cx);
            let rule = category.rule.read(cx);
            if label.composing() || rule.composing() { return None; }
            Some(Category {
                id: category.id.clone(),
                label: label.query().to_owned(),
                rule: rule.query().to_owned(),
            })
        }).collect()
    }

    fn flag_category(
        &mut self, editor: Entity<input::TextInput>, which: CategoryField,
        message: &'static str, w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.message = None;
        self.receipt.clear();
        self.category_error = Some(CategoryError {
            editor: editor.entity_id(),
            message,
            _observer: cx.observe(&editor, move |this, editor, cx| {
                let input = editor.read(cx);
                if input.composing() { return; }
                let Some(error) = this.category_error.as_mut()
                    .filter(|e| e.editor == editor.entity_id()) else { return };
                match which.error(input.query()) {
                    Some(text) if text == error.message => return,
                    Some(text) => error.message = text,
                    None => this.category_error = None,
                }
                cx.notify();
            }),
        });
        self.hit = Some(search::Highlight::new("category-error", Some(&self.scroll), cx));
        w.focus(&editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_categories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending_reset.is_some() { return; }
        let Some(mut cleaned) = self.category_snapshot(cx) else { return };
        if cleaned.is_empty() {
            self.message = Some("至少保留一个分类".to_owned());
            cx.notify();
            return;
        }
        for (draft, category) in self.categories.iter().zip(&mut cleaned) {
            if let Some(message) = CategoryField::Label.error(&category.label) {
                return self.flag_category(draft.label.clone(), CategoryField::Label, message, w, cx);
            }
            if let Some(message) = CategoryField::Rule.error(&category.rule) {
                return self.flag_category(draft.rule.clone(), CategoryField::Rule, message, w, cx);
            }
            category.label = if !draft.original_label.is_empty()
                && category.label.trim() == draft.default_text
            {
                draft.original_label.clone()
            } else {
                category.label.trim().to_owned()
            };
            category.rule = category.rule.trim().to_owned();
        }
        self.commit_categories(cleaned, "分类已保存", w, cx);
    }

    fn commit_categories(
        &mut self, categories: Vec<Category>, success: &'static str,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        match (self.store_categories)(&self.settings, categories) {
            Some(saved) => {
                self.rebuild_drafts(w, cx, &saved);
                self.settings.categories = saved;
                w.focus(&self.focus, cx);
                self.message = None;
                self.receipt.confirm(success, cx);
            }
            None => self.message = Some(SAVE_ERROR.to_owned()),
        }
        cx.notify();
    }

    fn reset_categories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending_reset.is_some() { return; }
        let Some(snapshot) = self.category_snapshot(cx) else { return };
        let prompt = w.prompt(
            gpui::PromptLevel::Warning, tr("恢复默认分类？"),
            Some(tr("自定义分类和未保存的分类更改都将被覆盖。")),
            &[gpui::PromptButton::cancel(tr("取消")), gpui::PromptButton::new(tr("恢复默认分类"))], cx,
        );
        self.pending_reset = Some(cx.spawn_in(w, async move |page, cx| {
            let confirmed = matches!(prompt.await, Ok(1));
            let _ = page.update_in(cx, |this, w, cx| {
                this.pending_reset = None;
                if !confirmed { return; }
                if this.category_snapshot(cx).as_ref() != Some(&snapshot) {
                    this.message = Some("分类已更改，请重新确认".to_owned());
                    cx.notify();
                    return;
                }
                this.commit_categories(search_settings::default_categories(), "已恢复默认分类", w, cx);
            });
        }));
    }

    fn status_view(&self) -> (String, String, u32) {
        let Some(status) = self.status.as_ref().filter(|_| !self.checking) else {
            return (
                tr("检测中").to_owned(),
                tr("正在检测 Everything").to_owned(),
                0x637486,
            );
        };
        if status.ready() {
            let detail = status
                .version
                .as_ref()
                .map(|version| format!("Everything v{version}"))
                .unwrap_or_else(|| tr("Everything 运行中").to_owned());
            (tr("已就绪").to_owned(), detail, 0x36865e)
        } else if status.running && !status.query_answered {
            (
                tr("异常").to_owned(),
                tr("无法连接，请检查索引进度和运行权限").to_owned(),
                0xb42318,
            )
        } else if status.running {
            (
                tr("启动中").to_owned(),
                tr("正在加载索引，请稍后重新检查").to_owned(),
                0xc17e21,
            )
        } else {
            let detail = if status.bundled_available && self.settings.use_bundled_everything {
                tr("打开搜索窗口时会按需启动内置组件")
            } else if status.bundled_available {
                tr("请启动 Everything 或开启下方的自动启动")
            } else {
                tr("请启动 Everything 后重新检查")
            };
            (tr("未运行").to_owned(), detail.to_owned(), 0x637486)
        }
    }

    fn spot(&self, label: &str, row: Div) -> Div {
        search::mark(self.hit.as_ref(), &[label], row)
    }

    fn input_wrapper(field: &Entity<input::TextInput>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h(px(34.))
            .flex()
            .items_center()
            .rounded(general::edge(8.))
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .child(div().flex_1().min_w_0().px_2().child(field.clone()))
    }

    fn remove_category(&mut self, key: gpui::EntityId, cx: &mut Context<Self>) {
        let keys = self.categories.iter().map(|item| item.label.entity_id());
        let Some(at) = removal_index(keys, key) else { return };
        let removed = self.categories.remove(at);
        if self.category_error.as_ref().is_some_and(|e|
            e.editor == key || e.editor == removed.rule.entity_id()
        ) {
            self.category_error = None;
        }
        self.message = None;
        self.receipt.clear();
        cx.notify();
    }

    fn category_list(&self, cx: &Context<Self>) -> Div {
        let count = self.categories.len();
        let handle_width = px(26.);
        let delete_width = px(platform_win::locale::pick(52., 74., 52.));
        let mut list = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .pb(px(4.))
                .child(div().flex_none().w(handle_width))
                .child(note("名称").flex_1().min_w_0())
                .child(note("规则，如 ext:pdf 或 folder:").flex_1().min_w_0())
                .child(div().flex_none().w(px(toolbar::ORDER_ARROWS_WIDTH)))
                .child(div().flex_none().w(delete_width)),
        );
        for (index, category) in self.categories.iter().enumerate() {
            let key = category.label.entity_id();
            let error = self.category_error.as_ref();
            let bad_name = error.is_some_and(|e| e.editor == key);
            let bad_rule = error.is_some_and(|e| e.editor == category.rule.entity_id());
            let invalid = |d: Div| d.border_color(gpui::rgb(general::colors().danger));
            // Only the handle starts a drag so text selection still works in both inputs.
            let handle = toolbar::drag_handle()
                .id("category-drag")
                .h(px(34.))
                .when(count == 1, |v| v.opacity(0.35))
                .when(count > 1, |v| {
                    v.cursor(gpui::CursorStyle::OpenHand)
                        .on_drag(DragCategory(category.label.clone()), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                });
            let moves = toolbar::order_arrows(index, count, cx, move |this, to, _, cx| {
                this.move_category(key, to, cx)
            });
            let row = controls::tab_row(div())
                .id(("local-search-category", key))
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .rounded(general::edge(6.))
                .drag_over::<DragCategory>(|style, _, _, _| style.bg(gpui::rgb(general::colors().hover)))
                .on_drop::<DragCategory>(cx.listener(move |this, drag: &DragCategory, _, cx| {
                    this.move_category(drag.0.entity_id(), index, cx)
                }))
                .child(handle)
                .child(Self::input_wrapper(&category.label).when(bad_name, invalid))
                .child(Self::input_wrapper(&category.rule).when(bad_rule, invalid))
                .child(moves)
                .child(
                    action_button(("local-search-delete", key), tr("删除").into(), false, count > 1)
                        .flex_none()
                        .w(delete_width)
                        .px_0()
                        .when(count > 1, |button| {
                            button.text_color(gpui::rgb(general::colors().danger))
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_category(key, cx)))
                        }),
                );
            let row = category.moved.row(row, super::field_focus_color(), 100.);
            if let Some(error) = error.filter(|_| bad_name || bad_rule) {
                list = list.child(self.spot("category-error", div().child(row).child(
                    note(error.message).id("category-alert").role(Role::Alert)
                        .debug_selector(|| "local-search-category-error".into())
                        .pl(px(34.)).text_color(gpui::rgb(general::colors().danger)),
                )));
            } else {
                list = list.child(row);
            }
        }
        list.when(count == 0, |v| v.child(note("暂无分类").py(px(8.))))
    }
}

impl Render for Page {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (state, detail, tone) = self.status_view();
        let status_icon = if !self.checking && self.status.as_ref().is_some_and(|status| status.ready()) {
            "\u{e73e}"
        } else {
            "\u{e946}"
        };
        let bundled_available = self.status.as_ref().is_some_and(|s| s.bundled_available);
        let status_row = self
            .spot("运行状态", toolbar::entry(false))
            .child(icon(status_icon))
            .child(div().flex_1().min_w_0()
                .child(div().flex().items_center().gap(px(12.))
                    .child(div().text_size(px(14.)).child(tr("运行状态")))
                    .child(note(state).id("local-search-status").role(Role::Status).text_color(rgb(tone)))
                    .child(div().flex_1())
                    .child(action_button("local-search-check", tr("重新检查").into(), false, !self.checking)
                        .flex_none().when(!self.checking, |d| d.on_click(
                            cx.listener(|this, _, w, cx| this.refresh_status(w, cx))
                        ))))
                .child(note(detail)));
        let home = self.home.clone();
        let open_row = self
            .spot("打开本地搜索", toolbar::entry(false))
            .child(icon("\u{e721}"))
            .child(general::label(
                "打开本地搜索",
                "可在「快捷键」中绑定 Alt+F 或其他组合",
            ))
            .child(
                control("open-local-search", "打开", true)
                    .tab_index(0)
                    .on_click(cx.listener(move |_, _, w, cx| {
                        if let Some(home) = home.upgrade() {
                            home.update(cx, |home, cx| home.send(LOCAL_SEARCH, w, cx));
                        }
                    })),
            );
        let match_on = self.settings.match_path;
        let match_row = self
            .spot("匹配路径", toolbar::entry(false))
            .child(icon("\u{e8b7}"))
            .child(general::label(
                "匹配路径",
                "普通关键字同时匹配文件名与完整路径",
            ))
            .child(
                switch("search-match-path", "匹配路径", match_on)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle("match-path", cx))),
            );
        let max_input = div()
            .debug_selector(|| "local-search-limit".into())
            .flex()
            .items_center()
            .w(px(112.))
            .flex_none()
            .rounded(general::edge(6.))
            .border_1()
            .border_color(if self.limit_error.is_some() { gpui::rgb(general::colors().danger) } else { rgb(0xd7e1ec) })
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                if this.max_results.read(cx).composing() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => {
                        if result_limit(this.max_results.read(cx).query()).is_some() {
                            // Blur is the sole place that commits an edit.
                            w.focus(&this.focus, cx);
                        } else {
                            this.limit_error = Some(INVALID_LIMIT);
                            this.receipt.clear();
                            cx.notify();
                        }
                    }
                    "escape" => {
                        input::sync_text(&this.max_results, &this.settings.max_results.to_string(), w, cx);
                        this.limit_error = None;
                        w.focus(&this.focus, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .px_2()
                    .child(self.max_results.clone()),
            );
        let max_row = self
            .spot("单次结果上限", toolbar::entry(false))
            .child(icon("\u{e9d9}"))
            .child(general::label("单次结果上限", "")
                .child(note(self.limit_error.unwrap_or("每次查询最多返回的结果数量（100 - 2000）"))
                    .id("limit-hint")
                    .when(self.limit_error.is_some(), |d| d.role(Role::Alert)
                        .text_color(gpui::rgb(general::colors().danger))
                        .debug_selector(|| "local-search-limit-error".into()))))
            .child(max_input);
        let bundled_detail = match &self.status {
            None => "正在检测 Everything",
            Some(_) if bundled_available => "优先连接已有实例，未运行时按需启动",
            Some(_) => "外接模式 · 仅连接已安装的 Everything",
        };
        let bundled_row = self.spot("自动启动内置 Everything", toolbar::entry(true))
                .child(icon("\u{e7b8}"))
                .child(general::label("自动启动内置 Everything", bundled_detail))
                .when(bundled_available, |row| row.child(
                    switch("search-bundled", "自动启动内置 Everything", self.settings.use_bundled_everything)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle("bundled", cx)))));
        let settings_group = toolbar::group()
            .child(status_row)
            .child(open_row)
            .child(match_row)
            .child(max_row)
            .child(bundled_row);

        let can_add = self.categories.len() < search_settings::MAX_CATEGORIES;
        let category_group = self
            .spot(
                "搜索分类",
                toolbar::group().px(px(14.)).py(px(10.)),
            )
            .child(self.category_list(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(
                        add_button("local-search-add", "添加分类", false, can_add)
                            .when(can_add, |b| b.tab_index(0)
                                .on_click(cx.listener(|this, _, w, cx| this.add_category(w, cx))))
                            .when(!can_add, |b| b.tooltip(|_, cx| cx.new(|_|
                                crate::panel_chrome::Tooltip(tr("最多可添加 64 个分类").into())
                            ).into())),
                    )
                    .child(div().flex_1())
                    .child(
                        control("local-search-reset", "恢复默认分类", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, w, cx| this.reset_categories(w, cx))),
                    )
                    .child(
                        control("local-search-save", "保存分类", true)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, w, cx| this.save_categories(w, cx))),
                    ),
            );
        div()
            .id("local-search-settings")
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .gap(px(8.))
            .child(note(
                "使用 Everything 快速搜索本地文件，按 Ctrl+Enter 打开文件所在目录。",
            ))
            .child(toolbar::heading("搜索"))
            .child(settings_group)
            .child(toolbar::order_heading(toolbar::heading("搜索分类")))
            .child(category_group)
            .when_some(self.message.clone(), |page, message| {
                page.child(div().px(px(4.)).child(note(tr(&message).to_owned()).text_color(rgb(0xb42318))))
            })
            .when(
                self.status.as_ref().is_some_and(|status| !status.running),
                |page| {
                    page.child(
                        div().flex().items_center().gap(px(8.)).px(px(4.)).child(
                            control("local-search-help", "打开 Everything 下载页", false)
                                .tab_index(0)
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://www.voidtools.com/zh-cn/downloads/");
                                }),
                        ),
                    )
                },
            )
    }
}
