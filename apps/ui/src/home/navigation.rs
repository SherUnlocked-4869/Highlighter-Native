//! One directory for the rail, page headings and Ctrl+K. The numeric pair
//! belongs to the existing page controllers, never to the menu order.
use super::*;

pub(super) const STARTUP_PAGE: usize = 13;
pub(super) const PROXY_PAGE: usize = 14;
pub(super) const DIAGNOSTICS_PAGE: usize = 15;
pub(super) const TODO_PAGE: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Route(pub usize, pub usize);

#[derive(Clone, Copy)]
enum Target {
    Page(Route),
    Locate(Route, &'static str),
    Launch(usize),
}
use Target::{Launch, Locate, Page};

#[derive(Clone, Copy)]
struct Item {
    label: &'static str,
    mark: &'static str,
    target: Target,
}
const fn item(label: &'static str, mark: &'static str, target: Target) -> Item {
    Item { label, mark, target }
}
type Directory = &'static [(&'static str, &'static [Item])];
const MAIN: Directory = &[
    ("工作区", &[
        item("快捷操作", "\u{e945}", Page(Route(0, 0))),
        item("待办清单", "\u{e73a}", Page(Route(TODO_PAGE, 0))),
        item("截图历史", "\u{e81c}", Page(Route(6, 0))),
        item("录屏", "\u{e714}", Page(Route(11, 0))),
    ]),
    ("工具", &[
        item("剪贴板历史", "\u{e77f}", Launch(CLIPBOARD)),
        item("本地搜索", "\u{e721}", Launch(LOCAL_SEARCH)),
    ]),
    ("概览", &[
        item("用量统计", "\u{e9d9}", Page(Route(9, 0))),
        item("设备电量", "\u{e858}", Page(Route(BATTERY_PAGE, 0))),
    ]),
];
const SETTINGS: Directory = &[
    ("应用", &[
        item("外观与语言", "\u{e7f4}", Page(Route(7, 0))),
        item("启动与托盘", "\u{e7e8}", Page(Route(STARTUP_PAGE, 0))),
        item("快捷键", "\u{e765}", Page(Route(0, SHORTCUTS_TAB))),
    ]),
    ("工具", &[
        item("截图与保存", "\u{e722}", Page(Route(3, 0))),
        item("贴图", "\u{e718}", Page(Route(3, 2))),
        item("文字识别", "\u{e8d2}", Page(Route(3, 1))),
        item("录屏参数", "\u{e714}", Locate(Route(11, 0), "录制参数")),
        item("划词工具", "\u{e8c1}", Page(Route(1, 0))),
        item("剪贴板", "\u{e77f}", Page(Route(2, 0))),
        item("本地搜索", "\u{e721}", Page(Route(10, 0))),
        item("用量设置", "\u{e9d9}", Locate(Route(9, 0), "数据来源与统计设置")),
    ]),
    ("智能服务", &[
        item("模型与翻译", "\u{e977}", Page(Route(4, 0))),
        item("翻译代理", "\u{e968}", Page(Route(PROXY_PAGE, 0))),
    ]),
    ("维护", &[
        item("数据与备份", "\u{e950}", Page(Route(8, 0))),
        item("诊断与重置", "\u{e90f}", Page(Route(DIAGNOSTICS_PAGE, 0))),
        item("关于与更新", "\u{e946}", Page(Route(5, 0))),
    ]),
];

#[test]
fn directory_matches_route_ownership_and_resolves_links() {
    let mut routes = std::collections::HashSet::new();
    for (settings, directory) in [(false, MAIN), (true, SETTINGS)] {
        for entry in directory.iter().flat_map(|(_, items)| items.iter()) {
            if let Page(route) = entry.target {
                assert!(routes.insert(route), "duplicate page: {}", entry.label);
                assert_eq!(route.settings(), settings, "{}", entry.label);
                assert_eq!(route.label(), entry.label);
            }
        }
    }
    for (route, label, anchor) in settings_links() {
        assert!(routes.contains(&route) && !anchor.is_empty(), "{label}");
    }
    assert!(routes.contains(&Route(BATTERY_PAGE, 0)));
    assert!(!Route(BATTERY_PAGE, 0).settings());
    assert!(routes.contains(&Route(4, 0)) && Route(4, 0).settings());
    assert!(routes.contains(&Route(PROXY_PAGE, 0)) && Route(PROXY_PAGE, 0).settings());
}

pub(super) fn pages() -> impl Iterator<Item = (Route, &'static str)> {
    MAIN.iter().chain(SETTINGS).flat_map(|(_, group)| group.iter()).filter_map(|entry| {
        if let Page(route) = entry.target { Some((route, entry.label)) } else { None }
    })
}

pub(super) fn settings_links() -> impl Iterator<Item = (Route, &'static str, &'static str)> {
    SETTINGS.iter().flat_map(|(_, group)| group.iter()).filter_map(|entry| {
        if let Locate(route, anchor) = entry.target {
            Some((route, entry.label, anchor))
        } else {
            None
        }
    })
}

impl Route {
    fn root(self) -> Self {
        match self {
            Route(0, 1 | FAVORITES_TAB) | Route(4, _) => Route(self.0, 0),
            _ => self,
        }
    }
    pub(super) fn label(self) -> &'static str {
        pages().find(|(route, _)| *route == self.root()).map_or("Highlighter", |(_, name)| name)
    }
    pub(super) fn settings(self) -> bool {
        !matches!(self.root(), Route(0 | 6 | 9 | 11 | BATTERY_PAGE | TODO_PAGE, 0))
    }
    pub(super) fn aliases(self) -> &'static str {
        match self {
            Route(0, FAVORITES_TAB) => "常用 快捷操作 固定 收藏 favorites favourites pinned",
            Route(0, 1) => "快捷功能 其它 其他 桌面工具 Other Desktop tools",
            Route(0, SHORTCUTS_TAB) => "快捷功能 管理快捷键 快捷鍵 热键 熱鍵 hotkeys shortcuts",
            Route(0, _) => "快捷功能 快速功能 quick actions",
            Route(TODO_PAGE, _) => {
                "待办 任务 接下来 今天 我的清单 智能清单 未分类 收件箱 前置 提醒 待辦清單 我的清單 智能清單 未分類 todo to-do tasks my lists smart lists uncategorized inbox"
            }
            Route(2, _) => "剪贴板历史 剪貼簿歷史 clipboard history",
            Route(3, 2) => "截图与录制 截圖與錄製 Capture & recording 固定到屏幕 固定到螢幕 pin to screen",
            Route(3, 1) => "截图与录制 截圖與錄製 Capture & recording 文本识别 文字辨識 text recognition OCR",
            Route(3, _) => "截图与录制 截圖與錄製 截图与输出 截圖與輸出 螢幕擷取 Capture & recording Capture and output",
            Route(4, _) => "AI 与模型 AI 與模型 AI & models",
            Route(10, _) => "Everything 本地搜索 文件搜索 檔案搜尋 file search",
            Route(11, _) => "录制 录影 錄製 錄影 视频 影片 screen recording",
            Route(7 | STARTUP_PAGE, _) => "通用 一般 general",
            Route(DIAGNOSTICS_PAGE, _) => "通用 一般 general 系统与数据 系统数据 系統與資料 System & data",
            Route(8 | PROXY_PAGE, _) => "系统与数据 系统数据 系統與資料 System & data",
            Route(BATTERY_PAGE, _) => "外设电量 外設電量 电池 電池 蓝牙 藍牙 鼠标 滑鼠 键盘 鍵盤 耳机 耳機 麦克风 麥克風 迈从 邁從 MCHOSE 大疆 DJI Mic Mini 2.4G battery batteries bluetooth peripheral",
            _ => "",
        }
    }

    pub(super) fn group(self) -> &'static str {
        let directory = if self.settings() { SETTINGS } else { MAIN };
        directory.iter().find_map(|(group, items)| {
            items.iter().any(|item| matches!(item.target, Page(route) if route == self.root()))
                .then_some(*group)
        }).unwrap_or("")
    }
}

