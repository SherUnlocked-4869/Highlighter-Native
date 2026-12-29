use super::*;
use highlighter_host::home::*;
use platform_win::locale::tr;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub(super) fn display(cx: &App) -> Option<Rc<dyn gpui::PlatformDisplay>> {
    let mut cursor = Default::default();
    unsafe {
        GetCursorPos(&mut cursor);
    }
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    cx.displays()
        .into_iter()
        .find(|d| u64::from(d.id()) == monitor as u64)
        .or_else(|| cx.primary_display())
}

pub(super) fn handle(window: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(raw.hwnd.get() as HWND)
}

pub(super) fn restore(window: &mut Window, cx: &mut App) {
    if let Some(Some(home)) = window.root::<Home>() {
        home.update(cx, |this, cx| this.open_requested_page(window, cx));
    }
    if let Some(hwnd) = handle(window) {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
        }
    }
    window.activate_window();
}

const MIN_HOME: (u16, u16) = (680, 450);

fn valid_home_size(&(width, height): &(u16, u16)) -> bool {
    (MIN_HOME.0..=16384).contains(&width) && (MIN_HOME.1..=16384).contains(&height)
}

fn remember_size(hwnd: HWND) {
    if let Some((width, height)) = window_frame::logical_client_size(hwnd).filter(valid_home_size) {
        save_home_window_size(width, height);
    }
}

pub(super) fn open(cx: &mut App) -> gpui::Task<()> {
    let Some(display) = display(cx) else {
        cx.quit();
        return gpui::Task::ready(());
    };
    // Windows can show the HWND before GPUI builds its root. Resolve the
    // saved values first, without keeping the UI thread or a blank HWND busy.
    let preferences = cx.background_spawn(async {
        let preferred = home_window_size().filter(valid_home_size).unwrap_or((1024, 730));
        (preferred, Initial::prepare())
    });
    open_when_ready(cx, display, preferences, Home::new)
}

fn open_when_ready<T: 'static>(
    cx: &mut App,
    display: Rc<dyn gpui::PlatformDisplay>,
    preferences: gpui::Task<((u16, u16), T)>,
    build: impl FnOnce(&mut Window, &mut Context<Home>, T) -> Home + 'static,
) -> gpui::Task<()> {
    cx.spawn(async move |cx| {
        let (preferred, prepare) = preferences.await;
        let opening = cx.update(|cx| {
            let area = display.visible_bounds().size;
            let display_id = Some(display.id());
            let fit = |(width, height): (u16, u16)| {
                size(px(f32::from(width)).min(area.width), px(f32::from(height)).min(area.height))
            };
            let bounds = Bounds::centered(display_id, fit(preferred), cx);
            cx.open_window(
                WindowOptions {
                    display_id,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(fit(MIN_HOME)),
                    titlebar: window_frame::custom_titlebar(NAME),
                    ..Default::default()
                },
                move |w, cx| cx.new(|cx| build(w, cx, prepare)),
            )
        });
        if opening.await.is_ok() {
            cx.update(|cx| cx.activate(true));
        } else {
            cx.update(|cx| cx.quit());
        }
    })
}

mod capture;
mod delay;
mod chrome;
mod controls;
use controls::{add_button, disclosure, icon_action};
pub(crate) use controls::{TabTarget, check_control, check_mark, page_heading, segment, segments, tab_navigation};
mod shots;
use highlighter_host::gallery;
mod custom;
mod about;
mod battery;
mod filter_popup;
pub(crate) use filter_popup::{Picker, PickerItems};
pub(crate) mod general;
mod output;
use general::rgb;
use crate::motion::{enter, Effect};
use output::Folder;
mod history;
mod local_search;
mod models;
mod ocr;
mod prompts;
mod recorder;
mod recording;
mod refresh;
mod search;
mod system;
pub(crate) mod updates;
mod usage;
pub(crate) mod toolbar;
use gpui::{Div, EntityInputHandler, KeyDownEvent, MouseButton, Stateful};
use platform_win::selection::ToolbarSettings;
const BATTERY_PAGE: usize = 12;
mod navigation;
mod regions;
pub(crate) use navigation::sidebar_width as workspace_rail;
use navigation::{Route, STARTUP_PAGE, PROXY_PAGE, DIAGNOSTICS_PAGE, TODO_PAGE};
mod favorites;
#[cfg(all(test, todo_view_tests))]
mod fixture;
use highlighter_host::settings::favorites::Favorites;
const TABS: [&str; 4] = ["截图", "桌面工具", "快捷键", "常用"];
const FAVORITES_TAB: usize = 3;
const SHORTCUTS_TAB: usize = 2;
type QuickCommand = (usize, &'static str, &'static str, &'static str);
// The last group is binding-only. Selection happens in the foreground app.
const QUICK_GROUPS: [&[QuickCommand]; 3] = [
    &[
        (CAPTURE, "区域截图", "自由框选、智能标注与导出", "\u{e722}"),
        (REGION_FULL, "截取全屏", "捕获鼠标所在显示器", "\u{e740}"),
        (REGION_FOCUS, "截取焦点窗口", "捕获当前活动窗口", "\u{e737}"),
        (REGION_DELAY, "延迟截图", "倒计时后开始区域截图", "\u{e916}"),
        (REGION_LONG, "长截图", "框选滚动区域并自动拼接", "\u{e74b}"),
        (
            REGION_OCR,
            "文字识别",
            "在本机识别选区文字，不发送图片",
            "\u{e8d2}",
        ),
        (
            REGION_TRANSLATE,
            "截图翻译",
            "发送识别文字和翻译指令，在贴图中显示译文",
            "\u{e8c1}",
        ),
        (
            REGION_IMAGE_TRANSLATE,
            "图片翻译",
            "将选区图片和翻译指令发送给多模态模型",
            "\u{eb9f}",
        ),
        (
            REGION_TABLE,
            "表格识别",
            "预览表格、框选复制或导出 XLSX",
            "\u{e80a}",
        ),
        (
            REGION_QR,
            "二维码识别",
            "扫描二维码内容或打开其中的链接",
            "\u{ed14}",
        ),
        (REGION_PIN, "截图贴图", "截图完成后直接贴到桌面", "\u{e718}"),
        (REGION_COPY, "截图并复制", "完成选区后立即复制", "\u{e8c8}"),
        (REGION_FAST, "截图并快速保存", "将选区直接保存为 PNG", "\u{e74e}"),
        (REGION_SAVE_AS, "截图并另存为", "选择截图文件名及保存位置", "\u{e792}"),
    ],
    &[
        (TODO_QUICK, "快记待办", "输入一条任务，回车保存并返回原窗口", "\u{e73a}"),
        (CLIPBOARD, "打开剪贴板历史", "查看、搜索和粘贴本地记录", "\u{e77f}"),
        (LOCAL_SEARCH, "打开本地搜索", "使用 Everything 快速查找本机文件并打开或定位", "\u{e721}"),
        (EXPLAIN_CLIPBOARD, "解释剪贴板文本", "先预览剪贴板文字，确认后发送给模型，不写回剪贴板", "\u{e8bd}"),
        (OPEN_GALLERY, "打开截图历史", "回顾、复制和重新编辑截图", "\u{e81c}"),
        (OPEN_PICTURES, "打开截图导出目录", "打开默认截图保存位置", "\u{e8da}"),
        (PIN_LOCAL, "贴出本地图片", "选择图片并固定到桌面", "\u{e718}"),
        (FULL_SCREEN_DRAW, "全屏画布", "在白色全屏画布中绘制", "\u{e70f}"),
        (TOGGLE_PINS, "显示或隐藏全部贴图", "批量控制桌面贴图", "\u{e7b3}"),
        (EXIT_THROUGH, "退出全部贴图穿透", "立即让所有贴图退出点击穿透状态", "\u{e718}"),
        (RECORD_TOGGLE, "开始/停止录制", "切换全屏录制：空闲时开始，录制中停止", "\u{e714}"),
        (RECORD_TOGGLE_PAUSE, "暂停/继续录制", "暂停或继续当前录制；未录制时无效", "\u{e769}"),
        (TOGGLE_PROXY, "翻译代理开关", "启动或停止 Index-Translate 本地代理（沉浸式翻译用）", "\u{e945}"),
    ],
    &[
        (SELECTION_KEY, "呼出划词工具栏", "选中文字后用快捷键呼出工具栏", "\u{e8d2}"),
    ],
];

fn old_action_name(command: usize) -> &'static str {
    match command {
        CAPTURE => "截图",
        REGION_PIN => "固定到屏幕",
        REGION_OCR => "文本识别",
        REGION_TRANSLATE => "文本识别翻译",
        REGION_COPY => "复制到剪贴板",
        REGION_FOCUS => "当前焦点窗口",
        TODO_QUICK => "新建待办",
        LOCAL_SEARCH => "本地搜索",
        CLIPBOARD => "剪贴板历史",
        PIN_LOCAL => "固定本地图片",
        TOGGLE_PINS => "显示/隐藏所有贴图",
        OPEN_PICTURES => "打开图片目录",
        REGION_FAST => "快速保存",
        REGION_SAVE_AS => "另存为",
        EXIT_THROUGH => "取消全部穿透",
        SELECTION_KEY => "划词工具栏",
        _ => "",
    }
}

