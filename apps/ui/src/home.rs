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

pub(super) fn open(cx: &mut App) -> gpui::Task<()> {
    let Some(display) = display(cx) else {
        cx.quit();
        return gpui::Task::ready(());
    };
    let area = display.visible_bounds().size;
    let display_id = Some(display.id());
    let bounds = Bounds::centered(
        display_id,
        size(px(1024.).min(area.width), px(730.).min(area.height)),
        cx,
    );
    let opening = cx.open_window(
        WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(680.).min(area.width), px(450.).min(area.height))),
            titlebar: window_frame::custom_titlebar(NAME),
            ..Default::default()
        },
        |w, cx| cx.new(|cx| Home::new(w, cx)),
    );
    cx.spawn(async move |cx| {
        if opening.await.is_ok() {
            cx.update(|cx| cx.activate(true));
        } else {
            cx.update(|cx| cx.quit());
        }
    })
}

mod capture;
mod chrome;
mod shots;
use highlighter_host::gallery;
mod custom;
mod about;
mod battery;
mod filter_popup;
mod general;
mod output;
use general::rgb;
use output::Folder;
mod history;
mod local_search;
mod models;
mod ocr;
mod prompts;
mod recorder;
mod recording;
mod search;
mod system;
mod updates;
mod usage;
pub(crate) mod toolbar;
use gpui::{Div, EntityInputHandler, KeyDownEvent, MouseButton, Stateful};
use platform_win::selection::ToolbarSettings;
const BATTERY_PAGE: usize = 12;
const PAGES: [(&str, &str); 13] = [
    ("快捷功能", "\u{e945}"),
    ("划词工具", "\u{e8d2}"),
    ("剪贴板历史", "\u{e77f}"),
    ("截图与录制", "\u{e722}"),
    ("AI 与模型", "\u{e977}"),
    ("关于", "\u{e946}"),
    ("截图历史", "\u{e81c}"),
    ("通用", "\u{e713}"),
    ("系统与数据", "\u{e950}"),
    ("用量", "\u{e9d9}"),
    ("本地搜索", "\u{e721}"),
    ("录屏", "\u{e714}"),
    ("设备电量", "\u{e858}"),
];
const TABS: [&str; 3] = ["截图", "其它", "快捷键"];
const SHORTCUTS_TAB: usize = 2;
type QuickCommand = (usize, &'static str, &'static str, &'static str);
// The launch tabs, all-shortcuts list and search share one ordered catalogue.
// The final group has no launcher: selection happens in the foreground app.
const QUICK_GROUPS: [&[QuickCommand]; TABS.len()] = [
    &[
        (CAPTURE, "截图", "自由框选、智能标注与导出", "\u{e722}"),
        (REGION_DELAY, "延迟截图", "倒计时后开始区域截图", "\u{e916}"),
        (
            REGION_PIN,
            "固定到屏幕",
            "截图完成后直接贴到桌面",
            "\u{e718}",
        ),
        (
            REGION_OCR,
            "文本识别",
            "截图后提取中文、英文等文字",
            "\u{e8d2}",
        ),
        (
            REGION_TABLE,
            "表格识别",
            "恢复截图中的行列并保存到 Excel",
            "\u{e80a}",
        ),
        (
            REGION_QR,
            "二维码识别",
            "扫描二维码内容或打开其中的链接",
            "\u{ed14}",
        ),
        (
            REGION_TRANSLATE,
            "文本识别翻译",
            "识别选区文字并在贴图原位显示译文",
            "\u{e8c1}",
        ),
        (
            REGION_COPY,
            "复制到剪贴板",
            "完成选区后立即复制",
            "\u{e8c8}",
        ),
        (REGION_LONG, "长截图", "框选滚动区域并自动拼接", "\u{e74b}"),
        (REGION_FULL, "截取全屏", "捕获鼠标所在显示器", "\u{e740}"),
        (REGION_FOCUS, "当前焦点窗口", "捕获当前活动窗口", "\u{e737}"),
    ],
    &[
        (
            LOCAL_SEARCH,
            "本地搜索",
            "使用 Everything 快速查找本机文件并打开或定位",
            "\u{e721}",
        ),
        (
            CLIPBOARD,
            "剪贴板历史",
            "查看、搜索和粘贴本地记录",
            "\u{e77f}",
        ),
        (
            EXPLAIN_CLIPBOARD,
            "解释剪贴板文本",
            "只读剪贴板并送入解释窗口，不写回剪贴板",
            "\u{e8bd}",
        ),
        (
            PIN_LOCAL,
            "固定本地图片",
            "选择图片并固定到桌面",
            "\u{e718}",
        ),
        (
            FULL_SCREEN_DRAW,
            "全屏画布",
            "在白色全屏画布中绘制",
            "\u{e70f}",
        ),
        (
            TOGGLE_PINS,
            "显示/隐藏所有贴图",
            "批量控制桌面贴图",
            "\u{e7b3}",
        ),
        (
            OPEN_PICTURES,
            "打开图片目录",
            "打开默认截图保存位置",
            "\u{e8da}",
        ),
        (
            OPEN_GALLERY,
            "打开截图历史",
            "回顾、复制和重新编辑截图",
            "\u{e81c}",
        ),
        (REGION_FAST, "快速保存", "将选区直接保存为 PNG", "\u{e74e}"),
        (
            REGION_SAVE_AS,
            "另存为",
            "选择截图文件名及保存位置",
            "\u{e792}",
        ),
        (
            EXIT_THROUGH,
            "取消全部穿透",
            "立即让所有贴图退出点击穿透状态",
            "\u{e718}",
        ),
        (
            RECORD_TOGGLE,
            "开始/停止录制",
            "切换全屏录制：空闲时开始，录制中停止",
            "\u{e714}",
        ),
        (
            RECORD_TOGGLE_PAUSE,
            "暂停/继续录制",
            "暂停或继续当前录制；未录制时无效",
            "\u{e769}",
        ),
        (
            TOGGLE_PROXY,
            "翻译代理开关",
            "启动或停止 Index-Translate 本地代理（沉浸式翻译用）",
            "\u{e945}",
        ),
    ],
    &[(
        SELECTION_KEY,
        "划词工具栏",
        "选中文字后用快捷键呼出工具栏",
        "\u{e8d2}",
    )],
];
fn quick_commands() -> impl Iterator<Item = (usize, QuickCommand)> {
    QUICK_GROUPS
        .into_iter()
        .enumerate()
        .flat_map(|(tab, commands)| commands.iter().copied().map(move |command| (tab, command)))
}

struct Home {
    states: usize,
    rail_model: Option<String>,
    general: general::General,
    system: system::System,
    folders: [output::Output; 2],
    capture_form: capture::CaptureForm,
    mask: Entity<input::TextInput>,
    double_copy: bool,
    shots: Option<Entity<shots::Gallery>>,
    keep_shots: bool,
    shot_limit: Entity<input::TextInput>,
    results_scroll: gpui::ScrollHandle,
    quick_tab: usize,
    quick_focus: [FocusHandle; TABS.len()],
    key_focus: [FocusHandle; KEY_COMMANDS.len()],
    quick_scroll: [gpui::ScrollHandle; TABS.len()],
    clipboard_scroll: gpui::ScrollHandle,
    capture_scroll: [gpui::ScrollHandle; capture::SECTIONS.len()],
    highlight: Option<search::Highlight>,
    delay: Option<Entity<input::TextInput>>,
    delay_error: bool,
    delay_toast: Option<(u16, gpui::Task<()>)>,
    toolbar: ToolbarSettings,
    models: Option<Entity<models::Models>>,
    about: Option<Entity<about::Page>>,
    usage: Option<Entity<usage::Usage>>,
    usage_scroll: gpui::ScrollHandle,
    local_search: Option<Entity<local_search::Page>>,
    local_search_scroll: gpui::ScrollHandle,
    video_page: Option<Entity<recording::Page>>,
    video_scroll: gpui::ScrollHandle,
    battery: Option<Entity<battery::Page>>,
    prompts: Option<prompts::Prompts>,
    clips: history::Controls,
    draft: Option<u32>,
    page: usize,
    tab: usize,
    search: Entity<input::TextInput>,
    hits: Vec<(usize, usize, &'static str)>,
    active: usize,
    focus: FocusHandle,
    keys: [usize; KEY_COMMANDS.len()],
    key_labels: [gpui::SharedString; KEY_COMMANDS.len()],
    recording: Option<usize>,
    message: Option<&'static str>,
}

fn icon(text: &'static str) -> Div {
    div()
        .font_family("Segoe Fluent Icons")
        .text_size(px(17.))
        .text_color(rgb(0x486783))
        .child(text)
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
        .text_size(px(12.))
        .text_color(rgb(0x637486))
        .child(text.into().0)
}
pub(crate) fn control(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    let text = tr(text);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(12.))
        .rounded_md()
        .text_size(px(12.5))
        .border_1()
        .text_color(if enabled {
            general::on_accent()
        } else {
            rgb(0x244362)
        })
        .bg(rgb(if enabled { 0x155fb0 } else { 0xfafcfe }))
        .border_color(rgb(if enabled { 0x155fb0 } else { 0xd7e1ec }))
        .hover(move |v| v.bg(rgb(if enabled { 0x104f95 } else { 0xe3edf7 })))
        .child(text)
}
fn switch(id: impl Into<gpui::ElementId>, name: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(name))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .cursor_pointer()
        .flex()
        .items_center()
        .rounded_full()
        .w(px(36.))
        .h(px(21.))
        .px(px(3.))
        .when(on, |v| v.justify_end())
        .bg(rgb(if on { 0x155fb0 } else { 0xb7c3d2 }))
        .child(div().size(px(15.)).rounded_full().bg(gpui::rgb(0xffffff)))
        .flex_none()
}
fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(if general::compact() { 38. } else { 48. }))
        .px(px(10.))
        .py(px(5.))
        .flex_none()
        .rounded(general::radius())
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe0e6ee))
}
pub(crate) fn title(text: &'static str) -> Div {
    div()
        .mt(px(12.))
        .mb(px(6.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_size(px(14.))
        .child(tr(text))
}
impl Home {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::window_frame::install(w, cx, None);
        if let Some(hwnd) = handle(w) {
            install_capture(hwnd as isize);
        }
        // Let the backup worker remove only its own partial files before
        // telling the tray that the last window is gone.
        let owner = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            owner.update(cx, |this, cx| {
                let close = !this.close_video_editor(cx) && this.system.allow_close();
                if !close { cx.notify(); }
                close
            }).unwrap_or(true)
        });
        let search = input::field(cx, w, "搜索设置", "搜索设置", 1, String::new());
        search.update(cx, |field, _| field.compact = true);
        cx.on_blur(&search.focus_handle(cx), w, |this: &mut Home, _, cx| {
            if this.editing_video(cx) { cx.notify(); }
        }).detach();
        let mask = input::field(
            cx,
            w,
            "截图选区遮罩",
            "rgba(0,0,0,.46)",
            1,
            highlighter_host::settings::mask::text(),
        );
        mask.update(cx, |f, _| f.compact = true);
        cx.on_blur(&mask.focus_handle(cx), w, |this: &mut Home, _, cx| {
            let field = this.mask.read(cx);
            if field.composing() {
                return;
            }
            let value = field.query().trim();
            if value != highlighter_host::settings::mask::text() {
                this.message = Some(
                    highlighter_host::settings::mask::save(value)
                        .err()
                        .unwrap_or("已保存，下一次截图生效"),
                );
                cx.notify();
            }
        })
        .detach();
        let shot_limit = input::field(
            cx,
            w,
            "历史数量上限",
            "10–1000",
            2,
            gallery::limit().to_string(),
        );
        shot_limit.update(cx, |f, _| f.compact = true);
        cx.on_blur(&shot_limit.focus_handle(cx), w, |this: &mut Home, _, cx| {
            this.save_limit(cx)
        })
        .detach();
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        cx.on_blur(&focus, w, |this, w, cx| {
            if this.recording.is_some() {
                this.cancel_recording(w);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.refresh(w);
                if this.page == 3 {
                    this.folders[Folder::Export as usize].refresh_destination(w, cx);
                }
                if this.page == 11
                    && let Some(page) = &this.video_page
                {
                    page.update(cx, |page, cx| page.show(w, cx));
                }
                if this.page == BATTERY_PAGE && let Some(page) = &this.battery {
                    page.update(cx, |page, cx| page.show(cx));
                }
            } else {
                this.cancel_recording(w);
            }
            cx.notify();
        })
        .detach();
        cx.observe(&search, |this, input, cx| {
            let field = input.read(cx);
            if field.composing() {
                return;
            }
            let query = field.query().trim().to_lowercase();
            this.active = usize::MAX;
            this.results_scroll.set_offset(gpui::point(px(0.), px(0.)));
            this.hits.clear();
            if !query.is_empty() {
                let mut tokens = Vec::new();
                for token in query.split_whitespace() {
                    if !tokens.contains(&token) {
                        tokens.push(token);
                    }
                    if tokens.len() >= 8 {
                        break;
                    }
                }
                let mut entries = vec![];
                let page_names = PAGES.map(|(name, _)| search::terms(name));
                let mut add = |page: usize, tab: usize, name: &'static str, detail: &str| {
                    let caption = search::terms(name);
                    let description = search::terms(detail);
                    let terms = [&caption, &description, &page_names[page]];
                    let score: Option<usize> = tokens
                        .iter()
                        .map(|&token| {
                            terms
                                .iter()
                                .enumerate()
                                .filter_map(|(n, s)| {
                                    let offset = s.find(token)?;
                                    Some(n * 1000 + s[..offset].encode_utf16().count())
                                })
                                .min()
                        })
                        .sum();
                    if let Some(score) = score {
                        entries.push((score, page, tab, name));
                    }
                };
                for (page, (name, _)) in PAGES.iter().enumerate() {
                    let detail = if page == BATTERY_PAGE {
                        "外设电量 外設電量 电池 電池 蓝牙 藍牙 鼠标 滑鼠 键盘 鍵盤 耳机 耳機 麦克风 麥克風 迈从 邁從 MCHOSE 大疆 DJI Mic Mini 2.4G battery batteries bluetooth peripheral"
                    } else {
                        ""
                    };
                    add(page, 0, name, detail)
                }
                let keys = tokens.iter().any(|&t| {
                    matches!(t, "快捷键" | "热键" | "快速鍵" | "熱鍵" | "hotkey" | "hotkeys" | "shortcut" | "shortcuts") || t.contains('+')
                });
                for (group, (cmd, name, desc, _)) in quick_commands() {
                    if keys {
                        let chord: &str = KEY_COMMANDS
                            .iter()
                            .position(|&key| key == cmd)
                            .filter(|&i| this.keys[i] as u32 != 0)
                            .map(|i| this.key_labels[i].as_ref())
                            .unwrap_or("");
                        add(
                            0,
                            SHORTCUTS_TAB,
                            name,
                            &format!("{} {chord} 快捷键 热键 快速鍵 熱鍵 hotkeys shortcuts", search::terms(desc)),
                        );
                    } else {
                        add(0, group, name, desc);
                    }
                }
                for (page, tab, name) in [
                    (0, 1, "其它"),
                    (0, SHORTCUTS_TAB, "快捷键"),
                    (1, 0, "启用划词工具栏"),
                    (1, 0, "剪贴板兼容模式"),
                    (1, 0, "搜索引擎"),
                    (1, 0, "内置功能设置"),
                    (1, 0, "保存划词工具设置"),
                    (1, 0, "功能与顺序"),
                    (1, 0, "翻译提示词"),
                    (1, 0, "解释提示词"),
                    (1, 0, "翻译原语言"),
                    (1, 0, "翻译目标语言"),
                    (1, 0, "翻译思考强度"),
                    (1, 0, "解释思考强度"),
                    (1, 0, "划词追问"),
                    (1, 0, "追问轮数"),
                    (1, 0, "保存对话到本地"),
                    (1, 0, "自定义 AI 功能"),
                    (1, 0, "跳转 · 打开链接"),
                    (1, 0, "单行复制"),
                    (1, 0, "查历史"),
                    (1, 0, "收录"),
                    (2, 0, "启用剪贴板历史"),
                    (2, 0, "暂停记录"),
                    (2, 0, "记录文本和链接"),
                    (2, 0, "记录图片"),
                    (2, 0, "记录文件"),
                    (2, 0, "普通记录数量上限"),
                    (2, 0, "普通记录保留天数"),
                    (2, 0, "容量与保留"),
                    (2, 0, "排除应用"),
                    (2, 0, "打开历史面板"),
                    (2, 0, "清空普通记录"),
                    (2, 0, "清空全部记录（含置顶）"),
                    (3, 0, "截图导出目录"),
                    (3, 0, "截图历史存储目录"),
                    (3, 0, "文件命名模板"),
                    (3, 0, "序号跨截图保留"),
                    (3, 0, "水印文字"),
                    (3, 0, "水印不透明度"),
                    (3, 0, "水印附加日期"),
                    (3, 0, "截图选区遮罩"),
                    (3, 0, "双击复制截图"),
                    (3, 0, "截图快门音"),
                    (3, 0, "截图带光标"),
                    (3, 0, "截图时隐藏主界面"),
                    (3, 0, "截图工具栏显示取色"),
                    (3, 0, "复制后自动保存"),
                    (3, 0, "一键快速保存"),
                    (3, 0, "长截图默认方向"),
                    (3, 0, "记录截图历史"),
                    (3, 0, "历史数量上限"),
                    (3, 1, "识别模型"),
                    (3, 1, "运行状态"),
                    (3, 1, "文字方向检测"),
                    (3, 1, "启动时预热 OCR"),
                    (3, 1, "最低置信度"),
                    (3, 1, "识别后操作"),
                    (3, 2, "贴图滚轮缩放步进"),
                    (3, 2, "滚轮调透明度"),
                    (6, 0, "截图标签与搜索"),
                    (6, 0, "批量导出和删除截图"),
                    (6, 0, "导出 PDF"),
                    (6, 0, "识别图中文字"),
                    (2, 0, "隐藏后释放面板"),
                    (2, 0, "原件容量上限"),
                    (2, 0, "磁盘软上限"),
                    (2, 0, "缩略图容量上限"),
                    (4, 0, "支持图像输入"),
                    (4, 0, "供应商与 API 密钥"),
                    (4, 1, "功能模型"),
                    (4, 2, "默认参数"),
                    (7, 0, "主题"),
                    (7, 0, "主色"),
                    (7, 0, "圆角"),
                    (7, 0, "紧凑布局"),
                    (7, 0, "皮肤图片路径"),
                    (7, 0, "皮肤透明度"),
                    (7, 0, "自定义 CSS"),
                    (7, 0, "界面语言"),
                    (7, 0, "界面缩放"),
                    (7, 0, "开机自动启动"),
                    (7, 0, "启用系统托盘"),
                    (7, 0, "游戏模式"),
                    (7, 0, "运行日志"),
                    (7, 0, "文本识别"),
                    (7, 0, "翻译"),
                    (7, 0, "AI"),
                    (8, 0, "软件数据目录"),
                    (8, 0, "代理状态"),
                    (8, 0, "随 Highlighter 启动"),
                    (8, 0, "端口"),
                    (8, 0, "监听地址"),
                    (8, 0, "上游 API 地址"),
                    (8, 0, "沉浸式翻译配置"),
                    (8, 0, "备份模块"),
                    (8, 0, "单文件加密备份"),
                    (8, 0, "备份密码"),
                    (8, 0, "导出单文件"),
                    (8, 0, "导入单文件"),
                    (8, 0, "备份目标目录"),
                    (8, 0, "备份来源目录"),
                    (8, 0, "外部截图历史目录"),
                    (8, 0, "创建目录备份"),
                    (8, 0, "预览备份"),
                    (8, 0, "恢复备份"),
                    (8, 0, "预览诊断信息"),
                    (8, 0, "导出诊断包"),
                    (8, 0, "清除截图历史"),
                    (8, 0, "恢复默认设置"),
                    (10, 0, "运行状态"),
                    (10, 0, "打开搜索窗口"),
                    (10, 0, "匹配路径"),
                    (10, 0, "单次结果上限"),
                    (10, 0, "自动启动内置 Everything"),
                    (10, 0, "搜索分类"),
                    (11, 0, "当前状态"),
                    (11, 0, "录制目标"),
                    (11, 0, "区域录制"),
                    (11, 0, "录制显示器"),
                    (11, 0, "录制窗口"),
                    (11, 0, "录制参数"),
                    (11, 0, "帧率"),
                    (11, 0, "画质"),
                    (11, 0, "系统声音"),
                    (11, 0, "系统音量"),
                    (11, 0, "麦克风"),
                    (11, 0, "麦克风设备"),
                    (11, 0, "麦克风音量"),
                    (11, 0, "鼠标高亮"),
                    (11, 0, "倒计时"),
                    (11, 0, "保存位置"),
                    (11, 0, "录制保存目录"),
                    (11, 0, "选择录制保存目录"),
                    (11, 0, "恢复默认目录"),
                    (11, 0, "开始录制"),
                    (11, 0, "开始区域录制"),
                    (11, 0, "停止录制"),
                    (11, 0, "打开保存目录"),
                    (11, 0, "中断录制恢复"),
                    (11, 0, "恢复中断录制"),
                    (11, 0, "录制项目"),
                    (11, 0, "内置播放器"),
                    (11, 0, "剪辑与导出"),
                    (11, 0, "系统音轨"),
                    (11, 0, "麦克风音轨"),
                    (11, 0, "标注文字"),
                    (11, 0, "添加标注"),
                    (11, 0, "删除标注"),
                    (11, 0, "分析空闲片段"),
                    (11, 0, "最近录制"),
                ] {
                    let keywords = match name {
                        "其它" => "其他 桌面工具",
                        "快捷键" => "热键 熱鍵 hotkeys shortcuts",
                        "界面语言" => "简体中文 繁体中文 簡體中文 繁體中文 英文 英語 中文 English language locale Chinese simplified traditional zh-CN zh-TW en-US 介面語言",
                        "主题" => "外观 深色 浅色 跟随系统 外觀 淺色 跟隨系統 appearance dark light system",
                        "主色" | "圆角" | "紧凑布局" => "外观",
                        "皮肤图片路径" | "皮肤透明度" => "外观 背景 壁纸 图片 不透明度 skin",
                        "自定义 CSS" => "外观 皮肤 样式 配色 css",
                        "代理状态" | "随 Highlighter 启动" | "端口" | "监听地址"
                        | "上游 API 地址" | "沉浸式翻译配置" => "翻译服务 代理 Index-Translate proxy",
                        "开机自动启动" => "启动与托盘 开机自启 登录",
                        "文本识别" | "翻译" | "AI" if page == 7 => "功能模块 插件",
                        "备份模块" => "本地备份与恢复 剪贴板 截图 对话 设置",
                        "单文件加密备份" | "备份密码" | "导出单文件" | "导入单文件" =>
                            "备份 恢复 加密 密码 備份 還原 密碼 password archive backup encrypted hnbackup",
                        "备份来源目录" => "删除未完成备份 清理中断 备份恢复目录",
                        "创建目录备份" => "创建备份 建立備份 本地备份 导出 backup",
                        "预览备份" => "检查备份 校验",
                        "恢复备份" => "还原 导入 restore",
                        "导出诊断包" => "本地诊断 ZIP",
                        "启用划词工具栏" => "自动划词",
                        "翻译原语言" | "翻译目标语言" => "语言方向 自动检测",
                        "排除应用" => "隐私 忽略应用",
                        "打开历史面板" => "刷新",
                        "搜索引擎" => "Bing 百度 Google",
                        "识别图中文字" => "OCR 索引",
                        "水印文字" | "水印不透明度" | "水印附加日期" => "watermark",
                        "截图快门音" => "声音 音效 静音 快门 shutter",
                        "截图带光标" => "鼠标 指针 光标 cursor",
                        "截图时隐藏主界面" => "截图时包含主界面",
                        "文件命名模板" => "文件名 name template",
                        "识别模型" | "运行状态" if page == 3 => "文本识别 文字识别 PaddleOCR v4 简体中文 英文 Windows OCR 语言包 回退 fallback language pack",
                        "文字方向检测" => "文本识别 文字识别 OCR PaddleOCR 角度 旋转 方向偵測 orientation angle rotation",
                        "启动时预热 OCR" => "文本识别 文字识别 PaddleOCR 热启动 熱啟動 预热 預熱 hot start preload warmup",
                        "最低置信度" => "文本识别 文字识别 OCR PaddleOCR 最小置信度 信賴度 阈值 過濾 confidence threshold",
                        "识别后操作" => "截图 文本识别 OCR 复制全部文本 关闭截图",
                        "贴图滚轮缩放步进" => "固定到屏幕 鼠标 zoom pin",
                        "滚轮调透明度" => "贴图 Ctrl 鼠标 透明度 opacity",
                        "截图导出目录" => "保存目录 save directory",
                        "截图历史存储目录" => "历史目录 保存路径 history directory",
                        "运行状态" | "打开搜索窗口" | "匹配路径" | "单次结果上限"
                        | "自动启动内置 Everything" | "搜索分类" => {
                            "Everything 本地搜索 文件搜索 搜索窗口 快捷键 Alt+F 匹配路径 结果上限 分类 category"
                        }
                        "录屏" | "当前状态" | "录制目标" | "区域录制" | "录制显示器" | "录制窗口"
                        | "帧率" | "画质" | "系统声音" | "系统音量" | "麦克风" | "麦克风设备"
                        | "麦克风音量" | "鼠标高亮" | "倒计时" | "录制参数" | "保存位置"
                        | "录制保存目录" | "选择录制保存目录" | "恢复默认目录" | "开始录制"
                        | "开始区域录制" | "停止录制" | "打开保存目录" | "中断录制恢复"
                        | "恢复中断录制" | "录制项目" | "内置播放器" | "剪辑与导出" | "系统音轨"
                        | "麦克风音轨" | "标注文字" | "添加标注" | "删除标注" | "分析空闲片段"
                        | "最近录制" => {
                            "录屏 录制 录影 视频 screen recording MP4 WebM WGC FFmpeg 显示器 窗口 窗口录制 帧率 画质 倒计时 保存位置 开始 停止 系统声音 麦克风 音量 增益 混音 microphone mix audio 中断 恢复 素材 recovery 项目 播放 历史 project player 鼠标高亮 cursor highlight 标注 annotation 空闲 idle 分轨 track"
                        }
                        _ => "",
                    };
                    add(page, tab, name, keywords);
                }
                for (name, keywords) in [
                    ("刷新", "refresh"),
                    ("自动刷新", "auto refresh interval 间隔"),
                    ("自定义区间", "日期 时间 custom date range"),
                    ("覆盖状态", "数据来源 sources coverage"),
                    ("数据来源与统计设置", "sources coverage 数据源"),
                    ("用量热力图", "heatmap 热力"),
                    ("最耗会话", "sessions top"),
                    ("常用 Skills", "skills 技能"),
                    ("工具调用", "tools"),
                    ("每日明细", "daily table 每日 表格"),
                    ("每日趋势", "trend 趋势"),
                    ("趋势指标", "metric 指标"),
                    ("模型单价", "price pricing 价格 费用"),
                    ("聚合快照", "snapshot 快照"),
                    ("导出 CSV", "export csv"),
                    ("导出 JSON", "export json"),
                    ("导入 JSON", "import json 快照"),
                    ("开启统计", "enable 授权 consent 用量"),
                ] {
                    add(9, 0, name, keywords);
                }
                entries.sort_by_key(|v| v.0);
                this.hits.extend(
                    entries
                        .into_iter()
                        .take(12)
                        .map(|(_, page, tab, name)| (page, tab, name)),
                );
            }
            cx.notify();
        })
        .detach();
        let mut home = Self {
            states: 0,
            rail_model: Self::rail_model(),
            general: general::General::new(w, cx),
            system: system::System::default(),
            capture_form: capture::CaptureForm::new(w, cx),
            folders: [Folder::Export, Folder::History].map(|kind| output::Output::new(kind, w, cx)),
            mask,
            double_copy: highlighter_host::settings::enabled(
                highlighter_host::settings::DOUBLE_COPY,
            ),
            shots: None,
            keep_shots: gallery::enabled(),
            shot_limit,
            results_scroll: gpui::ScrollHandle::new(),
            quick_tab: 0,
            quick_focus: std::array::from_fn(|_| cx.focus_handle()),
            key_focus: std::array::from_fn(|_| cx.focus_handle()),
            quick_scroll: Default::default(),
            clipboard_scroll: gpui::ScrollHandle::new(),
            capture_scroll: Default::default(),
            highlight: None,
            delay: None,
            delay_error: false,
            delay_toast: None,
            toolbar: ToolbarSettings::default(),
            models: None,
            about: None,
            usage: None,
            usage_scroll: gpui::ScrollHandle::new(),
            local_search: None,
            local_search_scroll: gpui::ScrollHandle::new(),
            video_page: None,
            video_scroll: gpui::ScrollHandle::new(),
            battery: None,
            prompts: None,
            clips: history::Controls::new(w, cx),
            draft: None,
            page: 0,
            tab: 0,
            search,
            focus,
            hits: vec![],
            active: usize::MAX,
            keys: [0; KEY_COMMANDS.len()],
            key_labels: std::array::from_fn(|_| "未设置".into()),
            recording: None,
            message: None,
        };
        home.refresh(w);
        home.load_skin(w, cx);
        home.open_requested_page(w, cx);
        home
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
                    | REGION_QR
                    | REGION_LONG
                    | REGION_FULL
                    | REGION_FOCUS
                    | LOCAL_SEARCH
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
    fn refresh(&mut self, w: &Window) {
        let states = Self::request(w, STATUS);
        if states == 0 {
            // A timeout is not a fresh set of preferences. In particular,
            // a zero bit 13 would incorrectly display "hide home" as on.
            self.message = Some("托盘暂时无响应");
            return;
        }
        self.states = states;
        if self.page == 2 {
            self.refresh_counts(w);
        }
        if self.recording.is_none() {
            if let Some(toolbar) = ToolbarSettings::decode(Self::request(w, TOOLBAR_GET) as u32) {
                self.toolbar = toolbar;
            }
            for (i, value) in self.keys.iter_mut().enumerate() {
                let answer = Self::request(w, SHORTCUT_GET | i);
                if answer == 0 {
                    break;
                }
                // Resolve Windows key names here, never in the resize paint loop.
                self.key_labels[i] = chord(answer as u32).into();
                *value = answer;
            }
        }
    }
    fn send(&mut self, cmd: usize, w: &Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.message = None;
        if self.states & 128 != 0
            && !matches!(
                cmd,
                CLIPBOARD | INCLUDE_HOME..=FAST_SAVE | HIDE_HOME_ON | HIDE_HOME_OFF | LONG_DIRECTION
            )
        {
            self.message = Some("请先在「通用」或托盘关闭游戏模式");
        } else {
            let answer = Self::request(w, cmd);
            if answer == 0 {
                self.message = Some("托盘暂时无响应");
            } else if answer > 1
                && !matches!(cmd, RECORD_TOGGLE | RECORD_TOGGLE_PAUSE | RECORD_SHOW_BAR)
            {
                self.states = answer;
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
            Some("请先在「通用」或托盘关闭游戏模式")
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
                .map(|_| "托盘暂时无响应")
        };
        cx.notify();
    }
    fn open_requested_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let route = Self::request(w, TAKE_ROUTE);
        let message = highlighter_host::settings::data::result_message(route);
        let page = match route {
            OPEN_MODELS => 4,
            OPEN_GALLERY => 6,
            OPEN_RECORDING | OPEN_RECORDED => 11,
            _ if message.is_some() => 8,
            _ => return,
        };
        self.navigate(page, 0, w, cx);
        if route == OPEN_RECORDED && let Some(page) = &self.video_page {
            page.update(cx, |page, cx| page.open_last_take(cx));
        }
        self.message = message;
    }
    fn editing_video(&self, cx: &App) -> bool {
        self.page == 11 && self.video_page.as_ref().is_some_and(|p| p.read(cx).editing())
    }

    fn close_video_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.editing_video(cx) { return false; }
        if let Some(p) = &self.video_page {
            p.update(cx, |p, cx| p.player_close(cx));
        }
        true
    }

    fn navigate(&mut self, page: usize, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.save_style_slider(w, cx);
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
        self.capture_form.ocr.pending_hit = None;
        self.delay = None;
        if self.page == 4
            && page != 4
            && let Some(models) = &self.models
        {
            self.rail_model = models.read(cx).rail_model();
        }
        if page == 6 {
            if self.shots.is_none() {
                self.shots = Some(cx.new(|cx| shots::Gallery::new(w, cx)));
            }
        } else {
            self.shots = None;
        }
        self.page = page;
        if page == 0 {
            self.quick_tab = tab;
        }
        if page == 1 && self.prompts.is_none() {
            self.prompts = Some(prompts::Prompts::new(w, cx));
        }
        if page == 4 && self.models.is_none() {
            let models = cx.new(|cx| models::Models::new(w, cx));
            cx.observe(&models, |_, _, cx| cx.notify()).detach();
            cx.subscribe_in(&models, w, |this, _, _: &models::OpenToolbar, w, cx| {
                this.navigate(1, 0, w, cx)
            })
            .detach();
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
            battery.update(cx, |page, cx| page.show(cx));
        }
        if page == 2 {
            self.refresh_counts(w);
        }
        if page == 3 {
            self.capture_form.tab = tab;
            if tab == 0 {
                self.folders[Folder::Export as usize].refresh_destination(w, cx);
            } else if tab == 1 {
                self.refresh_ocr_languages(w, cx);
            }
        }
        self.archive_page(page == 8, w, cx);
        if page == 8 {
            self.show_system(w, cx);
        }
        self.tab = tab;
        self.message = None;
        self.hits.clear();
        self.search.update(cx, |field, cx| {
            let n = field.query().encode_utf16().count();
            if n > 0 {
                field.replace_text_in_range(Some(0..n), "", w, cx);
            }
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }
    fn sidebar(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let mut nav = div()
            .id("navigation")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(6.));
        for page in [0, 6, 11, BATTERY_PAGE, 1, 10, 2, 9, 7, 3, 4, 8, 5] {
            let (label, mark) = PAGES[page];
            let label = tr(label);
            if matches!(page, 1 | 7 | 6) {
                nav = nav.child(
                    div()
                        .pt(px(16.))
                        .pb(px(6.))
                        .pl(px(12.))
                        .text_size(px(10.5))
                        .text_color(rgb(0x7c899a))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(match page {
                            1 => "工具设置",
                            6 => "工具箱",
                            _ => "设置",
                        })),
                );
            }
            let active = page == self.page;
            nav = nav.child(
                div()
                    .id(("route", page))
                    .role(Role::Button)
                    .aria_label(label)
                    .flex()
                    .items_center()
                    .gap(px(platform_win::locale::pick(10., 8., 10.)))
                    .h(px(if general::compact() { 34. } else { 40. }))
                    .my(px(2.))
                    .when(page == 5, |v| {
                        v.mt(px(14.)).border_t_1().border_color(rgb(0xd9e2ee))
                    })
                    .px(px(platform_win::locale::pick(12., 10., 12.)))
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .child(icon(mark))
                    .child(div().flex_1().min_w_0().text_ellipsis().child(label))
                    .when(active, |v| {
                        v.bg(rgb(0xffffff))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .shadow_sm()
                    })
                    .hover(|v| v.bg(rgb(0xe0eaf5)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let tab = match page {
                            0 => this.quick_tab,
                            3 => this.capture_form.tab,
                            _ => 0,
                        };
                        this.navigate(page, tab, w, cx);
                    })),
            );
        }
        let narrow = self.narrow_sidebar(w);
        div()
            .w(px(if narrow { 188. } else { 224. }))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(0xd8e1eb))
            .bg(self.general.surface(0xeef3f9))
            .child(
                window_frame::title_region()
                    .h(px(76.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(22.))
                    .child(div().text_color(rgb(0x1759ae)).child("High"))
                    .child("lighter"),
            )
            .child(
                div()
                    .mx(px(10.))
                    .mb(px(6.))
                    .flex()
                    .items_center()
                    .px(px(9.))
                    .gap(px(6.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xd2ddea))
                    .rounded_md()
                    .child(icon("\u{e721}").text_size(px(14.)))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .when(!narrow, |v| v.child(note("Ctrl+K").text_size(px(10.5)))),
            )
            .child(nav)
    }
    fn save_limit(&mut self, cx: &mut Context<Self>) {
        let field = self.shot_limit.read(cx);
        if field.composing() {
            return;
        }
        let value = field.query().trim().parse::<u32>().ok();
        self.message = match value {
            Some(n @ 10..=1000) if n == gallery::limit() => None,
            Some(n @ 10..=1000) if gallery::set_limit(n) => {
                Some("历史数量上限已保存，下次记录截图时生效")
            }
            Some(10..=1000) => Some("无法保存历史数量上限"),
            _ => Some("请输入 10 到 1000 之间的整数"),
        };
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
        let on = if cmd & CLIP_SETTINGS != 0 {
            self.clipboard_draft() & (cmd as u32 & 31) != 0
        } else {
            self.states & (1 << bit) != 0
        };
        self.spot(name, row())
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.))
                    .child(tr(name))
                    .child(note(detail)),
            )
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
            4 => box_.children(self.models.iter().cloned()),
            7 => self.general_page(box_, cx),
            8 => self.system_page(box_, cx),
            5 => box_
                .children(self.about.iter().cloned())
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