pub(crate) fn sidebar_width(width: f32) -> f32 {
    if width < 800. { 0. } else if width < 960. { 176. } else { 200. }
}

pub(super) fn focus_handles(cx: &Context<Home>) -> [Vec<FocusHandle>; 2] {
    [MAIN, SETTINGS].map(|directory| {
        let count = directory.iter().map(|(_, items)| items.len()).sum::<usize>();
        // Reserve one handle for the fixed Settings button outside the scroller.
        (0..=count).map(|_| cx.focus_handle().tab_index(0).tab_stop(true)).collect()
    })
}

impl Home {
    fn reveal_item(&self, settings: bool, index: usize) {
        let directory = if settings { SETTINGS } else { MAIN };
        let mut count = 0;
        for (group, (_, items)) in directory.iter().enumerate() {
            count += items.len();
            if index < count {
                // Every group contributes one non-focusable heading to the scroll area.
                self.nav_scroll[usize::from(settings)].scroll_to_item(index + group + 1);
                break;
            }
        }
    }

    pub(super) fn reveal_route(&self, route: Route) {
        let settings = route.settings();
        let directory = if settings { SETTINGS } else { MAIN };
        if let Some(index) = directory.iter().flat_map(|(_, group)| group.iter())
            .position(|item| matches!(item.target, Page(r) if r == route.root()))
        {
            self.reveal_item(settings, index);
        }
    }

