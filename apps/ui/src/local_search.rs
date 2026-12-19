//! Standalone local search panel. Queries Everything through the read-only host
//! client on the background executor, keeps the query window warm while hidden,
//! and releases its process after one minute out of view.
mod preview;
mod query;
mod rows;

use super::*;
use gpui::{
    Bounds, Context, Div,
    KeyDownEvent, MouseButton, Role, Stateful, StyledText, Window, WindowBounds, WindowOptions,
    div, point, prelude::*, px, size,
};
use highlighter_host::local_search::{self as search, Preview, SearchItem, Status};
use highlighter_host::settings::search::{self as search_settings, SearchSettings};
use platform_win::locale::tr;
use crate::{home::{self, general, icon, note}, palette::Palette};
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
        GetForegroundWindow, HWND_TOP, IsIconic, RemovePropW, SW_HIDE, SW_RESTORE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
        SetPropW, SetWindowPos, ShowWindow,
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

enum MarkBlock {
    Heading(u8, String),
    Paragraph(String),
    ListItem { indent: usize, ordered: bool, number: String, text: String },
    Code { lang: String, lines: Vec<String> },
    Quote(String),
    Rule,
}

fn clean_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '`' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != '`' {
                    end += 1;
                }
                if end < chars.len() {
                    for c in &chars[index + 1..end] {
                        out.push(*c);
                    }
                    index = end + 1;
                } else {
                    out.push('`');
                    index += 1;
                }
            }
            '*' | '_' if chars.get(index + 1) == Some(&chars[index]) => {
                index += 2;
            }
            '[' => {
                let mut close = index + 1;
                while close < chars.len() && chars[close] != ']' && chars[close] != '\n' {
                    close += 1;
                }
                if close < chars.len()
                    && chars[close] == ']'
                    && chars.get(close + 1) == Some(&'(')
                {
                    let mut end = close + 2;
                    while end < chars.len() && chars[end] != ')' && chars[end] != '\n' {
                        end += 1;
                    }
                    if end < chars.len() && chars[end] == ')' {
                        for c in &chars[index + 1..close] {
                            out.push(*c);
                        }
                        out.push_str(" (");
                        for c in &chars[close + 2..end] {
                            out.push(*c);
                        }
                        out.push(')');
                        index = end + 1;
                        continue;
                    }
                }
                out.push(chars[index]);
                index += 1;
            }
            c => {
                out.push(c);
                index += 1;
            }
        }
    }
    out
}

fn ordered_list_item(line: &str) -> Option<(String, &str)> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 6 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some((line[..digits].to_owned(), rest.trim()))
}

fn text_block(blocks: &mut Vec<MarkBlock>, paragraph: &mut Vec<String>) {
    if paragraph.is_empty() {
        return;
    }
    blocks.push(MarkBlock::Paragraph(clean_inline(&paragraph.join(" "))));
    paragraph.clear();
}

fn parse_markdown(text: &str) -> Vec<MarkBlock> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some((_, lines)) = code.as_mut() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let (lang, lines) = code.take().unwrap_or_default();
                blocks.push(MarkBlock::Code { lang, lines });
            } else {
                lines.push(line.to_owned());
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            text_block(&mut blocks, &mut paragraph);
            let lang = trimmed.trim_start_matches(['`', '~']).trim().to_owned();
            code = Some((lang, Vec::new()));
            continue;
        }
        if trimmed.is_empty() {
            text_block(&mut blocks, &mut paragraph);
            continue;
        }
        let indent = (line.len() - trimmed.len()) / 2;
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
            text_block(&mut blocks, &mut paragraph);
            let heading = trimmed[hashes + 1..].trim().trim_end_matches('#').trim();
            blocks.push(MarkBlock::Heading(hashes as u8, clean_inline(heading)));
            continue;
        }
        if trimmed.len() >= 3
            && trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | '='))
        {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::Rule);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::Quote(clean_inline(rest.trim())));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::ListItem {
                indent,
                ordered: false,
                number: String::new(),
                text: clean_inline(rest.trim()),
            });
            continue;
        }
        if let Some((number, rest)) = ordered_list_item(trimmed) {
            text_block(&mut blocks, &mut paragraph);
            blocks.push(MarkBlock::ListItem {
                indent,
                ordered: true,
                number,
                text: clean_inline(rest),
            });
            continue;
        }
        paragraph.push(trimmed.to_owned());
    }
    if let Some((lang, lines)) = code.take() {
        blocks.push(MarkBlock::Code { lang, lines });
    }
    text_block(&mut blocks, &mut paragraph);
    blocks
}

