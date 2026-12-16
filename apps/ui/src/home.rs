use super::*;
use highlighter_host::home::*;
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
            titlebar: Some(TitlebarOptions {
                title: Some(NAME.into()),
                appears_transparent: true,
                ..Default::default()
            }),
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
mod custom;
mod history;
mod models;
mod prompts;
mod recorder;
pub(crate) mod toolbar;
use gpui::{Div, EntityInputHandler, KeyDownEvent, MouseButton, Stateful};
use platform_win::selection::ToolbarSettings;
const PAGES: [(&str, &str); 6] = [
    ("快捷功能", "\u{e945}"),
    ("划词工具", "\u{e8d2}"),
    ("剪贴板历史", "\u{e77f}"),
    ("截图与录制", "\u{e722}"),
    ("模型", "\u{e977}"),
    ("关于", "\u{e946}"),
];
const TABS: [&str; 3] = ["截图", "其它", "快捷键"];
const COMMANDS: [(usize, &str, &str, &str); 15] = [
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
    (
        CLIPBOARD,
        "剪贴板历史",
        "查看、搜索和粘贴本地记录",
        "\u{e77f}",
    ),
    (REGION_FAST, "快速保存", "将选区直接保存为 PNG", "\u{e74e}"),
    (
        REGION_SAVE_AS,
        "另存为",
        "选择截图文件名及保存位置",
        "\u{e792}",
    ),
    (
        SELECTION_KEY,
        "划词工具栏",
        "选中文字后用快捷键呼出工具栏",
        "\u{e8d2}",
    ),
];
fn command_tab(command: usize) -> usize {
    match command {
        CLIPBOARD | REGION_FAST | REGION_SAVE_AS => 1,
        SELECTION_KEY => 2,
        _ => 0,
    }
}