    pub(super) fn toggle_drawer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.drawer = !self.drawer;
        self.picker.close();
        if self.drawer {
            let route = self.current_route().root();
            let directory = if route.settings() { SETTINGS } else { MAIN };
            let index = directory.iter().flat_map(|(_, group)| group.iter())
                .position(|item| matches!(item.target, Page(r) if r == route)).unwrap_or(0);
            self.reveal_item(route.settings(), index);
            w.focus(&self.nav_focus[usize::from(route.settings())][index], cx);
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn drawer_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let settings = self.current_route().settings();
        let focus = &self.nav_focus[usize::from(settings)];
        let n = focus.len() - usize::from(settings);
        let current = focus.iter().position(|handle| handle.is_focused(w)).unwrap_or(0);
        let mods = e.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform { return false; }
        let next = match e.keystroke.key.as_str() {
            "escape" => {
                self.toggle_drawer(w, cx);
                return true;
            }
            "home" => 0,
            "end" => n - 1,
            "up" => (current + n - 1) % n,
            "tab" if mods.shift => (current + n - 1) % n,
            "tab" | "down" => (current + 1) % n,
            _ => return false,
        };
        self.reveal_item(settings, next);
        w.focus(&focus[next], cx);
        cx.notify();
        true
    }

    pub(super) fn current_route(&self) -> Route {
        Route(self.page, self.tab)
    }

    fn open_item(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        self.drawer = false;
        match target {
            Launch(cmd) => {
                w.focus(&self.focus, cx);
                self.send(cmd, w, cx);
            }
            Locate(Route(page, tab), label) => self.open_hit(page, tab, label, w, cx),
            Page(Route(0, 0)) => self.navigate(0, self.quick_tab, w, cx),
            Page(Route(page, tab)) => self.navigate(page, tab, w, cx),
        }
    }

