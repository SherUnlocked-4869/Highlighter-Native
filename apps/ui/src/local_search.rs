//! Standalone local search panel. Queries Everything through the read-only host
//! client on the background executor, keeps the query window warm while hidden,
//! and releases its process after one minute out of view.
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod names;
mod placement;
mod preview;
mod query;
mod rows;
mod shelf;

use super::*;
use gpui::{
    Bounds, Context, Div,
    KeyDownEvent, MouseButton, Role, Window, WindowBounds, WindowOptions,
    div, point, prelude::*, px, size,
};
use highlighter_host::local_search::{self as search, SearchItem, Status};
use highlighter_host::settings::search::{self as search_settings, PanelPlacement, SearchSettings};
use platform_win::locale::tr;
use crate::{home::{self, general, icon}, palette::Palette};
use std::{
    collections::HashMap,
    sync::Arc,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND, SYSTEMTIME},
    Storage::FileSystem::FileTimeToLocalFileTime,
    System::Time::FileTimeToSystemTime,
    UI::WindowsAndMessaging::{
        GetForegroundWindow, HWND_TOP, RemovePropW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetPropW,
        SetWindowPos,
    },
};

const RECLAIM_AFTER: Duration = Duration::from_secs(60);
type Icons = HashMap<String, Option<Arc<gpui::Image>>>;

fn sort_label(mode: &str) -> &'static str {
    match mode {
        "modified-asc" => "按修改时间升序",
        "name-asc" => "按名称升序",
        "name-desc" => "按名称降序",
        "path-asc" => "按路径升序",
        "path-desc" => "按路径降序",
        "size-asc" => "按大小升序",
        "size-desc" => "按大小降序",
        _ => "按修改时间降序",
    }
}
fn sort_field_label(mode: &str) -> &'static str {
    match mode {
        "name-asc" | "name-desc" => "名称",
        "path-asc" | "path-desc" => "路径",
        "size-asc" | "size-desc" => "大小",
        _ => "修改时间",
    }
}
fn sort_ascending(mode: &str) -> bool {
    mode.ends_with("-asc")
}

fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut index = 0;
    while value >= 1024. && index + 1 < units.len() {
        value /= 1024.;
        index += 1;
    }
    if index == 0 {
        format!("{} {}", bytes, units[index])
    } else {
        format!("{value:.1} {}", units[index])
    }
}

fn format_time(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let ticks = ms
        .saturating_add(11_644_473_600_000)
        .saturating_mul(10_000);
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        if FileTimeToLocalFileTime(&filetime, &mut local) == 0
            || FileTimeToSystemTime(&local, &mut st) == 0
        {
            return String::new();
        }
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
    )
}

pub(super) struct Search {
    focus: FocusHandle,
    sort_picker: home::Picker,
    palette: Palette,
    input: Entity<input::TextInput>,
    keyword: String,
    settings: SearchSettings,
    categories: Vec<search_settings::Category>,
    active_category: usize,
    indicator: crate::motion::Indicator,
    initial_activation: bool,
    status: Option<Status>,
    status_busy: bool,
    status_wait: Option<crate::motion::Waiting>,
    status_task: Option<gpui::Task<()>>,
    results: Rc<Vec<SearchItem>>,
    total: u32,
    visible: usize,
    result_keyword: Option<String>,
    waiting: crate::motion::Waiting,
    active: Option<usize>,
    searching: bool,
    error: Option<String>,
    queries: query::Queries,
    retry_query: bool,
    scroll: gpui::UniformListScrollHandle,
    preview: Option<preview::PreviewState>,
    preview_jobs: preview::Jobs,
    reclaim_task: Option<gpui::Task<()>>,
    shelf: shelf::Shelf,
    names: Option<names::Review>,
    icons: Rc<Icons>,
    icon_tasks: HashMap<String, gpui::Task<()>>,
    press: Option<(usize, gpui::Point<gpui::Pixels>)>,
    suppress_click: bool,
    notice: Option<String>,
}