fn preview_reason(reason: Option<&str>) -> String {
    let key = match reason {
        Some("directory") => "这是一个文件夹，不提供内容预览",
        Some("binary") => "二进制文件，无法以文本预览",
        Some("empty") => "文件为空",
        Some("unsupported") => "此文件类型暂不支持内容预览",
        Some("image-too-large") => "图片超过大小上限，未加载预览",
        Some("image-decode-failed") => "无法解码此图片，仅显示元数据",
        Some("unreadable") | Some("missing") | Some("invalid-path") => "无法读取此文件",
        _ => "无法读取此文件",
    };
    tr(key).to_owned()
}
struct PreviewState {
    name: String,
    path: String,
    loading: bool,
    payload: Option<Preview>,
    image: Option<Arc<gpui::RenderImage>>,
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
    status: Option<Status>,
    status_busy: bool,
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
    resume_query: bool,
    retry_query: bool,
    scroll: gpui::UniformListScrollHandle,
    preview: Option<PreviewState>,
    preview_jobs: preview::Jobs,
    reclaim_task: Option<gpui::Task<()>>,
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
        if IsIconic(hwnd) != 0 { ShowWindow(hwnd, SW_RESTORE); }
        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_NOACTIVATE);
        if GetForegroundWindow() != hwnd {
            SetForegroundWindow(hwnd);
        }
    }
}

pub(super) fn launch() {
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        let Some(display) = home::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds();
        let width = px(840.).min(area.size.width);
        let height = px(620.).min(area.size.height);
        let x = area.origin.x + ((area.size.width - width) / 2.).max(px(0.));
        let y = area.origin.y + ((area.size.height - height) / 3.).max(px(0.));
        let bounds = Bounds::new(point(x, y), size(width, height));
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(620.).min(width), px(420.).min(height))),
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
        if let Some(hwnd) = home::handle(w) {
            home::updates::listen(w, search::PRESENT_PANEL, cx, move |this, cx| {
                this.reclaim_task = None;
                cx.defer(move |_| present(hwnd));
            });
            unsafe { SetPropW(hwnd, search::PANEL_PROPERTY, hwnd) };
            cx.on_release(move |_, _| {
                unsafe { RemovePropW(hwnd, search::PANEL_PROPERTY) };
            }).detach();
        }
        let palette = Palette::load(w);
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
        cx.observe(&input, |this, field, cx| {
            let field = field.read(cx);
            if field.composing() {
                return;
            }
            if field.query() != this.keyword {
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
        let settings = SearchSettings::load();
        let categories = settings.categories.clone();
        let active_category = categories
            .iter()
            .position(|category| category.id == "all")
            .unwrap_or(0);
        let mut search = Self {
            focus: cx.focus_handle(),
            sort_picker,
            palette,
            input: input.clone(),
            keyword: String::new(),
            settings,
            categories,
            active_category,
            indicator: Default::default(),
            status: None,
            status_busy: false,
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
            resume_query: false,
            retry_query: false,
            scroll: gpui::UniformListScrollHandle::new(),
            preview: None,
            preview_jobs: Default::default(),
            reclaim_task: None,
            icons: Rc::default(),
            icon_tasks: HashMap::new(),
            press: None,
            suppress_click: false,
            notice: None,
        };
        w.focus(&input.focus_handle(cx), cx);
        search.refresh_status(cx);
        search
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
            self.scroll.scroll_to_item(index, gpui::ScrollStrategy::Nearest);
            if self.preview.is_some() {
                self.start_preview(index, cx);
                return;
            }
        }
        cx.notify();
    }

    fn activate(&mut self, index: usize, reveal: bool, cx: &mut Context<Self>) {
        let Some(item) = self.results.get(index).cloned() else {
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

    fn copy_path(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.results.get(index) else { return };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(item.full_path.clone()));
        self.error = None;
        self.notice = Some(tr("已复制路径").to_owned());
        cx.notify();
    }

    fn copy_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.results.get(index) else { return };
        if item.is_folder {
            return;
        }
        match crate::file_drag::copy_file_to_clipboard(&item.full_path) {
            Ok(()) => {
                self.error = None;
                self.notice = Some(tr("已复制文件").to_owned());
            }
            Err(message) => {
                self.notice = None;
                self.error = Some(tr(message).to_owned());
            }
        }
        cx.notify();
    }

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sort_picker.close();
        self.close_preview(cx);
        self.resume_query |= self.searching;
        self.searching = false;
        self.queries.invalidate();
        self.status_task = None;
        self.status_busy = false;
        self.press = None;
        if let Some(hwnd) = home::handle(w) {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RECLAIM_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                this.reclaim_task = None;
                cx.quit();
            });
        });
        self.reclaim_task = Some(task);
    }

    fn on_activate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reclaim_task = None;
        self.palette = Palette::load(w);
        let previous = self.settings.clone();
        let previous_rule = self.current_rule();
        self.reload_settings(cx);
        let changed = previous != self.settings || previous_rule != self.current_rule();
        self.close_preview(cx);
        w.focus(&self.input.focus_handle(cx), cx);
        self.refresh_status(cx);
        if !self.keyword.trim().is_empty() && (self.resume_query || changed || self.retry_query) {
            self.start_query(false, cx);
        }
        cx.notify();
    }


    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).composing() || self.sort_picker.is_open() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self.searching && key != "escape" {
            return;
        }
        let mods = event.keystroke.modifiers;
        let plain = !mods.control && !mods.alt && !mods.platform;
        match key {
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
                let index = self
                    .active
                    .or_else(|| (!self.results.is_empty()).then_some(0));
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

    fn status_text(&self) -> (String, bool) {
        let Some(status) = &self.status else {
            return (tr("正在检测 Everything...").to_owned(), false);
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
            self.query_preserving(false, true, cx);
        }
    }

    fn toggle_match_path(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.match_path;
        if self.settings.save_match_path(next) {
            self.settings.match_path = next;
            self.query_preserving(false, true, cx);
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
                        .occlude()
                        .cursor_pointer()
                        .flex_none()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .hover(|d| d.bg(p.hover).text_color(p.text))
                        .child("✕")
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
                .child(div().px(px(6.)).py(px(1.)).rounded(px(4.)).border_1()
                    .border_color(p.line).child("Esc")))
    }
}
struct SearchHint(String);

