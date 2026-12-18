//! 设置 → 本地搜索. Owns only the settings draft; actual queries and
//! file previews live in the standalone search window.
use super::*;
use highlighter_host::home::LOCAL_SEARCH;
use highlighter_host::local_search as host_search;
use highlighter_host::settings::search::{self as search_settings, Category, SearchSettings};
use std::rc::Rc;

struct DraftCategory {
    id: String,
    original_label: String,
    default_text: String,
    label: Entity<input::TextInput>,
    rule: Entity<input::TextInput>,
}

pub(super) struct Page {
    home: gpui::WeakEntity<Home>,
    scroll: gpui::ScrollHandle,
    settings: SearchSettings,
    categories: Vec<DraftCategory>,
    max_results: Entity<input::TextInput>,
    status: Option<host_search::Status>,
    checking: bool,
    task: Option<gpui::Task<()>>,
    next_custom: u32,
    language: platform_win::locale::Language,
    message: Option<String>,
    hit_label: Option<&'static str>,
    hit_pending: Rc<std::cell::Cell<bool>>,
    focus: FocusHandle,
}

impl Page {
    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        home: gpui::WeakEntity<Home>,
    ) -> Self {
        let settings = SearchSettings::load();
        let max_results = input::field(
            cx,
            w,
            "单次结果上限",
            "100 - 2000",
            0,
            settings.max_results.to_string(),
        );
        max_results.update(cx, |field, _| field.compact = true);
        cx.on_blur(&max_results.focus_handle(cx), w, |this: &mut Self, _, cx| {
            this.commit_max_results(None, cx);
        })
        .detach();
        let mut page = Self {
            home,
            scroll: gpui::ScrollHandle::new(),
            settings: settings.clone(),
            categories: Vec::new(),
            max_results,
            status: None,
            checking: false,
            task: None,
            next_custom: 1,
            language: platform_win::locale::current(),
            message: None,
            hit_label: None,
            hit_pending: Rc::new(std::cell::Cell::new(false)),
            focus: cx.focus_handle(),
        };
        page.rebuild_drafts(w, cx, &settings.categories);
        page
    }

    pub(super) fn scroll_handle(&self) -> gpui::ScrollHandle {
        self.scroll.clone()
    }

    fn rebuild_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>, categories: &[Category]) {
        self.categories.clear();
        for (index, category) in categories.iter().enumerate() {
            let label_text = tr(&category.label).to_owned();
            let label = input::field(cx, w, "名称", "名称", index as isize, label_text.clone());
            label.update(cx, |field, _| field.compact = true);
            let rule = input::field(
                cx,
                w,
                "规则，如 ext:pdf 或 folder:",
                "规则，如 ext:pdf 或 folder:",
                index as isize,
                category.rule.clone(),
            );
            rule.update(cx, |field, _| field.compact = true);
            self.categories.push(DraftCategory {
                id: category.id.clone(),
                original_label: category.label.clone(),
                default_text: label_text,
                label,
                rule,
            });
        }
    }

    pub(super) fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
                    let len = category.label.read(cx).query().encode_utf16().count();
                    category.label.update(cx, |field, cx| {
                        field.replace_text_in_range(Some(0..len), &next, w, cx);
                    });
                }
                category.default_text = next;
            }
        }
        self.refresh_status(w, cx);
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.checking = false;
        self.hit_label = None;
        self.hit_pending.set(false);
        cx.notify();
    }

    pub(super) fn focus_hit(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if name == "本地搜索" {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            w.refresh();
            return;
        }
        self.hit_label = Some(name);
        self.hit_pending.set(true);
        if name == "单次结果上限" {
            w.focus(&self.max_results.focus_handle(cx), cx);
        }
        cx.notify();
        w.refresh();
    }

    fn refresh_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.message = None;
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

    fn commit_max_results(&mut self, w: Option<&mut Window>, cx: &mut Context<Self>) {
        let text = self.max_results.read(cx).query().trim().to_owned();
        let value = text
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| value.round().clamp(100., 2000.) as u32)
            .unwrap_or(600);
        match self.settings.save_max_results(value) {
            Some(saved) => {
                self.settings.max_results = saved;
                if let Some(w) = w {
                    let next = saved.to_string();
                    let end = self.max_results.read(cx).query().encode_utf16().count();
                    self.max_results.update(cx, |field, cx| {
                        if field.query() != next {
                            field.replace_text_in_range(Some(0..end), &next, w, cx);
                        }
                    });
                }
                self.message = None;
            }
            None => self.message = Some("无法保存本地搜索设置".to_owned()),
        }
        cx.notify();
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
            "bundled" => {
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
        let id = loop {
            let id = format!("custom-{}", self.next_custom);
            self.next_custom = self.next_custom.wrapping_add(1).max(1);
            if self.categories.iter().all(|category| category.id != id) {
                break id;
            }
        };
        let label = input::field(cx, w, "名称", "名称", self.categories.len() as isize, tr("新分类").to_owned());
        label.update(cx, |field, _| field.compact = true);
        let rule = input::field(
            cx,
            w,
            "规则，如 ext:pdf 或 folder:",
            "规则，如 ext:pdf 或 folder:",
            self.categories.len() as isize,
            "ext:".to_owned(),
        );
        rule.update(cx, |field, _| field.compact = true);
        self.categories.push(DraftCategory {
            id,
            original_label: String::new(),
            default_text: String::new(),
            label,
            rule,
        });
        self.message = None;
        cx.notify();
    }

    fn save_categories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut cleaned = Vec::new();
        for category in &self.categories {
            let label = category.label.read(cx).query().trim().to_owned();
            let rule = category.rule.read(cx).query().trim().to_owned();
            if label.is_empty() {
                continue;
            }
            let stored_label = if !category.original_label.is_empty()
                && label == tr(&category.original_label)
            {
                category.original_label.clone()
            } else {
                label
            };
            cleaned.push(Category { id: category.id.clone(), label: stored_label, rule });
        }
        if cleaned.is_empty() {
            self.message = Some("至少保留一个分类".to_owned());
            cx.notify();
            return;
        }
        match self.settings.save_categories(cleaned) {
            Some(saved) => {
                self.settings.categories = saved.clone();
                self.rebuild_drafts(w, cx, &saved);
                w.focus(&self.focus, cx);
                self.message = Some("分类已保存".to_owned());
            }
            None => self.message = Some("无法保存本地搜索设置".to_owned()),
        }
        cx.notify();
    }

    fn reset_categories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let defaults = search_settings::default_categories();
        match self.settings.save_categories(defaults) {
            Some(saved) => {
                self.settings.categories = saved.clone();
                self.rebuild_drafts(w, cx, &saved);
                w.focus(&self.focus, cx);
                self.message = Some("已恢复默认分类".to_owned());
            }
            None => self.message = Some("无法保存本地搜索设置".to_owned()),
        }
        cx.notify();
    }

    fn status_view(&self) -> (String, String, u32) {
        let Some(status) = &self.status else {
            return (
                tr("检测中").to_owned(),
                tr("正在检测 Everything").to_owned(),
                0x52667b,
            );
        };
        if status.ready() {
            let mut detail = status
                .version
                .as_ref()
                .map(|version| format!("Everything v{version}"))
                .unwrap_or_else(|| tr("Everything 运行中").to_owned());
            if status.probe_total == 0 {
                detail.push_str(tr(" · 索引暂无内容（可能需要以管理员身份运行 Everything 或安装 Everything 服务）"));
            }
            (tr("已就绪").to_owned(), detail, 0x36865e)
        } else if status.running && !status.query_answered {
            (
                tr("异常").to_owned(),
                tr("检测到 Everything，但无法与之通信（可能正在加载索引或权限不一致）").to_owned(),
                0xb42318,
            )
        } else if status.running {
            (
                tr("启动中").to_owned(),
                tr("Everything 尚未就绪，请稍候或重新检查").to_owned(),
                0xc17e21,
            )
        } else {
            let detail = if status.bundled_available {
                tr("未检测到运行中的 Everything，打开搜索窗口时将使用系统实例或按需启动内置组件")
            } else {
                tr("未检测到运行中的 Everything，当前仅连接系统已安装的 Everything（外接模式）")
            };
            (tr("未运行").to_owned(), detail.to_owned(), 0x637486)
        }
    }

    fn spot(&self, label: &str, row: Div) -> Div {
        let Some(_hit) = self.hit_label.filter(|hit| *hit == label) else {
            return row;
        };
        let row = row.bg(rgb(0xe5f1ff)).border_color(rgb(0x4184cd));
        if !self.hit_pending.get() {
            return row;
        }
        let pending = Rc::downgrade(&self.hit_pending);
        let scroll = self.scroll.clone();
        row.on_children_prepainted(move |children, w, _| {
            let Some(first) = children.first() else { return };
            let Some(flag) = pending.upgrade() else { return };
            if !flag.replace(false) {
                return;
            }
            let mut offset = scroll.offset();
            offset.y += scroll.bounds().center().y - first.center().y;
            let scroll = scroll.clone();
            let live = pending.clone();
            w.on_next_frame(move |w, _| {
                if live.upgrade().is_some() {
                    scroll.set_offset(offset);
                    w.refresh();
                }
            });
        })
    }

    fn input_wrapper(field: &Entity<input::TextInput>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h(px(34.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .child(div().flex_1().min_w_0().px_2().child(field.clone()))
    }
}

impl Render for Page {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (state, detail, tone) = self.status_view();
        let status_icon = if self.status.as_ref().is_some_and(|status| status.ready()) {
            "\u{e73e}"
        } else {
            "\u{e946}"
        };
        let status_row = self
            .spot("运行状态", toolbar::entry(false))
            .child(icon(status_icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .child(tr("运行状态"))
                    .child(note(detail)),
            )
            .child(note(state).text_color(rgb(tone)).flex_none())
            .child(
                control("local-search-check", "重新检查", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, w, cx| this.refresh_status(w, cx))),
            );
        let home = self.home.clone();
        let open_row = self
            .spot("打开本地搜索", toolbar::entry(false))
            .child(icon("\u{e721}"))
            .child(general::label(
                "打开本地搜索",
                "也可在快捷键设置中自定义快捷键",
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
            .flex()
            .items_center()
            .w(px(112.))
            .flex_none()
            .rounded_md()
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                if this.max_results.read(cx).composing() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => {
                        this.commit_max_results(Some(w), cx);
                        w.focus(&this.focus, cx);
                    }
                    "escape" => {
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
            .child(general::label(
                "单次结果上限",
                "每次查询最多返回的结果数量（100 - 2000）",
            ))
            .child(max_input);
        let bundled_on = self.settings.use_bundled_everything;
        let bundled_available = self
            .status
            .as_ref()
            .is_some_and(|status| status.bundled_available);
        let bundled_detail = if bundled_available {
            "已检测到随包 Everything 组件；优先连接现有实例，未运行且开启此开关时按需启动。"
        } else {
            "当前版本未随包提供 Everything 或缺少许可文件，仅连接系统已有实例（外接模式）；内置启动不可用。"
        };
        let bundled_switch = switch("search-bundled", "自动启动内置 Everything", bundled_on);
        let bundled_switch = if bundled_available {
            bundled_switch
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.toggle("bundled", cx)))
        } else {
            bundled_switch.tab_stop(false).cursor_default().opacity(0.55)
        };
        let bundled_row = self
            .spot("自动启动内置 Everything", toolbar::entry(true))
            .child(icon("\u{e7b8}"))
            .child(general::label(
                "自动启动内置 Everything",
                bundled_detail,
            ))
            .child(bundled_switch);
        let settings_group = toolbar::group()
            .child(status_row)
            .child(open_row)
            .child(match_row)
            .child(max_row)
            .child(bundled_row);

        let mut list = div().flex().flex_col();
        for (index, category) in self.categories.iter().enumerate() {
            let row = div()
                .id(("local-search-category", index))
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .child(Self::input_wrapper(&category.label))
                .child(Self::input_wrapper(&category.rule))
                .child(
                    control(("local-search-delete", index), "删除", false)
                        .tab_index(0)
                        .when(self.categories.len() <= 1, |button| button.opacity(0.55))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if index < this.categories.len() {
                                this.categories.remove(index);
                                this.message = None;
                                cx.notify();
                            }
                        })),
                );
            list = list.child(row);
        }
        if self.categories.is_empty() {
            list = list.child(note("暂无分类").py(px(8.)));
        }
        let category_group = self
            .spot(
                "搜索分类",
                toolbar::group().px(px(14.)).py(px(10.)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(4.))
                    .child(div().flex_1().child(note("名称")))
                    .child(div().flex_1().child(note("规则，如 ext:pdf 或 folder:")))
                    .child(div().w(px(52.))),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(
                        control("local-search-add", "添加分类", false)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, w, cx| this.add_category(w, cx))),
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
            .child(toolbar::heading("搜索分类"))
            .child(category_group)
            .when_some(self.message.clone(), |page, message| {
                page.child(div().px(px(4.)).child(note(tr(&message).to_owned())))
            })
            .when(
                self.status.as_ref().is_some_and(|status| !status.running) && !self.checking,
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