// Consume the host's foreground grant on the real panel, once per open.
// Keep it in the normal z-order so switching away still dismisses it.
fn present(hwnd: HWND) {
    unsafe {
        placement::fit_on_open(hwnd);
        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_NOACTIVATE);
        if GetForegroundWindow() != hwnd {
            SetForegroundWindow(hwnd);
        }
    }
}

pub(super) fn launch() {
    window_frame::run(move |cx: &mut App| {
        input::bind(cx);
        let Some(display) = placement::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds();
        let preferred = placement::preferred_size();
        let width = px(f32::from(preferred.0)).min(area.size.width);
        let height = px(f32::from(preferred.1)).min(area.size.height);
        let x = area.origin.x + ((area.size.width - width) / 2.).max(px(0.));
        let y = area.origin.y + ((area.size.height - height) / 3.).max(px(0.));
        let bounds = Bounds::new(point(x, y), size(width, height));
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                show: false,
                focus: false,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(
                    px(f32::from(PanelPlacement::MIN.0)).min(width),
                    px(f32::from(PanelPlacement::MIN.1)).min(height),
                )),
                titlebar: window_frame::custom_titlebar("Highlighter 本地搜索"),
                ..Default::default()
            },
            |w, cx| cx.new(|cx| Search::new(w, cx)),
        );
        cx.spawn(async move |cx| {
            if let Ok(window) = opening.await {
                if let Ok(Some(hwnd)) = window.update(cx, |_, w, _| home::handle(w)) {
                    present(hwnd);
                }
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

impl Search {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        window_frame::install(w, cx, Some("Highlighter 本地搜索"));
        window_frame::on_resized(w, placement::remember_resize);
        if let Some(hwnd) = home::handle(w) {
            w.on_window_should_close(cx, move |_, _| {
                placement::remember_position(hwnd);
                true
            });
            home::updates::listen(w, search::PRESENT_PANEL, cx, move |this, cx| {
                this.initial_activation = false;
                this.reclaim_task = None;
                cx.defer(move |_| present(hwnd));
            });
            unsafe { SetPropW(hwnd, search::PANEL_PROPERTY, hwnd) };
            cx.on_release(move |_, _| {
                unsafe { RemovePropW(hwnd, search::PANEL_PROPERTY) };
            }).detach();
        }
        let mut search = Self::panel(Palette::load(w), SearchSettings::load(), w, cx);
        cx.observe(&search.input, |this, field, cx| {
            let field = field.read(cx);
            if field.composing() {
                return;
            }
            if field.query() != this.keyword {
                this.shelf.close_list();
                this.keyword = field.query().to_owned();
                this.start_query(true, cx);
            }
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.on_activate(w, cx);
            } else {
                this.dismiss(w, cx);
            }
        })
        .detach();
        w.focus(&search.input.focus_handle(cx), cx);
        search.refresh_status(cx);
        search
    }

    // Construct the view independently of native activation and Everything.
    fn panel(
        palette: Palette,
        settings: SearchSettings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sort_picker = home::Picker::new(w, cx);
        let input = input::field(
            cx,
            w,
            "搜索本地文件",
            "搜索本地文件（支持 Everything 语法，如 ext:pdf 报告）",
            0,
            String::new(),
        );
        input.update(cx, |field, _| {
            field.compact = true;
            field.embedded_right_padding = Some(px(8.));
        });
        let categories = settings.categories.clone();
        let active_category = categories
            .iter()
            .position(|category| category.id == "all")
            .unwrap_or(0);
        Self {
            focus: cx.focus_handle(),
            sort_picker,
            palette,
            input,
            keyword: String::new(),
            settings,
            categories,
            active_category,
            indicator: Default::default(),
            initial_activation: true,
            status: None,
            status_busy: false,
            status_wait: None,
            status_task: None,
            results: Rc::default(),
            total: 0,
            visible: 0,
            result_keyword: None,
            waiting: Default::default(),
            active: None,
            searching: false,
            error: None,
            queries: Default::default(),
            retry_query: false,
            scroll: gpui::UniformListScrollHandle::new(),
            preview: None,
            preview_jobs: Default::default(),
            reclaim_task: None,
            shelf: Default::default(),
            names: None,
            icons: Rc::default(),
            icon_tasks: HashMap::new(),
            press: None,
            suppress_click: false,
            notice: None,
        }
    }

    fn reload_settings(&mut self, cx: &mut Context<Self>) {
        let old_id = self
            .categories
            .get(self.active_category)
            .map(|category| category.id.clone());
        self.settings = SearchSettings::load();
        self.categories = self.settings.categories.clone();
        self.active_category = old_id
            .and_then(|id| self.categories.iter().position(|category| category.id == id))
            .or_else(|| self.categories.iter().position(|category| category.id == "all"))
            .unwrap_or(0);
        cx.notify();
    }

    fn current_rule(&self) -> String {
        self.categories
            .get(self.active_category)
            .map(|category| category.rule.clone())
            .unwrap_or_default()
    }

    fn set_active(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.active = index.filter(|index| *index < self.results.len());
        if let Some(index) = self.active {
            self.queries.selected();
            self.notice = None;
            self.scroll.scroll_to_item(index, gpui::ScrollStrategy::Nearest);
            if self.preview.is_some() {
                self.start_preview(index, cx);
                return;
            }
        }
        cx.notify();
    }

    fn activate(&mut self, index: usize, reveal: bool, cx: &mut Context<Self>) {
        let Some(item) = self.results.get(index) else {
            return;
        };
        let path = item.full_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if reveal {
                        search::reveal_path(&path)
                    } else {
                        search::open_path(&path)
                    }
                })
                .await;
            if let Err(message) = result {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(tr(message).to_owned());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn copy_result(&mut self, index: usize, file: bool, w: &Window, cx: &mut Context<Self>) {
        let Some(item) = self.results.get(index) else { return };
        if file && item.is_folder {
            return;
        }
        let result = crate::file_drag::CopyTarget::capture(w).and_then(|target| {
            if file {
                target.file(&item.full_path)
            } else {
                target.path(&item.full_path)
            }
        });
        match result {
            Ok(()) => {
                self.error = None;
                self.notice = Some(
                    tr(if file {
                        "已复制文件"
                    } else {
                        "已复制路径"
                    })
                    .to_owned(),
                );
            }
            Err(message) => {
                self.notice = None;
                self.error = Some(tr(message).to_owned());
            }
        }
        cx.notify();
    }

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.names = None;
        self.shelf.hide();
        self.notice = None;
        self.sort_picker.close();
        self.close_preview(cx);
        self.searching = false;
        self.queries.invalidate();
        self.initial_activation = false;
        self.status_task = None;
        self.status_busy = false;
        self.status_wait = None;
        self.press = None;
        if let Some(hwnd) = home::handle(w)
            && placement::hide(hwnd)
        {
            let generation = search::CacheGeneration::changed();
            let keep = search::plan_search(
                &self.keyword,
                &self.current_rule(),
                self.settings.match_path,
                self.settings.max_results,
                &self.settings.sort_mode,
            );
            cx.background_spawn(async move { generation.trim_hidden(&keep) })
                .detach();
        }
        self.schedule_reclaim(cx);
    }

    fn schedule_reclaim(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RECLAIM_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                // OLE may pump a deactivate notification during a long drag.
                // Give the basket its normal lifetime after the drop returns.
                if this.shelf.dragging {
                    return;
                }
                this.reclaim_task = None;
                cx.quit();
            });
        });
        self.reclaim_task = Some(task);
    }

    fn on_activate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        search::CacheGeneration::changed();
        self.reclaim_task = None;
        // The hidden window already loaded its palette, settings and service
        // probe before present(). A fast probe may even have finished.
        if std::mem::take(&mut self.initial_activation) {
            w.focus(&self.input.focus_handle(cx), cx);
            return;
        }
        self.palette = Palette::load(w);
        let previous = self.settings.clone();
        let previous_rule = self.current_rule();
        self.reload_settings(cx);
        let changed = previous != self.settings || previous_rule != self.current_rule();
        self.close_preview(cx);
        w.focus(&self.input.focus_handle(cx), cx);
        self.refresh_status(cx);
        if !self.keyword.trim().is_empty() && !self.input.read(cx).composing() {
            // Warm opens go through the age-limited cache, with no hidden timer.
            self.query_preserving(changed || self.retry_query, cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).composing()
            || self.sort_picker.is_open()
            || self.handle_find_key(event, w, cx)
            || self.shelf_key(event, w, cx)
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let plain = !mods.control && !mods.alt && !mods.platform;
        if key == "tab" && plain {
            home::tab_navigation(event, w, cx);
            return;
        }
        // A focused button owns its activation keys. Opening the highlighted
        // file here would swallow Enter on the clear and sort controls.
        if matches!(key, "enter" | "space")
            && !self.input.focus_handle(cx).is_focused(w)
            && !self.focus.is_focused(w)
        {
            return;
        }
        if self.searching && !matches!(key, "escape" | "f5") {
            return;
        }
        match key {
            // One physical press opens or closes one layer. Find and IME
            // already handled their own text editing above.
            "escape" if event.is_held => {}
            "space" if plain && event.is_held && self.preview.is_some() => {}
            "f5" if plain && !mods.shift => self.refresh_results(cx),
            "escape" => {
                if self.preview.is_some() {
                    self.close_preview(cx);
                } else {
                    self.dismiss(w, cx);
                }
            }
            "down" | "up" if plain => {
                if self.results.is_empty() {
                    return;
                }
                let len = self.results.len();
                let next = match (self.active, key) {
                    (None, "down") => 0,
                    (None, _) => len - 1,
                    (Some(i), "down") => (i + 1).min(len - 1),
                    (Some(i), _) => i.saturating_sub(1),
                };
                if next >= self.visible {
                    self.visible = (next + search_settings::PAGE_SIZE).min(len);
                }
                if self.active != Some(next) {
                    self.set_active(Some(next), cx);
                }
            }
            "enter" if !mods.alt && !mods.platform => {
                let index = self.queries.enter(self.active, self.results.len());
                if let Some(index) = index {
                    self.set_active(Some(index), cx);
                    self.activate(index, mods.control, cx);
                }
            }
            "space" if plain => {
                if self.preview.is_some() {
                    self.close_preview(cx);
                } else if let Some(index) = self.active {
                    self.start_preview(index, cx);
                } else {
                    return;
                }
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
    }

    fn status_text(&self, checking: bool) -> (String, bool) {
        if checking {
            return (tr("正在检测 Everything...").to_owned(), false);
        }
        let Some(status) = &self.status else {
            return ("Everything".to_owned(), false);
        };
        if status.ready() {
            let text = match &status.version {
                Some(version) => platform_win::tr_format!(
                    "Everything 已就绪 · v{version}",
                    "Everything is ready · v{version}",
                    "Everything 已就緒 · v{version}"
                ),
                None => tr("Everything 已就绪").to_owned(),
            };
            return (text, false);
        }
        if status.running && !status.query_answered {
            return (
                tr("检测到 Everything，但无法与之通信（可能正在加载索引或权限不一致）").to_owned(),
                true,
            );
        }
        if status.running {
            return (tr("Everything 尚未就绪，请稍候或重新检查").to_owned(), false);
        }
        if status.bundled_available {
            (
                tr("未检测到运行中的 Everything，打开搜索窗口时可使用系统实例或按需启动内置组件").to_owned(),
                false,
            )
        } else {
            (
                tr("未检测到运行中的 Everything，当前为外接模式，请先安装并启动 Everything").to_owned(),
                true,
            )
        }
    }

    fn set_sort_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        if self.settings.save_sort_mode(mode) {
            self.settings.sort_mode = mode.to_owned();
            self.query_preserving(false, cx);
        }
    }

    fn toggle_match_path(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.match_path;
        if self.settings.save_match_path(next) {
            self.settings.match_path = next;
            self.query_preserving(false, cx);
        }
    }

    fn clear_input(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).composing() {
            return;
        }
        self.input.update(cx, |field, cx| field.replace_all("", w, cx));
        w.focus(&self.input.focus_handle(cx), cx);
    }

    fn top_bar(&self, rail: gpui::Pixels, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let focused = self.input.focus_handle(cx).is_focused(w);
        let boxed = div()
            .id("local-search-box")
            .debug_selector(|| "search-query-box".into())
            .occlude()
            .w((w.viewport_size().width - rail - px(112.)).min(px(600.)).max(px(160.)))
            .min_w_0()
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(11.))
            .rounded(general::edge(8.))
            .border_1()
            .border_color(if focused { p.accent } else { p.outline })
            .bg(p.surface.alpha(if focused || crate::tones::high_contrast() { 1. } else { 0.70 }))
            .when(focused, |d| d.shadow_sm())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| {
                w.focus(&this.input.focus_handle(cx), cx);
            }))
            .child(
                div()
                    .flex_none()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(14.))
                    .text_color(p.muted)
                    .child("\u{e721}"),
            )
            .child(div().flex_1().min_w_0().child(self.input.clone()))
            .when(!self.keyword.is_empty(), |v| {
                v.child(
                    div()
                        .id("local-search-clear")
                        .role(Role::Button)
                        .aria_label(tr("清空"))
                        .tab_index(0)
                        .occlude()
                        .cursor_pointer()
                        .flex_none()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(p.radius.min(px(6.)))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .focus_visible(|d| d.border_color(p.accent))
                        .text_color(p.muted)
                        .hover(|d| d.bg(p.hover).text_color(p.text))
                        .child(home::fluent("\u{e8bb}", 11.))
                        .on_click(cx.listener(|this, _, w, cx| this.clear_input(w, cx))),
                )
            });
        div().flex_none().flex().items_center().h(px(52.))
            .child(window_frame::title_region().w(rail).h_full().flex_none().pl(px(14.))
                .flex().items_center().gap(px(9.)).text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(div().size(px(26.)).flex_none().flex().items_center().justify_center()
                    .rounded(general::edge(7.)).bg(p.primary)
                    .child(icon("\u{e721}").text_size(px(15.)).text_color(p.on_primary)))
                .child(tr("本地搜索")))
            .child(boxed)
            .child(window_frame::title_region().flex_1().h_full().flex().items_center()
                .justify_end().pr(px(18.)).text_color(p.muted).text_size(px(11.))
                .child(div().px(px(6.)).py(px(1.)).rounded(p.radius.min(px(4.))).border_1()
                    .border_color(p.line).child("Esc")))
    }
}
struct SearchHint(String);