impl Render for Home {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.general.apply(w);
        let editing = self.editing_video(cx);
        let heading = tr(if editing { "录屏编辑器" } else { PAGES[self.page].0 });
        let usage_overview = self.page == 9 && self.usage.as_ref().is_some_and(|usage| usage.read(cx).hide_heading());
        let mut page = div()
            .id(("page", self.page * 8 + self.tab))
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(if self.page == 9 || editing { 1320. } else { 1028. }))
            .mx_auto()
            .when(self.page != 6, |v| v.overflow_y_scroll())
            .when(self.page == 6, |v| v.flex().flex_col().overflow_hidden())
            .when_some(self.settings_scroll(), |page, scroll| {
                page.track_scroll(scroll)
            })
            .p(px(if editing { 14. } else if self.page == 9 { 18. } else { 24. }));
        if !usage_overview && !matches!(self.page, 11 | BATTERY_PAGE) {
            page = page.child(
                div()
                    .text_size(px(24.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .mb(px(8.))
                    .child(heading),
            );
        }
        page = page.child(if self.page == 0 {
            self.quick_page(w, cx)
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
        let rail = if self.states == 0 {
            Some("托盘暂时无响应")
        } else if self.states & 128 != 0 {
            self.message.or(Some(
                "游戏模式已开启，截图和快捷键已暂停。可在「通用」或托盘关闭。",
            ))
        } else {
            self.message
        };
        div()
            .id("home")
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .text_size(px(13.))
            .bg(rgb(0xf7f9fc))
            .text_color(rgb(0x152d47))
            .capture_key_down(cx.listener(Self::key))
            // A picker or the trend dialog handles Tab first. Otherwise allow
            // traversal of the page's controls, including the chart itself.
            .when(matches!(self.page, 6 | 9 | 11 | BATTERY_PAGE), |v| v.on_key_down(|event, w, cx| {
                let mods = event.keystroke.modifiers;
                if event.keystroke.key == "tab" && !mods.control && !mods.alt && !mods.platform {
                    if mods.shift { w.focus_prev(cx); } else { w.focus_next(cx); }
                    cx.stop_propagation();
                }
            }))
            .children(self.general.background())
            .when(!editing || self.search.focus_handle(cx).is_focused(w), |v| v.child(self.sidebar(w, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.titlebar(heading, cx))
                    .child(self.status_rail(w, cx))
                    .when_some(rail, |v, message| {
                        v.child(
                            div()
                                .mx(px(24.))
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0xe3edf9))
                                .child(platform_win::locale::tr_error(message)),
                        )
                    })
                    .child(page),
            )
            .when(
                !self.search.read(cx).query().trim().is_empty()
                    && !self.search.read(cx).composing()
                    && self.search.focus_handle(cx).is_focused(w),
                |v| {
                    v.child(
                        div()
                            .absolute()
                            .id("search-results")
                            .occlude()
                            .max_h((w.viewport_size().height - px(138.)).min(px(420.)))
                            .overflow_y_scroll()
                            .track_scroll(&self.results_scroll)
                            .top(px(114.))
                            .left(px(10.))
                            .w(px(platform_win::locale::pick(310., 384., 310.)))
                            .p(px(6.))
                            .rounded_md()
                            .shadow_lg()
                            .bg(rgb(0xffffff))
                            .when(self.hits.is_empty(), |v| {
                                v.child(note("未找到匹配的设置").p_2())
                            })
                            .children(self.hits.iter().copied().enumerate().map(
                                |(i, (page, tab, name))| {
                                    div()
                                        .id(("result", i))
                                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                            w.prevent_default();
                                            cx.stop_propagation();
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .h(px(34.))
                                        .px(px(10.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when(i == self.active, |v| v.bg(rgb(0xe0ecfa)))
                                        .hover(|v| v.bg(rgb(0xe8f1fb)))
                                        .child(div().flex_1().min_w_0().text_ellipsis().child(tr(name)))
                                        .child(note(
                                            if page == 0
                                                && name != PAGES[0].0
                                                && (tab == 0 || name != TABS[tab])
                                            {
                                                TABS[tab]
                                            } else {
                                                PAGES[page].0
                                            },
                                        ))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.open_hit(page, tab, name, w, cx)
                                        }))
                                },
                            )),
                    )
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
                                .rounded_lg()
                                .bg(rgb(0x24364b))
                                .text_color(rgb(0xffffff))
                                .child(platform_win::tr_format!("将在 {seconds} 秒后截图", "Capturing in {seconds} seconds", "將在 {seconds} 秒後截圖")),
                        ),
                )
            })
            .when_some(self.delay.as_ref(), |v, delay| {
                v.child(self.delay_dialog(delay, w, cx))
            })
    }
}