struct Home {
    states: usize,
    delay: Option<Entity<input::TextInput>>,
    delay_error: bool,
    delay_toast: Option<(u16, gpui::Task<()>)>,
    toolbar: ToolbarSettings,
    models: Option<Entity<models::Models>>,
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
pub(crate) fn note(text: impl Into<gpui::SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(0x637486))
        .child(Into::<gpui::SharedString>::into(text))
}
pub(crate) fn control(
    id: impl Into<gpui::ElementId>,
    text: &'static str,
    enabled: bool,
) -> Stateful<Div> {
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
        .text_color(rgb(if enabled { 0xffffff } else { 0x244362 }))
        .bg(rgb(if enabled { 0x155fb0 } else { 0xfafcfe }))
        .border_color(rgb(if enabled { 0x155fb0 } else { 0xd7e1ec }))
        .hover(move |v| v.bg(rgb(if enabled { 0x104f95 } else { 0xe3edf7 })))
        .child(text)
}
fn switch(id: impl Into<gpui::ElementId>, name: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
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
        .child(div().size(px(15.)).rounded_full().bg(rgb(0xffffff)))
        .flex_none()
}
fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(48.))
        .px(px(10.))
        .py(px(5.))
        .flex_none()
        .rounded_lg()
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
        .child(text)
}
impl Home {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = input::field(cx, w, "搜索设置", "搜索设置", 1, String::new());
        search.update(cx, |field, _| field.compact = true);
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.refresh(w);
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
            this.active = 0;
            this.hits.clear();
            if !query.is_empty() {
                for (page, (name, _)) in PAGES.iter().enumerate() {
                    if name.contains(&query) {
                        this.hits.push((page, 0, *name));
                    }
                }
                for (cmd, name, desc, _) in &COMMANDS {
                    if name.contains(&query) || desc.to_lowercase().contains(&query) {
                        this.hits.push((0, command_tab(*cmd), *name));
                    }
                }
                for (page, tab, name) in [
                    (0, 2, "快捷键"),
                    (1, 0, "搜索引擎"),
                    (1, 0, "功能与顺序"),
                    (1, 0, "翻译提示词与语言方向"),
                    (1, 0, "解释提示词与思考强度"),
                    (1, 0, "划词追问"),
                    (1, 0, "自定义 AI 功能"),
                    (1, 0, "跳转 · 打开链接"),
                    (1, 0, "单行复制、查历史和收录"),
                    (2, 0, "启用剪贴板历史"),
                    (2, 0, "暂停记录"),
                    (2, 0, "记录文本和链接"),
                    (2, 0, "记录图片"),
                    (2, 0, "记录文件"),
                    (2, 0, "普通记录数量上限"),
                    (2, 0, "普通记录保留天数"),
                    (2, 0, "容量与保留"),
                    (2, 0, "排除应用"),
                    (3, 0, "截图时包含主界面"),
                    (3, 0, "截图工具栏显示取色"),
                    (3, 0, "快速保存"),
                    (3, 0, "长截图默认方向"),
                    (4, 0, "供应商与 API 密钥"),
                    (4, 1, "功能模型"),
                    (4, 2, "默认参数"),
                ] {
                    if name.to_lowercase().contains(&query) {
                        this.hits.push((page, tab, name));
                    }
                }
                this.hits.truncate(9);
            }
            cx.notify();
        })
        .detach();
        let mut home = Self {
            states: 0,
            delay: None,
            delay_error: false,
            delay_toast: None,
            toolbar: ToolbarSettings::default(),
            models: None,
            prompts: None,
            clips: history::Controls::new(w, cx),
            draft: None,
            page: 0,
            tab: 0,
            search,
            focus,
            hits: vec![],
            active: 0,
            keys: [0; KEY_COMMANDS.len()],
            recording: None,
            message: None,
        };
        home.refresh(w);
        home.open_requested_page(w, cx);
        home
    }
    fn request(w: &Window, cmd: usize) -> usize {
        let Some(window) = handle(w) else { return 0 };
        let mut result = 0;
        unsafe {
            let host = FindWindowW(platform_win::HOST, std::ptr::null());
            if host.is_null() {
                return 0;
            }
            if matches!(
                cmd,
                CAPTURE | CLIPBOARD | REGION_PIN
                    ..=REGION_SAVE_AS
                        | REGION_TABLE
                        | REGION_TRANSLATE
                        | REGION_QR
                        | REGION_LONG
                        | REGION_FULL
                        | REGION_FOCUS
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
        self.states = Self::request(w, STATUS);
        if self.page == 2 {
            self.refresh_counts(w);
        }
        if self.states != 0 && self.recording.is_none() {
            if let Some(toolbar) = ToolbarSettings::decode(Self::request(w, TOOLBAR_GET) as u32) {
                self.toolbar = toolbar;
            }
            for (i, value) in self.keys.iter_mut().enumerate() {
                let answer = Self::request(w, SHORTCUT_GET | i);
                if answer == 0 {
                    break;
                }
                *value = answer;
            }
        }
    }
    fn send(&mut self, cmd: usize, w: &Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.message = None;
        if self.states & 128 != 0
            && !matches!(cmd, CLIPBOARD | INCLUDE_HOME..=FAST_SAVE | LONG_DIRECTION)
        {
            self.message = Some("游戏模式已开启，请先在托盘关闭");
        } else {
            let answer = Self::request(w, cmd);
            if answer == 0 {
                self.message = Some("托盘暂时无响应");
            } else if answer > 1 {
                self.states = answer;
            }
        }
        cx.notify();
    }
    fn open_requested_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if Self::request(w, OPEN_MODELS) != 0 {
            self.navigate(4, 0, w, cx);
        }
    }
    fn navigate(&mut self, page: usize, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.delay = None;
        self.page = page;
        if page == 1 && self.prompts.is_none() {
            self.prompts = Some(prompts::Prompts::new(w, cx));
        }
        if page == 4 && self.models.is_none() {
            let models = cx.new(|cx| models::Models::new(w, cx));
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
        if page == 2 {
            self.refresh_counts(w);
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
        for (page, (label, mark)) in PAGES.into_iter().enumerate() {
            if page == 1 || page == 3 {
                nav = nav.child(
                    div()
                        .pt(px(16.))
                        .pb(px(6.))
                        .pl(px(12.))
                        .text_size(px(10.5))
                        .text_color(rgb(0x7c899a))
                        .child(if page == 1 { "工具设置" } else { "设置" }),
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
                    .gap(px(10.))
                    .h(px(38.))
                    .my(px(2.))
                    .px(px(12.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .child(icon(mark))
                    .child(label)
                    .when(active, |v| {
                        v.bg(rgb(0xffffff))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .shadow_sm()
                    })
                    .hover(|v| v.bg(rgb(0xe0eaf5)))
                    .on_click(cx.listener(move |this, _, w, cx| this.navigate(page, 0, w, cx))),
            );
        }
        let narrow = w.viewport_size().width < px(840.);
        div()
            .w(px(if narrow { 188. } else { 224. }))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(0xd8e1eb))
            .bg(rgb(0xeef3f9))
            .child(
                div()
                    .h(px(76.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(22.))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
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
    fn quick(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let mut view = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(note(if self.tab == 2 {
                "单击录入快捷键，右键清除，Esc 取消录入。"
            } else {
                "点击功能立即执行，或在右侧设置快捷键。"
            }))
            .child(
                div()
                    .my(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(TABS.into_iter().enumerate().map(|(i, label)| {
                        control(("home-tab", i), label, self.tab == i)
                            .on_click(cx.listener(move |this, _, w, cx| this.navigate(0, i, w, cx)))
                    })),
            )
            .child(title(TABS[self.tab]));
        for (cmd, label, detail, mark) in COMMANDS {
            if self.tab != 2 && self.tab != command_tab(cmd) {
                continue;
            }
            let launch = div()
                .id(("home-action", cmd))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .px(px(6.))
                .py(px(6.))
                .rounded_md()
                .gap(px(9.))
                .child(icon(mark))
                .child(div().text_size(px(14.)).child(label));
            let launch = if self.tab == 2 {
                launch
            } else {
                launch
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .when(w.viewport_size().width > px(844.), |v| {
                        v.child(note(detail).text_ellipsis())
                    })
                    .hover(|v| v.bg(rgb(0xecf3fb)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if cmd == REGION_DELAY {
                            this.ask_delay(w, cx);
                        } else {
                            this.send(cmd, w, cx);
                        }
                    }))
            };
            view = view.child(row().child(launch).child(self.shortcut(cmd, cx)));
        }
        view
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
        row()
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.))
                    .child(name)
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
        let box_ = div().flex().flex_col().gap(px(8.));
        match self.page {
            1 => self.toolbar_page(box_, cx),
            2 => self.clipboard_page(box_, cx),
            3 => box_
                .child(title("截图"))
                .child(self.setting(
                    INCLUDE_HOME,
                    "截图时包含主界面",
                    "关闭后，截图时自动隐藏 Highlighter 主界面。",
                    13,
                    cx,
                ))
                .child(self.setting(
                    SHOW_PICKER,
                    "截图工具栏显示取色",
                    "在选区工具栏中显示取色工具。",
                    14,
                    cx,
                ))
                .child(self.setting(
                    FAST_SAVE,
                    "快速保存",
                    "保存时直接写入 Screenshots 文件夹。",
                    15,
                    cx,
                ))
                .child(self.direction(cx)),
            4 => box_.children(self.models.iter().cloned()),
            _ => box_
                .child(title("Highlighter"))
                .child(note(format!("Highlighter Native  {VERSION}"))),
        }
    }
}

impl Render for Home {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = PAGES[self.page].0;
        let mut page = div()
            .id(("page", self.page * 3 + self.tab))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(self.page == 1, |page| {
                if let Some(p) = &self.prompts {
                    page.track_scroll(&p.scroll)
                } else {
                    page
                }
            })
            .p(px(24.))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .mb(px(8.))
                    .child(heading),
            );
        page = page.child(if self.page == 0 {
            self.quick(w, cx)
        } else {
            self.settings(cx)
        });
        let rail = if self.states == 0 {
            Some("托盘暂时无响应")
        } else if self.states & 128 != 0 {
            Some("游戏模式已开启，截图和快捷键已暂停")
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
            .child(self.sidebar(w, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pl(px(24.))
                            .h(px(44.))
                            .flex_none()
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .on_mouse_down(MouseButton::Left, |_, w, _| {
                                        w.start_window_move()
                                    })
                                    .child(heading),
                            )
                            .child(
                                control("minimize", "―", false)
                                    .aria_label("最小化")
                                    .on_click(cx.listener(|this, _, w, _| {
                                        this.cancel_recording(w);
                                        w.minimize_window();
                                    })),
                            )
                            .child(
                                control("close-home", "×", false)
                                    .aria_label("关闭")
                                    .text_size(px(18.))
                                    .on_click(cx.listener(|this, _, w, _| {
                                        this.cancel_recording(w);
                                        w.remove_window();
                                    })),
                            ),
                    )
                    .when_some(rail, |v, message| {
                        v.child(
                            div()
                                .mx(px(24.))
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0xe3edf9))
                                .child(message),
                        )
                    })
                    .child(page),
            )
            .when(
                !self.hits.is_empty() && self.search.focus_handle(cx).is_focused(w),
                |v| {
                    v.child(
                        div()
                            .absolute()
                            .top(px(112.))
                            .left(px(10.))
                            .w(px(310.))
                            .p(px(6.))
                            .rounded_md()
                            .shadow_lg()
                            .bg(rgb(0xffffff))
                            .children(self.hits.iter().copied().enumerate().map(
                                |(i, (page, tab, name))| {
                                    div()
                                        .id(("result", i))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .h(px(34.))
                                        .px(px(10.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when(i == self.active, |v| v.bg(rgb(0xe0ecfa)))
                                        .hover(|v| v.bg(rgb(0xe8f1fb)))
                                        .child(div().flex_1().child(name))
                                        .child(note(PAGES[page].0))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.navigate(page, tab, w, cx)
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
                                .child(format!("将在 {seconds} 秒后截图")),
                        ),
                )
            })
            .when_some(self.delay.as_ref(), |v, delay| {
                v.child(self.delay_dialog(delay, w, cx))
            })
    }
}