fn quick_commands() -> impl Iterator<Item = (usize, QuickCommand)> {
    QUICK_GROUPS
        .into_iter()
        .enumerate()
        .flat_map(|(tab, commands)| commands.iter().copied().map(move |command| (tab, command)))
}

// Keep preference reads and native startup separate from the view state.
struct Initial {
    general: general::General,
    folders: [output::Output; 2],
    capture_form: capture::CaptureForm,
    double_copy: bool,
    keep_shots: bool,
    favorites: Favorites,
    manual_selection: toolbar::Manual,
}

impl Initial {
    // Each open gets a fresh snapshot. The returned closure only creates
    // window-bound fields, listeners and focus handles on the UI thread.
    fn prepare() -> impl FnOnce(&mut Window, &mut Context<Home>) -> Self + Send + 'static {
        let favorites = Favorites::load();
        let general = general::General::prepare();
        let capture = capture::CaptureForm::prepare();
        let folders = [Folder::Export, Folder::History].map(output::Output::prepare);
        let double_copy = highlighter_host::settings::enabled(highlighter_host::settings::DOUBLE_COPY);
        let keep_shots = gallery::enabled();
        let manual_selection = toolbar::Manual::default();
        move |w, cx| Self {
            favorites,
            general: general(w, cx),
            capture_form: capture(w, cx),
            folders: folders.map(|attach| attach(w, cx)),
            double_copy,
            keep_shots,
            manual_selection,
        }
    }
}