    pub(super) fn track_pointer(
        &self, button: Stateful<Div>, id: (&'static str, usize), cx: &Context<Self>,
    ) -> Stateful<Div> {
        button.on_hover(cx.listener(move |this, inside: &bool, _, cx| {
            let previous = this.pointed;
            if *inside {
                this.pointed = Some(id);
            } else if this.pointed == Some(id) {
                this.pointed = None;
            } else {
                return;
            }
            // Moving straight from a tile into the rail can deliver enter
            // before leave. Clear that tile as well in that case.
            if id.0 == "nav" && matches!(previous, None | Some(("nav", _))) {
                this.regions.sidebar.update(cx, |_, cx| cx.notify());
            } else {
                cx.notify();
            }
        }))
    }

    fn nav_item(&self, item: Item, index: usize, cx: &Context<Self>) -> Stateful<Div> {
        let Item { label, mark, target } = item;
        let active = matches!(target, Page(route) if route == self.current_route().root());
        let link = !matches!(target, Page(_));
        let name = tr(label);
        let accessible = match target {
            Launch(_) => format!("{} · {}", name, tr("打开独立面板")),
            Locate(_, _) => format!("{} · {}", name, tr("前往工作区")),
            Page(_) => name.to_owned(),
        };
        let directory = usize::from(self.current_route().settings());
        let pointer = ("nav", index);
        let family = match label {
            "快捷操作" | "待办清单" | "截图与保存" | "快捷键" | "本地搜索" => 0,
            "截图历史" | "外观与语言" | "模型与翻译" => 2,
            "剪贴板历史" | "剪贴板" | "贴图" | "启动与托盘" => 3,
            "录屏" | "录屏参数" | "诊断与重置" => 4,
            "设备电量" | "数据与备份" => 5,
            _ => 1,
        };
        let glyph = icon(mark).text_size(px(17.)).text_color(general::tool_ink(family));
        let button = div()
            .id(match target {
                Page(Route(page, tab)) => ("nav-page", page * 8 + tab),
                Launch(cmd) => ("nav-tool", cmd),
                Locate(Route(page, _), _) => ("nav-link", page),
            })
            .debug_selector(move || format!("nav-item-{index}"))
            .role(Role::Button)
            .track_focus(&self.nav_focus[usize::from(self.current_route().settings())][index])
            .aria_label(accessible)
            .when(!link, |d| d.aria_toggled(if active { Toggled::True } else { Toggled::False }))
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(match (self.current_route().settings(), general::compact()) {
                (true, true) => 32.,
                (false, false) => 40.,
                _ => 34.,
            }))
            .py(px(4.))
            .pr(px(8.))
            .rounded(general::edge(7.))
            .cursor_pointer()
            .text_size(px(14.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(active, |d| d.bg(self.general.surface(0xffffff))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .border_color(rgb(0xdfe5ec)).shadow_sm())
            .when(!active, |d| d.hover(|s| s.bg(rgb(0xffffff).alpha(0.55)))
                .active(|s| s.bg(gpui::rgb(general::colors().pressed))))
            .focus_visible(|s| s.border_color(rgb(0x20344a)))
            .child(if active {
                self.rail_indicator[directory].bar(index, true, field_focus_color())
            } else { div().flex_none().w(px(3.)) })
            .child(motion::lift(glyph, self.pointed == Some(pointer), 2.5))
            .child(div().flex_1().min_w_0().child(name))
            .when(link, |d| d.child(fluent("\u{e8a7}", 12.).text_color(rgb(0x637486))))
            .on_click(cx.listener(move |this, _, w, cx| this.open_item(target, w, cx)));
        self.track_pointer(button, pointer, cx)
    }

    pub(super) fn sidebar(&self, width: f32, cx: &Context<Self>) -> Div {
        let settings = self.current_route().settings();
        let mut nav = div()
            .id(if settings { "settings-nav" } else { "workspace-nav" })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.nav_scroll[usize::from(settings)])
            .px(px(10.))
            .pb(px(10.));
        let mut index = 0;
        for &(group, entries) in if settings { SETTINGS } else { MAIN } {
            // "应用" elsewhere is the Apply verb.
            let heading = if group == "应用" {
                platform_win::locale::pick("应用", "Application", "應用程式")
            } else { tr(group) };
            nav = nav.child(note(heading.to_owned()).text_size(px(12.)).pt(px(if group == "应用" || group == "工作区" { 6. } else { 15. })).pb(px(6.)).pl(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD));
            for &entry in entries {
                nav = nav.child(self.nav_item(entry, index, cx));
                index += 1;
            }
        }
        div()
            .debug_selector(|| "home-nav".into())
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(nav)
            .when(!settings, |d| d.child(
                div().flex_none().border_t_1().border_color(rgb(0x637486).alpha(0.20)).mx(px(10.)).py(px(8.))
                    .child(self.nav_item(item("设置", "\u{e713}", Page(self.last_settings)), index, cx))
            ))
    }
}