impl Render for SearchHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::panel_chrome::tooltip(self.0.clone().into())
    }
}

impl Search {
    fn sidebar(&self, width: gpui::Pixels, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut items = div().id("local-search-categories").role(Role::TabList)
            .aria_label(tr("搜索分类")).flex_1().min_h_0().overflow_y_scroll()
            .flex().flex_col().gap(px(3.)).px(px(10.)).pb(px(8.));
        for (index, category) in self.categories.iter().enumerate() {
            let active = index == self.active_category;
            let label = tr(&category.label).to_owned();
            let (mark, family) = match category.id.as_str() {
                "all" => ("\u{e80a}", 0),
                "folder" => ("\u{e8b7}", 3),
                "excel" => ("\u{e9f9}", 5),
                "word" => ("\u{e8a5}", 0),
                "ppt" => ("\u{e7f4}", 3),
                "pdf" => ("\u{ea90}", 4),
                "image" => ("\u{e91b}", 2),
                "video" => ("\u{e714}", 2),
                "audio" => ("\u{e8d6}", 1),
                "archive" => ("\u{e8b7}", 3),
                _ => ("\u{e71c}", 1),
            };
            items = items.child(
                div().id(("local-search-category", index)).role(Role::Button)
                    .aria_label(label.clone()).aria_selected(active).cursor_pointer()
                    .flex_none().flex().items_center().gap(px(9.)).pr(px(8.))
                    .h(px(if p.compact { 32. } else { 38. })).rounded(general::edge(7.))
                    .text_size(px(14.))
                    .when(active, |d| d.bg(p.surface).border_1().border_color(p.line).shadow_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!active, |d| d.pl(px(1.)).pr(px(9.))
                        .hover(|s| s.bg(p.surface.alpha(0.55))).active(|s| s.bg(p.pressed)))
                    .child(if active { self.indicator.bar(index, true, p.accent) }
                        else { div().flex_none().w(px(3.)) })
                    .child(icon(mark).text_size(px(16.)).text_color(general::tool_ink(family)))
                    .child(div().flex_1().min_w_0().text_ellipsis().child(label.clone()))
                    .tooltip(move |_, cx| cx.new(|_| SearchHint(label.clone())).into())
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.active_category != index {
                            this.active_category = index;
                            this.start_query(false, cx);
                        }
                        w.focus(&this.input.focus_handle(cx), cx);
                    })),
            );
        }
        div().w(width).flex_none().h_full().flex().flex_col().gap(px(6.))
            .child(div().pl(px(16.)).text_size(px(11.)).text_color(p.muted).child(tr("搜索分类")))
            .child(items)
    }

    fn footer(&mut self, narrow: bool, waiting: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let checking = self
            .status_wait
            .as_mut()
            .is_some_and(|wait| wait.visible(true, cx));
        let (status, mut failed) = self.status_text(checking);
        let status = if self.retry_query && self.status_busy && self.status_wait.is_none() {
            status
        } else if let Some(error) = &self.error {
            failed = true;
            error.clone()
        } else if let Some(notice) = &self.notice {
            notice.clone()
        } else {
            status
        };
        let match_on = self.settings.match_path;
        let ready = !checking && self.status.as_ref().is_some_and(Status::ready);
        let tone = if failed { p.danger } else if ready { p.positive } else { p.muted };
        let total = self.total.max(self.results.len() as u32);
        let count_text = if waiting && !self.results.is_empty() {
            tr("正在搜索...").to_owned()
        } else if total == 0 {
            String::new()
        } else if narrow {
            format!("{} / {total}", self.visible)
        } else {
            platform_win::tr_format!(
                "已加载 {loaded} / 共 {total} 条结果",
                "Loaded {loaded} of {total} results",
                "已載入 {loaded} / 共 {total} 筆結果",
                loaded = self.visible,
                total = total
            )
        };
        let sort_mode = self.settings.sort_mode.as_str();
        let can_refresh = !self.searching && (!self.status_busy || !self.keyword.trim().is_empty());
        let refresh_label = if self.status.as_ref().is_some_and(|s| !s.ready())
            && self.keyword.trim().is_empty()
        {
            tr("重新检查")
        } else {
            platform_win::locale::pick("刷新 F5", "Refresh F5", "重新整理 F5")
        };
        let summary = if count_text.is_empty() {
            status.clone()
        } else {
            format!("{status} · {count_text}")
        };
        let sort_control = self.sort_picker.sort_button(
            "local-search-sort",
            format!("{} · {}", tr("排序方式"), tr(sort_label(sort_mode))),
            tr(sort_field_label(sort_mode)).to_owned(),
            platform_win::locale::pick(104., 112., 104.),
            sort_ascending(sort_mode),
            Some(sort_mode.to_owned()),
            || {
                search_settings::SORT_MODES
                    .iter()
                    .map(|mode| (Some((*mode).to_owned()), tr(sort_label(mode)).to_owned()))
                    .collect()
            },
            |this, key, w, cx| {
                if let Some(mode) = key {
                    this.set_sort_mode(&mode, cx);
                }
                w.focus(&this.input.focus_handle(cx), cx);
            },
            cx,
        );
        div()
            .debug_selector(|| "search-footer".into())
            .flex_none()
            .h(px(38.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .border_t_1()
            .border_color(p.line)
            .text_size(px(11.))
            .child(div().flex_none().size(px(6.)).rounded_full().bg(tone))
            // Only this text region changes with result count. Keep the three
            // controls under the pointer as data arrives or a query is cleared.
            .child(
                div()
                    .id("local-search-status")
                    .debug_selector(|| "search-service-status".into())
                    .role(Role::Status)
                    .aria_label(summary.clone())
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(15.))
                    .when(narrow, |d| d.flex_col())
                    .when(!narrow, |d| d.items_center().gap(px(10.)))
                    .child(div().min_w_0().text_ellipsis()
                        .when(checking && self.error.is_none() && self.notice.is_none(), |d| {
                            d.debug_selector(|| "search-service-checking".into())
                        })
                        .when(!narrow, |d| d.flex_1())
                        .text_color(if failed { p.danger } else { p.muted })
                        .child(status))
                    .when(!count_text.is_empty(), |bar| bar.child(
                        div().debug_selector(|| "search-count".into())
                            .flex_none().text_color(p.muted).text_ellipsis().child(count_text)
                    ))
                    .tooltip(move |_, cx| cx.new(|_| SearchHint(summary.clone())).into()),
            )
            .child(
                div().id("local-search-recheck").role(Role::Button)
                    .debug_selector(|| "search-recheck".into())
                    .aria_label(refresh_label).aria_keyshortcuts("F5")
                    .flex_none().flex().items_center().justify_center().h(px(26.))
                    .min_w(px(platform_win::locale::pick(54., 80., 76.)))
                    .rounded(p.radius.min(px(4.))).border_1().border_color(gpui::transparent_black())
                    .text_color(if can_refresh { p.accent } else { p.muted })
                    .child(refresh_label)
                    .when(can_refresh, |d| d.tab_index(0).cursor_pointer()
                        .focus_visible(|d| d.border_color(p.accent))
                        .hover(|d| d.bg(p.hover))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.refresh_results(cx);
                            w.focus(&this.input.focus_handle(cx), cx);
                        }))),
            )
            .child(
                div()
                    .id("local-search-match-path")
                    .debug_selector(|| "search-path".into())
                    .min_h(px(26.))
                    .role(Role::CheckBox)
                    .aria_label(tr("同时匹配文件名和完整路径"))
                    .aria_toggled(match_on.into())
                    .tab_index(0)
                    .rounded(p.radius.min(px(4.)))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|d| d.border_color(p.accent))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(|d| d.text_color(p.text))
                    .child(home::check_mark(match_on, 14.))
                    .child(tr("匹配路径"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_match_path(cx))),
            )
            .child(sort_control.debug_selector(|| "search-sort".into()))
    }
}