struct Home {
    regions: regions::Regions,
    states: usize,
    settings_sync: refresh::SettingsSync,
    rail_model: chrome::RailModel,
    general: general::General,
    picker: filter_popup::Picker,
    system: system::System,
    folders: [output::Output; 2],
    capture_form: capture::CaptureForm,
    double_copy: bool,
    shots: Option<Entity<shots::Gallery>>,
    shots_mark: Option<shots::Bookmark>,
    keep_shots: bool,
    results_scroll: gpui::ScrollHandle,
    quick_tab: usize,
    favorites: Favorites,
    favorite_draft: Option<Favorites>,
    quick_recording: highlighter_host::recording::Status,
    quick_sync: chrome::QuickSync,
    last_settings: Route,
    last_workspace: Route,
    return_to_settings: bool,
    drawer: bool,
    rail_indicator: [motion::Indicator; 2],
    tab_indicator: motion::Indicator,
    pointed: Option<(&'static str, usize)>,
    drawer_trail: motion::Trail,
    results_trail: motion::Trail,
    delay_trail: motion::Trail,
    moved_tool: Option<(usize, motion::Pulse)>,
    receipt: motion::Receipt,
    extra_scroll: [gpui::ScrollHandle; 5],
    nav_scroll: [gpui::ScrollHandle; 2],
    nav_focus: [Vec<FocusHandle>; 2],
    quick_focus: [FocusHandle; TABS.len()],
    key_focus: [FocusHandle; KEY_COMMANDS.len()],
    quick_scroll: [gpui::ScrollHandle; TABS.len()],
    clipboard_scroll: gpui::ScrollHandle,
    capture_scroll: [gpui::ScrollHandle; capture::SECTION_COUNT],
    highlight: Option<search::Highlight>,
    delay: Option<Entity<delay::Dialog>>,
    delay_toast: Option<(u16, gpui::Task<()>)>,
    toolbar: ToolbarSettings,
    manual_selection: toolbar::Manual,
    models: Option<Entity<models::Models>>,
    about: Option<Entity<about::Page>>,
    usage: Option<Entity<usage::Usage>>,
    usage_scroll: gpui::ScrollHandle,
    local_search: Option<Entity<local_search::Page>>,
    local_search_scroll: gpui::ScrollHandle,
    video_page: Option<Entity<recording::Page>>,
    video_scroll: gpui::ScrollHandle,
    battery: Option<Entity<battery::Page>>,
    todo: Option<Entity<todo::Page>>,
    prompts: Option<prompts::Prompts>,
    clips: Option<Box<history::Controls>>,
    draft: Option<u32>,
    page: usize,
    tab: usize,
    search: Entity<input::TextInput>,
    search_query: String,
    search_return: Option<gpui::WeakFocusHandle>,
    hits: Vec<search::Hit>,
    result_limit: usize,
    active: usize,
    focus: FocusHandle,
    keys: [usize; KEY_COMMANDS.len()],
    shortcut_issues: bool,
    key_labels: [gpui::SharedString; KEY_COMMANDS.len()],
    recording: Option<usize>,
    message: Option<&'static str>,
}

/// An uncoloured Fluent mark inherits the foreground of its control, including
/// the selected, disabled and Windows high-contrast states.
pub(crate) fn fluent(text: &'static str, size: f32) -> Div {
    div()
        .flex_none()
        .font_family("Segoe Fluent Icons")
        .font_weight(gpui::FontWeight::NORMAL)
        .text_size(px(size))
        .line_height(gpui::relative(1.))
        .child(text)
}

pub(crate) fn icon(text: &'static str) -> Div {
    fluent(text, 17.).text_color(rgb(0x486783))
}
pub(crate) fn field_focus_color() -> gpui::Rgba {
    gpui::rgb(general::colors().link)
}
pub(crate) fn selected_text() -> gpui::Rgba {
    gpui::rgb(general::colors().selected_ink)
}

pub(crate) fn panel_color(color: u32) -> gpui::Rgba {
    let t = general::colors();
    gpui::rgb(match color {
        0xf3f5f8 | 0xf6f8fb | 0xf8fafc | 0xe8edf4 => t.canvas,
        0xffffff => t.surface,
        0xdbe2ea | 0xdfe6ee | 0xd6e0ec | 0xd5dce5 | 0xc5d8ee | 0xd3dae4 |
        0xc5d1e0 | 0xdce5ee | 0xd1deeb => t.divider,
        0x165fa9 | 0x165ea6 | 0x1686e5 | 0x154e87 => t.link,
        0xe9f4ff | 0xe9f2fb | 0xdcecff | 0xe5f1ff => t.selected,
        0x9c580c | 0xb7451d => t.warning,
        0xfff6ee | 0xf4f6f9 => t.raised,
        0xdceafa => t.hover,
        0x647487 | 0x64748b | 0x465d79 | 0x53657d => t.secondary,
        0x192b40 | 0x243445 | 0x192330 | 0x1e3651 => t.ink,
        _ => return rgb(color),
    })
}

pub(crate) fn text_selection() -> gpui::Rgba {
    gpui::rgb(general::colors().link).alpha(if crate::tones::high_contrast() { 0.28 } else { 0.18 })
}

pub(crate) fn input_background() -> gpui::Rgba {
    rgb(0xffffff)
}
pub(crate) fn apply_input_theme(settings: highlighter_host::settings::Appearance, w: &Window) {
    general::apply(settings, w);
}
// Only source literals are dictionary keys. In particular, a model ID or
// file name that happens to be "设置" must still be displayed verbatim.
pub(crate) struct NoteText(gpui::SharedString);
impl From<&'static str> for NoteText {
    fn from(key: &'static str) -> Self {
        Self(tr(key).into())
    }
}
impl From<String> for NoteText {
    fn from(value: String) -> Self {
        Self(value.into())
    }
}
impl From<gpui::SharedString> for NoteText {
    fn from(value: gpui::SharedString) -> Self {
        Self(value)
    }
}
pub(crate) fn note(text: impl Into<NoteText>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(0x637486))
        .child(text.into().0)
}
pub(crate) fn control(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    primary: bool,
) -> Stateful<Div> {
    action_button(id, tr(text).into(), primary, true)
}

pub(crate) fn action_button(
    id: impl Into<gpui::ElementId>,
    text: gpui::SharedString,
    primary: bool,
    enabled: bool,
) -> Stateful<Div> {
    let t = general::colors();
    let id = id.into();
    #[cfg(all(test, todo_view_tests))]
    let selector = id.to_string();
    let button = div();
    #[cfg(all(test, todo_view_tests))]
    let button = fixture::measure_label(button, selector.clone());
    #[cfg(not(all(test, todo_view_tests)))]
    let button = button.when(enabled, controls::tab_row);
    let button = button
        .id(id)
        .role(Role::Button)
        .aria_label(text.clone())
        .flex()
        .items_center()
        .justify_center()
        .h(px(if general::compact() { 28. } else { 32. }))
        .px(px(12.))
        .rounded(general::edge(6.))
        .text_size(px(13.))
        .border_1()
        .child(text);
    #[cfg(all(test, todo_view_tests))]
    let button = fixture::track(button.debug_selector(|| selector.clone()), selector);
    if !enabled {
        return button.cursor_default().bg(gpui::rgb(t.raised)).text_color(rgb(0x637486))
            .border_color(rgb(0xe0e6ee));
    }
    let button = button.tab_index(0).cursor_pointer();
    if primary {
        return motion::primary(
            button.text_color(general::on_accent()).bg(gpui::rgb(t.primary))
                .border_color(gpui::rgb(t.primary)),
            gpui::rgb(t.emphasis(false)), gpui::rgb(t.emphasis(true)), general::on_accent(),
        );
    }
    motion::interactive(button, gpui::rgb(t.ink), general::edge(6.))
        .text_color(rgb(0x20344a)).bg(rgb(0xfafcfe))
        .border_color(gpui::rgb(t.outline))
        .active(move |v| v.bg(gpui::rgb(t.pressed)))
        .focus_visible(move |v| v.border_color(gpui::rgb(t.ink)))
}

#[derive(gpui::IntoElement)]
struct SwitchTrack(bool);

struct Slide {
    from: f32,
    value: f32,
    target: f32,
    start: std::time::Instant,
}

impl gpui::RenderOnce for SwitchTrack {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = if self.0 { 1. } else { 0. };
        let now = std::time::Instant::now();
        // The parent switch already has its own stable ID. A newly visible
        // switch starts at rest and a reversal starts at the current position.
        let position = w.with_global_id("switch-thumb".into(), |id, w| {
            w.with_element_state(id, |state: Option<Slide>, w| {
                let mut state = state.unwrap_or(Slide { from: target, value: target, target, start: now });
                if state.target != target {
                    state.from = state.value;
                    state.target = target;
                    state.start = now;
                }
                if cx.reduce_motion() {
                    state.value = target;
                } else if state.value != target {
                    let t = (now.duration_since(state.start).as_secs_f32() / 0.110).min(1.);
                    if t < 1. {
                        let eased = t * t * (3. - 2. * t);
                        state.value = state.from + (target - state.from) * eased;
                        if !motion::frame(w) { state.value = target; }
                    } else {
                        state.value = target;
                    }
                }
                (state.value, state)
            })
        });
        let t = general::colors();
        let track = gpui::rgb(t.outline).blend(gpui::rgb(t.primary).alpha(position));
        div().relative().w(px(36.)).h(px(20.)).rounded_full().bg(track)
            .child(div().absolute().top(px(2.)).left(px(2. + 16. * position))
                .size(px(16.)).rounded_full()
                .bg(if self.0 { general::on_accent() } else { gpui::rgb(t.surface) }))
    }
}