impl Render for SearchHint {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(w);
        div().max_w(px(340.)).px(px(10.)).py(px(6.)).rounded(general::edge(7.))
            .border_1().border_color(p.line).shadow_md().bg(p.surface)
            .text_size(px(12.)).text_color(p.text).child(self.0.clone())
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

    fn info_rows(&self, preview: &PreviewState) -> Vec<(&'static str, String)> {
        vec![
            (tr("名称"), preview.name.clone()),
            (tr("路径"), preview.path.clone()),
            (
                tr("大小"),
                preview
                    .payload
                    .as_ref()
                    .map(|payload| format_size(payload.size))
                    .filter(|size| !size.is_empty())
                    .unwrap_or_else(|| "—".to_owned()),
            ),
            (
                tr("修改时间"),
                preview
                    .payload
                    .as_ref()
                    .map(|payload| format_time(payload.modified_at))
                    .filter(|time| !time.is_empty())
                    .unwrap_or_else(|| "—".to_owned()),
            ),
        ]
    }

    fn render_markdown(&self, text: &str, p: Palette) -> Div {
        let blocks = parse_markdown(text);
        let total = blocks.len();
        let mut column = div().flex().flex_col().gap(px(6.)).flex_none();
        for block in blocks.iter().take(2000) {
            let element = match block {
                MarkBlock::Heading(level, text) => {
                    let size = match level {
                        1 => 19.,
                        2 => 16.,
                        3 => 14.,
                        _ => 13.,
                    };
                    div()
                        .text_size(px(size))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(text.clone())
                }
                MarkBlock::Paragraph(text) => div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .child(text.clone()),
                MarkBlock::ListItem { indent, ordered, number, text } => {
                    let gutter = if *ordered {
                        format!("{number}.")
                    } else {
                        "•".to_owned()
                    };
                    div()
                        .flex()
                        .gap(px(6.))
                        .pl(px(14. * (*indent as f32).min(4.)))
                        .child(div().flex_none().text_color(p.muted).child(gutter))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .line_height(px(19.))
                                .child(text.clone()),
                        )
                }
                MarkBlock::Code { lang, lines } => {
                    let mut body = div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.panel)
                        .px(px(10.))
                        .py(px(8.))
                        .font_family("Consolas")
                        .text_size(px(11.5))
                        .line_height(px(17.));
                    if !lang.is_empty() {
                        body = body.child(
                            div()
                                .font_family("Microsoft YaHei UI")
                                .text_size(px(10.))
                                .text_color(p.muted)
                                .child(lang.clone()),
                        );
                    }
                    for line in lines.iter().take(400) {
                        body = body.child(div().child(line.replace('\t', "    ")));
                    }
                    if lines.len() > 400 {
                        body = body.child(
                            div()
                                .font_family("Microsoft YaHei UI")
                                .text_size(px(11.))
                                .text_color(p.muted)
                                .child(tr("代码块过大，仅显示前 400 行")),
                        );
                    }
                    body
                }
                MarkBlock::Quote(text) => div()
                    .border_l_2()
                    .border_color(p.outline)
                    .pl(px(9.))
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(text.clone()),
                MarkBlock::Rule => div().h(px(1.)).w_full().bg(p.line),
            };
            column = column.child(element);
        }
        if total > 2000 {
            column = column.child(note(tr("内容较大，仅显示前 2000 个块")));
        }
        column
    }

    fn render_code(&self, text: &str, extension: &str, p: Palette) -> Div {
        let lines: Vec<&str> = text.lines().collect();
        let max_lines = 4000usize;
        let mut column = div().flex().flex_col().gap(px(2.)).flex_none();
        let label = if extension.is_empty() {
            platform_win::tr_format!(
                "{count} 行",
                "{count} lines",
                "{count} 行",
                count = lines.len()
            )
        } else {
            platform_win::tr_format!(
                "{ext} · {count} 行",
                "{ext} · {count} lines",
                "{ext} · {count} 行",
                ext = extension.to_uppercase(),
                count = lines.len()
            )
        };
        column = column.child(
            div()
                .text_size(px(10.5))
                .text_color(p.muted)
                .child(label),
        );
        let width = lines.len().min(max_lines).to_string().len().max(2);
        for (index, line) in lines.iter().take(max_lines).enumerate() {
            let number = format!("{:>width$}", index + 1);
            let text = line.replace('\t', "    ");
            column = column.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .font_family("Consolas")
                            .text_size(px(10.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child(number),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family("Consolas")
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .child(text),
                    ),
            );
        }
        if lines.len() > max_lines {
            column = column.child(note(tr("代码过长，仅显示前 4000 行")));
        }
        column
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.preview.as_ref()?;
        let p = self.palette;
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(10.))
            .child(
                div()
                    .flex_none()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .bg(p.soft)
                    .text_color(p.on_soft)
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(16.))
                    .child("\u{e721}"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(state.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .text_ellipsis()
                            .child(state.path.clone()),
                    ),
            )
            .child(
                div()
                    .id("local-search-preview-close")
                    .role(Role::Button)
                    .aria_label(tr("关闭预览"))
                    .cursor_pointer()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .text_color(p.muted)
                    .hover(|d| d.bg(p.hover).text_color(p.text))
                    .child("✕")
                    .on_click(cx.listener(|this, _, _, cx| this.close_preview(cx))),
            );
        let mut content = div()
            .id("local-search-preview-body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px(px(14.))
            .py(px(10.));
        if state.loading {
            content = content
                .items_center()
                .justify_center()
                .child(note("正在生成预览…"));
        } else if let Some(payload) = &state.payload {
            if !payload.ok {
                content = content
                    .items_center()
                    .justify_center()
                    .child(note(preview_reason(payload.reason)));
            } else if payload.kind == "image" && state.image.is_some() {
                content = content
                    .items_center()
                    .justify_center()
                    .child(
                        gpui::img(state.image.as_ref().unwrap().clone())
                            .id("local-search-preview-image")
                            .max_w_full()
                            .max_h_full()
                            .object_fit(gpui::ObjectFit::Contain),
                    );
            } else if payload.kind == "image" || payload.kind == "info" {
                let reason = if payload.kind == "image" {
                    tr("此文件类型暂不支持内容预览").to_owned()
                } else {
                    preview_reason(payload.reason)
                };
                let mut info = div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(8.))
                    .child(note(reason));
                for (label, value) in self.info_rows(state) {
                    info = info.child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .items_start()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(72.))
                                    .text_color(p.muted)
                                    .child(label),
                            )
                            .child(div().flex_1().min_w_0().child(value)),
                    );
                }
                content = content.child(info);
            } else if payload.kind == "markdown" {
                let mut block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.truncated {
                    block = block.child(note("内容过大，仅显示前 512 KiB"));
                }
                block = block.child(self.render_markdown(&payload.text, p));
                content = content.child(block);
            } else if payload.kind == "code" {
                let mut block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.truncated {
                    block = block.child(note("内容过大，仅显示前 512 KiB"));
                }
                block = block.child(self.render_code(&payload.text, &payload.extension, p));
                content = content.child(block);
            } else {
                let mut text_block = div().flex().flex_col().flex_none().gap(px(8.));
                if payload.kind == "json" && !payload.formatted {
                    text_block = text_block.child(note("不是有效的 JSON，按原文显示"));
                }
                if payload.truncated {
                    text_block = text_block.child(note("内容过大，仅显示前 512 KiB"));
                }
                text_block = text_block.child(
                    div()
                        .font_family("Consolas")
                        .text_size(px(11.5))
                        .line_height(px(17.25))
                        .child(StyledText::new(payload.text.clone())),
                );
                content = content.child(text_block);
            }
        }
        let footer_meta = state
            .payload
            .as_ref()
            .filter(|payload| payload.ok)
            .map(|payload| {
                let size = format_size(payload.size);
                let time = format_time(payload.modified_at);
                [size, time]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .unwrap_or_default();
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(14.))
            .py(px(7.))
            .border_t_1()
            .border_color(p.line)
            .text_size(px(11.))
            .text_color(p.muted)
            .child(div().min_w_0().text_ellipsis().child(footer_meta))
            .child(div().flex_none().child(tr("按空格键关闭预览")));
        Some(
            div()
                .id("local-search-preview")
                .occlude()
                .absolute()
                .left(px(10.))
                .right(px(10.))
                .top(px(4.))
                .bottom(px(6.))
                .rounded(p.radius)
                .border_1()
                .border_color(p.line)
                .bg(p.panel)
                .shadow_lg()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(header)
                .child(content)
                .child(footer),
        )
    }

    fn footer(&self, narrow: bool, waiting: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (status, mut failed) = self.status_text();
        let status = if self.retry_query && self.status_busy {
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
        let ready = self.status.as_ref().is_some_and(Status::ready);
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
            .child(
                div()
                    .id("local-search-status")
                    .role(Role::Status)
                    .aria_label(status.clone())
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_color(if failed { p.danger } else { p.muted })
                    .child(status.clone())
                    .tooltip(move |_, cx| cx.new(|_| SearchHint(status.clone())).into()),
            )
            .when(!self.status_busy && !self.searching && (!ready || self.retry_query), |bar| {
                bar.child(div().id("local-search-recheck").role(Role::Button)
                    .aria_label(tr("重新检查")).cursor_pointer().flex_none()
                    .text_color(p.accent).child(tr("重新检查"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.refresh_status(cx);
                        w.focus(&this.input.focus_handle(cx), cx);
                    })))
            })
            .child(
                div()
                    .id("local-search-match-path")
                    .role(Role::Button)
                    .aria_label(tr("同时匹配文件名和完整路径"))
                    .aria_toggled(if match_on {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(|d| d.text_color(p.text))
                    .child(
                        div()
                            .size(px(13.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if match_on { p.primary } else { p.divider })
                            .bg(if match_on {
                                p.primary
                            } else {
                                p.surface
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .text_color(p.on_primary)
                            .when(match_on, |d| d.child("✓")),
                    )
                    .child(tr("匹配路径"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_match_path(cx))),
            )
            .child(sort_control)
            .when(!count_text.is_empty(), |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_color(p.muted)
                        .child(count_text),
                )
            })
    }
}

impl Render for Search {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.palette = Palette::current(w);
        let p = self.palette;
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
            .child(self.top_bar(rail, w, cx))
            .child(div().flex().flex_1().min_h_0().w_full().pb(px(6.))
                .child(self.sidebar(rail, cx))
                .child(div().flex_1().min_w_0().h_full().flex().flex_col().mr(px(6.))
                    .bg(p.surface).border_1().border_color(p.line)
                    .rounded(general::workspace_radius()).overflow_hidden()
                    .child(area)
                    .child(self.footer(work_width < px(610.), waiting, cx))))
    }
}