impl Render for Search {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.palette = Palette::current(w);
        let p = self.palette;
        if let Some(review) = self.render_names(cx) {
            return review;
        }
        let width = window_frame::breakpoint_width(w);
        let rail = px(if width < px(740.) { 140. } else { 166. });
        let work_width = width - rail - px(6.);
        let viewport = w.viewport_size();
        self.preview_jobs.set_viewport(
            f32::from(viewport.width - rail - px(6.)),
            f32::from(viewport.height),
            w.scale_factor(),
        );
        let (mut area, waiting) = self.render_results(work_width, w, cx);
        if let Some(list) = self.shelf_popup(cx) {
            area = area.child(list);
        }
        if let Some(preview) = self.render_preview(cx) {
            area = area.child(crate::motion::enter(preview, "file-preview-in", crate::motion::Effect::Overlay));
        }
        div()
            .id("local-search")
            .size_full()
            .flex()
            .flex_col()
            .bg(general::backdrop())
            .text_color(p.text)
            .text_size(px(13.))
            .font_family("Segoe UI Variable Text")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::move_basket))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_basket))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_basket))
            .child(self.top_bar(rail, w, cx))
            .child(div().flex().flex_1().min_h_0().w_full().pb(px(6.))
                .child(self.sidebar(rail, cx))
                .child(div().flex_1().min_w_0().h_full().flex().flex_col().mr(px(6.))
                    .bg(p.surface).border_1().border_color(p.line)
                    .rounded(general::workspace_radius()).overflow_hidden()
                    .child(area)
                    .when_some(self.shelf_bar(work_width, cx), |d, bar| d.child(bar))
                    .child(self.footer(work_width < px(740.), waiting, cx))))
    }
}