fn switch(id: impl Into<gpui::ElementId>, name: &'static str, on: bool) -> Stateful<Div> {
    let switch = controls::tab_row(div())
        .id(id)
        .role(Role::Button)
        .aria_label(tr(name))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .w(px(44.))
        .h(px(28.))
        .border_1()
        .border_color(gpui::transparent_black())
        .hover(|d| d.bg(rgb(0xe3edf7)))
        .active(|d| d.bg(gpui::rgb(general::colors().pressed)))
        .focus_visible(|d| d.border_color(rgb(0x20344a)))
        .child(SwitchTrack(on));
    #[cfg(all(test, todo_view_tests))]
    let switch = fixture::track(switch, name.to_owned());
    switch
}

fn size_label(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n as f64 / 1_048_576.),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.),
    }
}

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(if general::compact() { 44. } else { 56. }))
        .px(px(16.))
        .py(px(5.))
        .flex_none()
        .rounded(general::radius())
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe0e6ee))
}
pub(crate) fn title(text: &'static str) -> Div {
    let heading = if text == "显示" {
        platform_win::locale::pick("显示", "Display", "顯示")
    } else { tr(text) };
    div()
        .mt(px(12.))
        .mb(px(6.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_size(px(15.))
        .child(heading)
}
impl Home {
    fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        prepare: impl FnOnce(&mut Window, &mut Context<Self>) -> Initial,
    ) -> Self {
        crate::window_frame::install(w, cx, None);
        crate::window_frame::on_resized(w, remember_size);
        if let Some(hwnd) = handle(w) {
            install_capture(hwnd as isize);
            let owner = hwnd as usize;
            updates::listen(w, TRAY_STATE_CHANGED, cx, move |home, cx| {
                home.read_settings(owner, false, cx);
            });
            updates::listen(w, RECORD_STATE_CHANGED, cx, move |home, cx| {
                if home.shows_recording() {
                    home.sync_quick_recording(owner, None, cx);
                } else if home.page == 11 && let Some(page) = &home.video_page {
                    page.update(cx, |page, cx| page.request_status(cx));
                }
            });
        }
        // Let the backup worker remove only its own partial files before
        // telling the tray that the last window is gone.
        let owner = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            owner.update(cx, |this, cx| {
                if let Some(page) = &this.todo
                    && !page.update(cx, |page, cx| page.can_leave(todo::Leave::Close, w, cx))
                {
                    return false;
                }
                let close = !this.close_video_editor(cx) && this.system.allow_close();
                if !close { cx.notify(); }
                close
            }).unwrap_or(true)
        });
        let search = input::field(cx, w, "搜索功能或设置", "搜索功能或设置", 1, String::new());
        search.update(cx, |field, _| field.compact = true);
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        cx.on_blur(&focus, w, |this, w, cx| {
            if this.recording.is_some() {
                this.cancel_recording(w);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_visibility(w, |this, visibility, _, cx| {
            if this.page == BATTERY_PAGE
                && let Some(page) = &this.battery
            {
                page.update(cx, |page, cx| {
                    if visibility.is_visible() {
                        page.show(cx);
                    } else {
                        page.leave();
                    }
                });
            }
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.refresh(w, cx);
                this.desktop_status(w, cx);
                this.capture_form.pins = highlighter_host::settings::pinned_tools::Slots::load();
                if this.page == 3 && this.tab == 0 {
                    this.folders[Folder::Export as usize].refresh_destination(w, cx);
                }
                if this.page == 11
                    && let Some(page) = &this.video_page
                {
                    page.update(cx, |page, cx| page.show(w, cx));
                }
                if this.page == BATTERY_PAGE
                    && w.is_visible()
                    && let Some(page) = &this.battery
                {
                    page.update(cx, |page, cx| page.show(cx));
                }
            } else {
                this.cancel_recording(w);
            }
            cx.notify();
        })
        .detach();
        let initial = prepare(w, cx);
        let mut home = Self::assemble(initial, search, focus, w, cx);
        home.refresh(w, cx);
        home.load_skin(w, cx);
        home.open_requested_page(w, cx);
        if home.current_route() == Route(0, FAVORITES_TAB) {
            home.desktop_status(w, cx);
        }
        home
    }

    fn assemble(initial: Initial, search: Entity<input::TextInput>, focus: FocusHandle, w: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.on_blur(&search.focus_handle(cx), w, |this, _, cx| {
            this.search_return = None;
            cx.notify();
        }).detach();
        cx.on_focus(&search.focus_handle(cx), w, |this, _, cx| {
            this.drawer = false;
            cx.notify();
        }).detach();
        let mut composing = false;
        cx.observe(&search, move |this, input, cx| {
            // Selection, caret and IME notifications also come through here.
            // Hide stale hits during composition, keeping the last committed list.
            let next = input.read(cx).composing();
            if next != composing {
                composing = next;
                cx.notify();
            }
            let field = input.read(cx);
            if composing || field.query().trim() == this.search_query {
                return;
            }
            let query = field.query().trim().to_lowercase();
            if this.search_query != query {
                this.search_query = query;
                this.refresh_hits(false);
                cx.notify();
            }
        })
        .detach();
        let Initial { general, folders, capture_form, double_copy, keep_shots, favorites, manual_selection } = initial;
        let quick_tab = if favorites.startup { FAVORITES_TAB } else { 0 };
        Self {
            regions: regions::Regions::new(cx),
            states: 0,
            settings_sync: Default::default(),
            rail_model: chrome::RailModel::Idle,
            general,
            picker: filter_popup::Picker::new(w, cx),
            system: system::System::default(),
            capture_form,
            folders,
            double_copy,
            shots: None,
            shots_mark: None,
            keep_shots,
            results_scroll: gpui::ScrollHandle::new(),
            quick_tab,
            favorites,
            favorite_draft: None,
            quick_recording: Default::default(),
            quick_sync: Default::default(),
            last_settings: Route(7, 0),
            last_workspace: Route(0, quick_tab),
            return_to_settings: false,
            drawer: false,
            rail_indicator: Default::default(),
            tab_indicator: Default::default(),
            pointed: None,
            drawer_trail: Default::default(),
            results_trail: Default::default(),
            delay_trail: Default::default(),
            moved_tool: None,
            receipt: Default::default(),
            extra_scroll: Default::default(),
            nav_scroll: Default::default(),
            nav_focus: navigation::focus_handles(cx),
            quick_focus: std::array::from_fn(|_| cx.focus_handle().tab_index(0).tab_stop(true)),
            key_focus: std::array::from_fn(|_| cx.focus_handle()),
            quick_scroll: Default::default(),
            clipboard_scroll: gpui::ScrollHandle::new(),
            capture_scroll: Default::default(),
            highlight: None,
            delay: None,
            delay_toast: None,
            toolbar: ToolbarSettings::default(),
            manual_selection,
            models: None,
            about: None,
            usage: None,
            usage_scroll: gpui::ScrollHandle::new(),
            local_search: None,
            local_search_scroll: gpui::ScrollHandle::new(),
            video_page: None,
            video_scroll: gpui::ScrollHandle::new(),
            battery: None,
            todo: None,
            prompts: None,
            clips: None,
            draft: None,
            page: 0,
            tab: quick_tab,
            search,
            focus,
            hits: vec![],
            search_query: String::new(),
            search_return: None,
            result_limit: search::RESULT_PAGE,
            active: 0,
            keys: [0; KEY_COMMANDS.len()],
            shortcut_issues: false,
            key_labels: std::array::from_fn(|_| "未设置".into()),
            recording: None,
            message: None,
        }
    }
    pub(crate) fn request(w: &Window, cmd: usize) -> usize {
        let Some(window) = handle(w) else { return 0 };
        Self::request_from(window, cmd)
    }
    fn request_from(window: HWND, cmd: usize) -> usize {
        let mut result = 0;
        unsafe {
            let host = FindWindowW(platform_win::HOST, std::ptr::null());
            if host.is_null() {
                return 0;
            }
            if matches!(
                cmd,
                CAPTURE
                    | RECORD_REGION
                    | FULL_SCREEN_DRAW
                    | CLIPBOARD
                    | PIN_LOCAL
                    | TOGGLE_PINS
                    | OPEN_PICTURES
                    | EXIT_THROUGH
                    | REGION_PIN..=REGION_SAVE_AS
                    | REGION_TABLE
                    | REGION_TRANSLATE
                    | REGION_IMAGE_TRANSLATE
                    | REGION_QR
                    | REGION_LONG
                    | REGION_FULL
                    | REGION_FOCUS
                    | REGION_TODO
                    | LOCAL_SEARCH
                    | TODO_QUICK
            ) || (cmd & 0xff == REGION_DELAY && cmd >> 8 <= u16::MAX as usize)
            {
                let mut pid = 0;
                GetWindowThreadProcessId(host, &mut pid);
                AllowSetForegroundWindow(pid);
                return PostMessageW(host, COMMAND, cmd, window as isize) as usize;
            }
            SendMessageTimeoutW(
                host,
                COMMAND,
                cmd,
                window as isize,
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                350,
                &mut result,
            );
        }
        result
    }
    fn send(&mut self, cmd: usize, w: &Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.message = None;
        if self.states & 128 != 0
            && !matches!(
                cmd,
                CLIPBOARD | INCLUDE_HOME..=FAST_SAVE | HIDE_HOME_ON | HIDE_HOME_OFF | LONG_DIRECTION | EXIT_THROUGH
            )
            && !(matches!(cmd, RECORD_TOGGLE | RECORD_TOGGLE_PAUSE) && self.quick_recording.active())
        {
            self.message = Some(refresh::PAUSED_ACTION);
        } else {
            let answer = Self::request(w, cmd);
            if answer == 0 {
                self.message = Some(refresh::UNAVAILABLE);
            } else if answer > 1
                && !matches!(cmd, RECORD_TOGGLE | RECORD_TOGGLE_PAUSE | RECORD_SHOW_BAR)
            {
                self.states = answer;
                self.settings_sync.edited();
            }
        }
        cx.notify();
    }
    fn explain_clipboard(&mut self, w: &Window, cx: &mut Context<Self>) {
        use std::io::Write;
        use windows_sys::Win32::System::DataExchange::{
            GetClipboardSequenceNumber, IsClipboardFormatAvailable,
        };
        self.cancel_recording(w);
        let sequence = unsafe { GetClipboardSequenceNumber() };
        self.message = if self.states & 128 != 0 {
            Some(refresh::PAUSED_ACTION)
        } else if sequence == 0 || unsafe { IsClipboardFormatAvailable(13) } == 0 {
            Some("剪贴板没有可解释的文本")
        } else if Self::request(w, CLIP_OWNER) == 0 {
            Some("请在主窗口中操作")
        } else {
            let mut events = std::io::stdout().lock();
            let signal = EXPLAIN_SIGNAL | u64::from(sequence);
            events
                .write_all(&signal.to_le_bytes())
                .and_then(|_| events.flush())
                .err()
                .map(|_| refresh::UNAVAILABLE)
        };
        cx.notify();
    }
    fn requested_page(route: usize) -> Option<(usize, Option<&'static str>)> {
        let message = highlighter_host::settings::data::result_message(route);
        let page = match route {
            OPEN_MODELS => 4,
            OPEN_GALLERY => 6,
            OPEN_TODO | OPEN_TODO_ITEM => TODO_PAGE,
            OPEN_RECORDING | OPEN_RECORDED => 11,
            _ if highlighter_host::settings::data::is_reset_result(route) => DIAGNOSTICS_PAGE,
            _ if message.is_some() => 8,
            _ => return None,
        };
        Some((page, message))
    }
    fn open_requested_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let route = Self::request(w, TAKE_ROUTE);
        let Some((page, message)) = Self::requested_page(route) else { return };
        self.navigate(page, 0, w, cx);
        if self.page != page { return; }
        if page == TODO_PAGE && let (Some(hwnd), Some(page)) = (handle(w), &self.todo) {
            let ids = highlighter_host::todo::runtime::take_reminders(hwnd);
            page.update(cx, |page, cx| page.open_request(ids, route == OPEN_TODO, w, cx));
        }
        if route == OPEN_RECORDED && let Some(page) = &self.video_page {
            page.update(cx, |page, cx| page.open_last_take(cx));
        }
        self.message = message;
    }
    fn editing_video(&self, cx: &App) -> bool {
        self.page == 11 && self.video_page.as_ref().is_some_and(|p| p.read(cx).editing())
    }

    fn close_video_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(video) = &self.video_page && video.read(cx).project_write_pending() {
            return !video.update(cx, |video, cx| video.can_leave(cx));
        }
        if !self.editing_video(cx) { return false; }
        if let Some(p) = &self.video_page {
            p.update(cx, |p, cx| p.player_close(cx));
        }
        true
    }

    fn navigate(&mut self, page: usize, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        if page != TODO_PAGE && let Some(task_page) = &self.todo {
            if !task_page.update(cx, |p, cx| p.can_leave(todo::Leave::Page(page, tab), w, cx)) {
                return;
            }
            // A closed page also releases its watcher, field contents and undo snapshot.
            self.todo = None;
        }
        if self.page == 11 && page != 11
            && let Some(video) = &self.video_page
            && !video.update(cx, |video, cx| video.can_leave(cx))
        {
            cx.notify();
            return;
        }
        self.cancel_recording(w);
        self.picker.close();
        self.save_style_slider(w, cx);
        if self.page == BATTERY_PAGE
            && page != BATTERY_PAGE
            && let Some(page) = &self.battery
        {
            page.update(cx, |page, _| page.leave());
        }
        if self.page == 9 && page != 9
            && let Some(usage) = &self.usage
        {
            usage.update(cx, |usage, cx| usage.leave(cx));
        }
        if self.page == 10 && page != 10
            && let Some(settings) = &self.local_search
        {
            settings.update(cx, |settings, cx| settings.leave(cx));
        }
        if self.page == 11 && page != 11
            && let Some(page) = &self.video_page
        {
            page.update(cx, |page, cx| page.leave(cx));
        }
        self.highlight = None;
        self.receipt.clear();
        self.moved_tool = None;
        self.pointed = None;
        self.capture_form.ocr.pending_hit = None;
        self.delay = None;
        if self.page == 4
            && page != 4
            && let Some(models) = &self.models
        {
            models.update(cx, |models, _| models.clear_hit());
        }
        if page == 6 {
            if self.shots.is_none() {
                let mark = self.shots_mark.take();
                self.shots = Some(cx.new(|cx| shots::Gallery::new(w, cx, mark)));
            }
        } else if let Some(shots) = self.shots.take() {
            self.shots_mark = shots.read(cx).bookmark(cx);
        }
        let next = Route(page, tab);
        self.favorite_draft = None;
        self.reveal_route(next);
        self.drawer = false;
        self.return_to_settings = matches!(page, 6 | 9 | 11)
            && (self.current_route().settings() || (self.return_to_settings && self.page == page));
        if next.settings() {
            self.last_settings = next;
        } else {
            self.last_workspace = next;
        }
        self.page = page;
        if page == TODO_PAGE && self.todo.is_none() {
            let tasks = cx.new(|cx| todo::Page::new(w, cx));
            cx.subscribe_in(&tasks, w, |this, _, event, w, cx| {
                match *event {
                    todo::Event::Command(cmd) => this.send(cmd, w, cx),
                    todo::Event::Leave(todo::Leave::Page(page, tab)) => this.navigate(page, tab, w, cx),
                    todo::Event::Leave(todo::Leave::Close) => {
                        if this.system.allow_close() { w.remove_window(); }
                    }
                }
            }).detach();
            self.todo = Some(tasks);
        }
        if page == 0 && tab != SHORTCUTS_TAB {
            self.quick_tab = tab;
        }
        if page == 1 {
            if let Some(p) = &mut self.prompts {
                p.refresh_efforts();
            } else {
                self.prompts = Some(prompts::Prompts::new(w, cx));
            }
        }
        if page == 2 && self.clips.is_none() {
            self.clips = history::Controls::new(w, cx);
        }
        if page == 4 && self.models.is_none() {
            let models = cx.new(|cx| models::Models::new(w, cx));
            cx.observe(&models, |home, _, cx| {
                if matches!(home.page, 0 | 4) || (home.page == 3 && home.tab != 2) {
                    cx.notify();
                }
            }).detach();
            self.models = Some(models);
        }
        if page == 4
            && let Some(models) = &self.models
        {
            models.update(cx, |models, cx| models.show(tab, w, cx));
        }
        if page == 9 {
            if self.usage.is_none() {
                let usage = cx.new(|cx| usage::Usage::new(w, cx));
                cx.observe(&usage, |_, _, cx| cx.notify()).detach();
                self.usage = Some(usage);
            }
            if let Some(usage) = self.usage.clone() {
                self.usage_scroll = usage.read(cx).scroll_handle();
                usage.update(cx, |usage, cx| usage.show(w, cx));
            }
        }
        if page == 5 && self.about.is_none() {
            let home = cx.entity().downgrade();
            self.about = Some(cx.new(|cx| about::Page::new(w, cx, home)));
        }
        if page == 10 {
            if self.local_search.is_none() {
                let home = cx.entity().downgrade();
                let settings = cx.new(|cx| local_search::Page::new(w, cx, home));
                self.local_search_scroll = settings.read(cx).scroll_handle();
                self.local_search = Some(settings);
            }
            if let Some(settings) = &self.local_search {
                self.local_search_scroll = settings.read(cx).scroll_handle();
                settings.update(cx, |settings, cx| settings.show(w, cx));
            }
        }
        if page == 11 {
            if self.video_page.is_none() {
                let owner = handle(w).unwrap_or(std::ptr::null_mut());
                let page = cx.new(|cx| recording::Page::new(w, cx, owner));
                self.video_scroll = page.read(cx).scroll_handle();
                cx.subscribe_in(&page, w, |_, _, _: &recording::EditorChanged, _, cx| cx.notify()).detach();
                self.video_page = Some(page);
            }
            if let Some(page) = &self.video_page {
                self.video_scroll = page.read(cx).scroll_handle();
                page.update(cx, |page, cx| page.show(w, cx));
            }
        }
        if page == BATTERY_PAGE {
            let battery = self.battery.get_or_insert_with(|| cx.new(battery::Page::new));
            if w.is_visible() {
                battery.update(cx, |page, cx| page.show(cx));
            }
        }
        if page == 2 {
            self.refresh(w, cx);
        }
        if page == 3 {
            if tab == 0 {
                self.folders[Folder::Export as usize].refresh_destination(w, cx);
            } else if tab == 1 {
                self.refresh_ocr_languages(w, cx);
            }
        }
        self.archive_page(page == 8, w, cx);
        if page == 8 {
            self.system.show();
        } else if page == PROXY_PAGE {
            self.show_bridge(w, cx);
        }
        self.tab = tab;
        self.desktop_status(w, cx);
        self.message = None;
        self.hits.clear();
        input::sync_text(&self.search, "", w, cx);
        if let Some(tasks) = &self.todo {
            tasks.update(cx, |tasks, cx| tasks.activate(w, cx));
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    fn setting(
        &self,
        cmd: usize,
        name: &'static str,
        detail: &'static str,
        bit: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = self.spot(name, row()).child(general::label(name, detail));
        if self.states == 0 {
            return row.child(self.pending_switch(name));
        }
        let on = if cmd & CLIP_SETTINGS != 0 {
            self.clipboard_draft() & (cmd as u32 & 31) != 0
        } else {
            self.states & (1 << bit) != 0
        };
        row
            .child(switch(("option", cmd), name, on).on_click(cx.listener(
                move |this, _, w, cx| {
                    if cmd & CLIP_SETTINGS != 0 {
                        this.draft = Some(this.clipboard_draft() ^ (cmd as u32 & 31));
                        this.message = None;
                        cx.notify();
                    } else {
                        this.send(cmd, w, cx);
                    }
                },
            )))
    }
    fn clipboard_draft(&self) -> u32 {
        self.draft.unwrap_or((self.states >> 16) as u32 & 31)
    }
    fn settings(&self, cx: &mut Context<Self>) -> Div {
        let box_ = div()
            .flex()
            .flex_col()
            .gap(px(if general::compact() { 4. } else { 8. }));
        match self.page {
            1 => self.toolbar_page(box_, cx),
            2 => self.clipboard_page(box_, cx),
            3 => self.capture_page(box_, cx),
            4 => box_
                .child(div().flex().gap_2().w_full()
                    .child(self.module_row(1, cx).min_w_0().flex_1())
                    .child(self.module_row(2, cx).min_w_0().flex_1()))
                .child(div().children(self.models.iter().cloned())),
            7 => self.general_page(box_, cx),
            STARTUP_PAGE => self.startup_page(box_, cx),
            8 | PROXY_PAGE | DIAGNOSTICS_PAGE => self.system_page(box_, cx),
            5 => box_
                .child(self.spot("更新源地址", div().children(self.about.iter().cloned())))
                .when(self.about.is_none(), |box_| {
                    box_
                        .child(title("Highlighter"))
                        .child(note(format!("Highlighter Native  {VERSION}")))
                }),
            10 => box_.children(self.local_search.iter().cloned()),
            11 => box_.children(self.video_page.iter().cloned()),
            BATTERY_PAGE => box_.children(self.battery.iter().cloned()),
            _ => box_
                .child(title("Highlighter"))
                .child(note(format!("Highlighter Native  {VERSION}"))),
        }
    }
}

impl Home {
    // Resolve only the displayed page. Keeping the feedback above the page's
    // scroll mask also keeps it out of the focus order and the layout flow.
    fn page_receipt<'a>(&'a self, cx: &'a App) -> Option<&'a motion::Receipt> {
        match self.page {
            4 => self.models.as_ref()?.read(cx).save_receipt(),
            9 => self.usage.as_ref()?.read(cx).save_receipt(),
            10 => self.local_search.as_ref()?.read(cx).save_receipt(),
            11 => self.video_page.as_ref()?.read(cx).save_receipt(),
            _ => None,
        }
    }
}

impl Home {
    fn page_content(&self, w: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let editing = self.editing_video(cx);
        let heading = tr(if editing { "录屏编辑器" } else { self.current_route().label() });
        let width: f32 = window_frame::breakpoint_width(w).into();
        let mut page = div()
            .id(("page", self.page * 8 + self.tab))
            .debug_selector(|| "home-page".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(if self.page == 9 || self.page == TODO_PAGE || editing { 1320. } else { 1028. }))
            .mx_auto()
            .when(!matches!(self.page, 6 | TODO_PAGE), |v| v.overflow_y_scroll())
            .when(matches!(self.page, 6 | TODO_PAGE), |v| v.flex().flex_col().overflow_hidden())
            .when_some(self.settings_scroll(), controls::tab_scroll)
            .py(px(if self.page == TODO_PAGE { 0. } else if editing { 14. } else { 18. }))
            .px(px(if editing || self.page == 9 { 14. } else if width < 800. { 16. } else { 20. }));
        if !matches!(self.page, 11 | BATTERY_PAGE | TODO_PAGE) {
            page = page.child(
                div()
                    .flex().items_center().justify_between()
                    .mb(px(10.))
                    .child(page_heading(heading, width))
                    .when(self.page == 0 && self.tab != SHORTCUTS_TAB, |d| d.child(
                        div().id("manage-shortcuts").role(Role::Button).tab_index(0)
                            .aria_label(tr("管理快捷键")).flex().items_center().gap(px(7.)).cursor_pointer()
                            .px(px(9.)).h(px(30.)).rounded(general::edge(6.))
                            .border_1().border_color(gpui::transparent_black())
                            .hover(|d| d.bg(rgb(0xe3edf7))).focus_visible(|d| d.border_color(field_focus_color()))
                            .child(icon("\u{e765}").text_size(px(16.))).child(tr("管理快捷键"))
                            .on_click(cx.listener(|this, _, w, cx| this.navigate(0, SHORTCUTS_TAB, w, cx)))
                    )),
            );
        }
        page = page.child(if self.page == 0 {
            self.quick_page(w, cx)
        } else if self.page == TODO_PAGE {
            div().flex().flex_col().flex_1().min_h_0().children(self.todo.iter().cloned())
        } else if self.page == 6 {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .children(self.shots.iter().cloned())
        } else if self.page == 9 {
            div().children(self.usage.iter().cloned())
        } else {
            self.settings(cx)
        });
        self.position_hit(page, cx)
    }
}

impl Render for Home {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.general.apply(w);
        let editing = self.editing_video(cx);
        let rail_width = navigation::sidebar_width(window_frame::breakpoint_width(w).into());
        if self.drawer && (rail_width > 0. || editing) {
            self.drawer = false;
        }
        let drawer = self.drawer;
        let results = !drawer && !self.search.read(cx).query().trim().is_empty()
            && !self.search.read(cx).composing() && self.search.focus_handle(cx).is_focused(w);
        let surface = rgb(0xffffff);
        let rail = self.settings_sync.status(self.states, self.message);
        if self.message.is_some() { self.receipt.clear(); }
        let confirmation = self.receipt.view(w, cx).or_else(|| self.page_receipt(cx)?.view(w, cx));
        div()
            .id("home")
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI Variable Text")
            .text_size(px(13.))
            .bg(general::backdrop())
            .text_color(rgb(0x152d47))
            .capture_key_down(cx.listener(Self::key))
            // A picker or the trend dialog handles Tab first. Otherwise allow
            // traversal of the page's controls, including the chart itself.
            .on_key_down(tab_navigation)
            .children(self.general.background())
            .child(self.titlebar(rail_width == 0. && !editing, w, cx))
            .child(
                div().flex().flex_1().min_h_0().w_full().when(!editing, |d| d.pb(px(6.)))
                .when(!editing && rail_width > 0., |d| d.child(self.regions.sidebar.clone()))
                .child(div().debug_selector(|| "home-pane".into()).flex_1().min_w_0().h_full().flex().flex_col()
                    .bg(self.general.surface(0xf7f9fc))
                    .when(!editing, |d| d.mr(px(6.)).when(rail_width == 0., |d| d.ml(px(6.)))
                        .rounded(general::workspace_radius()).border_1().border_color(rgb(0xd8e1eb))
                        .overflow_hidden())
                    // Host replies can arrive after the first interaction.
                    // Leave the top edge and the current pointer target alone.
                    .child(div().relative().flex().flex_col().flex_1().min_h_0().w_full()
                        .child(self.regions.page())
                        .children(confirmation))
                    .when(self.states & TRAY_UNAVAILABLE != 0, |v| {
                        v.child(self.tray_warning(cx).flex_none().mb(px(6.)))
                    })
                    .when_some(rail, |v, message| {
                        v.child(self.status_banner(message, cx).mb(px(6.)))
                    })
                    .child(self.status_rail(w, cx))),
            )
            .when(drawer, |d| d
                .child(div().absolute().left_0().right_0().bottom_0().top(px(52.)).occlude().bg(gpui::rgba(0x14212e40))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| {
                        this.drawer = false;
                        w.focus(&this.focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })))
                .child(enter(self.drawer_trail.track(div().absolute().top(px(52.)).bottom_0().left_0().w(px(232.))
                    .occlude().shadow_lg().bg(rgb(0xeef3f9)).child(self.regions.sidebar.clone())),
                    "nav-drawer", Effect::Drawer))
            )
            .children(self.drawer_trail.exit(drawer, 90., rgb(0xeef3f9)))
            .children(self.results_trail.exit(results, 70., surface))
            .children(self.delay_trail.exit(self.delay.is_some(), 90., surface))
            .when(results, |v| {
                    let width = (w.viewport_size().width - px(16.)).min(px(440.));
                    v.child(enter(
                        self.results_trail.track(div()
                            .absolute()
                            .id("search-results")
                            .debug_selector(|| "home-search-results".into())
                            .top(px(46.))
                            .role(Role::List)
                            .occlude()
                            .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, w, cx| {
                                // Keep the search input and window controls usable.
                                if event.position.y < px(52.) { return; }
                                w.prevent_default();
                                cx.stop_propagation();
                                w.focus(&this.focus, cx);
                                cx.notify();
                            }))
                            .max_h((w.viewport_size().height - px(68.)).min(px(420.)))
                            .overflow_y_scroll()
                            .track_scroll(&self.results_scroll)
                            .left((w.viewport_size().width - width) / 2.)
                            .w(width)
                            .p(px(6.))
                            .rounded(general::edge(10.))
                            .border_1()
                            .border_color(rgb(0xe0e6ee))
                            .shadow_lg()
                            .bg(rgb(0xffffff))
                            .when(self.hits.is_empty(), |v| {
                                v.child(note("未找到匹配的功能或设置").p_2())
                            })
                            .children(self.hits.iter().take(self.result_limit).copied().enumerate().map(
                                |(i, hit)| {
                                    let path = hit.path();
                                    div()
                                        .id(("result", i))
                                        .when(i == self.active, |d| d.debug_selector(|| "home-selected-hit".into()))
                                        .role(Role::ListItem)
                                        .aria_label(format!("{} · {path} {}", tr(hit.caption), hit.action().map(tr).unwrap_or("")))
                                        .aria_selected(i == self.active)
                                        .aria_position_in_set(i + 1)
                                        .aria_size_of_set(self.hits.len())
                                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                            w.prevent_default();
                                            cx.stop_propagation();
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .h(px(search::ROW_HEIGHT))
                                        .px(px(10.))
                                        .rounded(general::edge(6.))
                                        .cursor_pointer()
                                        .when(i == self.active, |v| v.bg(rgb(0xe0ecfa)).text_color(gpui::rgb(general::colors().selected_ink)))
                                        .when(i != self.active, |d| d.hover(|v| v.bg(rgb(0xe8f1fb))))
                                        .child(div().flex_1().min_w_0().text_ellipsis().child(tr(hit.caption)))
                                        .child(note(path).max_w(px(if hit.action().is_some() { 122. } else { 208. })).text_ellipsis()
                                            .when(i == self.active, |d| d.text_color(gpui::rgb(general::colors().selected_ink))))
                                        .when_some(hit.action(), |d, label| d.child(note(label).flex_none()
                                            .when(i == self.active, |v| v.text_color(selected_text()))))
                                        .when_some(hit.alternate(), |d, other| {
                                            let action = tr(other.action().unwrap_or("改键"));
                                            d.child(div().id(("result-other", i))
                                                .role(Role::Button)
                                                .aria_label(format!("{action} · {} · Shift+Enter", tr(other.caption)))
                                                .flex_none().px(px(7.)).py(px(3.)).rounded(general::edge(6.))
                                                .text_size(px(12.))
                                                .text_color(if i == self.active { selected_text() } else { field_focus_color() })
                                                .hover(|v| v.bg(gpui::rgb(general::colors().hover)).text_color(field_focus_color()))
                                                .child(action)
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    cx.stop_propagation();
                                                    this.open_hit(other.route.0, other.route.1, other.target(), w, cx);
                                                })))
                                        })
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.open_hit(hit.route.0, hit.route.1, hit.target(), w, cx)
                                        }))
                                },
                            ))
                            .when(self.hits.iter().take(self.result_limit).any(|h| h.alternate().is_some()), |v| {
                                v.child(note("Enter 打开主要位置，Shift+Enter 打开另一位置").px(px(10.)).py(px(5.)).text_size(px(12.)))
                            })
                            .when(self.hits.len() > self.result_limit, |d| d.child(
                                control("more-hits", "显示其余结果", false).w_full()
                                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                        w.prevent_default();
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.result_limit = this.hits.len();
                                        cx.notify();
                                    }))
                            ))),
                        "search-in", Effect::Search,
                    ))
                },
            )
            .when_some(self.delay_toast.as_ref(), |v, (seconds, _)| {
                v.child(
                    div()
                        .absolute()
                        .bottom(px(24.))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded(general::edge(8.))
                                .bg(gpui::rgb(general::colors().ink))
                                .text_color(gpui::rgb(general::colors().surface))
                                .child(platform_win::tr_format!("将在 {seconds} 秒后截图", "Capturing in {seconds} seconds", "將在 {seconds} 秒後截圖")),
                        ),
                )
            })
            .children(self.delay.iter().cloned())
    }
}
