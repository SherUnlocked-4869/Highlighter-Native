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

pub(super) fn restore(window: &Window) {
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

mod recorder;
use gpui::{Div, EntityInputHandler, KeyDownEvent, MouseButton, Stateful};
const PAGES: [(&str, &str); 5] = [
    ("快捷功能", "\u{e945}"),
    ("划词工具", "\u{e8d2}"),
    ("剪贴板历史", "\u{e77f}"),
    ("截图与录制", "\u{e722}"),
    ("关于", "\u{e946}"),
];
const TABS: [&str; 3] = ["截图", "其它", "快捷键"];
const COMMANDS: [(usize, &str, &str, &str); 9] = [
    (CAPTURE, "截图", "自由框选、智能标注与导出", "\u{e722}"),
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
        REGION_COPY,
        "复制到剪贴板",
        "完成选区后立即复制",
        "\u{e8c8}",
    ),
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
struct Home {
    states: usize,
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
fn note(text: impl Into<gpui::SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(0x637486))
        .child(Into::<gpui::SharedString>::into(text))
}
fn control(id: impl Into<gpui::ElementId>, text: &'static str, enabled: bool) -> Stateful<Div> {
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
fn title(text: &'static str) -> Div {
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
                for (i, (_, name, desc, _)) in COMMANDS.iter().enumerate() {
                    if name.contains(&query) || desc.to_lowercase().contains(&query) {
                        this.hits.push((
                            0,
                            if i < 5 {
                                0
                            } else if i < 8 {
                                1
                            } else {
                                2
                            },
                            *name,
                        ));
                    }
                }
                for (page, tab, name) in [
                    (0, 2, "快捷键"),
                    (1, 0, "搜索引擎"),
                    (1, 0, "打开链接"),
                    (1, 0, "单行复制、查历史和收录"),
                    (2, 0, "启用剪贴板历史"),
                    (2, 0, "暂停记录"),
                    (2, 0, "记录文本和链接"),
                    (2, 0, "记录图片"),
                    (2, 0, "记录文件"),
                    (3, 0, "截图时包含主界面"),
                    (3, 0, "截图工具栏显示取色"),
                    (3, 0, "快速保存"),
                ] {
                    if name.contains(&query) {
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
                CAPTURE | CLIPBOARD | REGION_PIN..=REGION_SAVE_AS | REGION_TABLE
            ) {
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
        if self.states != 0 && self.recording.is_none() {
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
        if self.states & 128 != 0 && !matches!(cmd, CLIPBOARD | INCLUDE_HOME..=FAST_SAVE) {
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
    fn navigate(&mut self, page: usize, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.page = page;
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
        for (i, (cmd, label, detail, mark)) in COMMANDS.into_iter().enumerate() {
            if (self.tab == 0 && i >= 5) || (self.tab == 1 && !(5..8).contains(&i)) {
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
                    .on_click(cx.listener(move |this, _, w, cx| this.send(cmd, w, cx)))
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
            .child(
                div()
                    .id(("option", cmd))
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
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if cmd & CLIP_SETTINGS != 0 {
                            this.draft = Some(this.clipboard_draft() ^ (cmd as u32 & 31));
                            this.message = None;
                            cx.notify();
                        } else {
                            this.send(cmd, w, cx);
                        }
                    })),
            )
    }
    fn clipboard_draft(&self) -> u32 {
        self.draft.unwrap_or((self.states >> 16) as u32 & 31)
    }
    fn save_clipboard(&mut self, w: &Window, cx: &mut Context<Self>) {
        let value = self.clipboard_draft();
        if value & ENABLED != 0 && value & FORMATS == 0 {
            self.message = Some("请至少选择一种记录类型");
        } else {
            let status = Self::request(w, CLIP_SETTINGS | value as usize);
            if status == 0 {
                self.message = Some("剪贴板设置未保存");
            } else {
                self.states = status;
                self.draft = None;
                self.message = Some("已保存剪贴板设置");
            }
        }
        cx.notify();
    }
    fn settings(&self, cx: &mut Context<Self>) -> Div {
        let box_ = div().flex().flex_col().gap(px(8.));
        match self.page {
            1 => box_
                .child(title("划词工具栏"))
                .child(self.setting(
                    AUTO_SELECTION,
                    "启用划词工具栏",
                    "拖选或双击选中文字后显示。",
                    8,
                    cx,
                ))
                .child(
                    row().child(div().flex_1().child("搜索引擎")).child(
                        control(
                            "engine",
                            match (self.states >> 9) & 3 {
                                1 => "百度",
                                2 => "Google",
                                _ => "Bing",
                            },
                            false,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.send(SEARCH_ENGINE, w, cx))),
                    ),
                )
                .child(title("工具栏按钮"))
                .child(self.setting(
                    OPEN_LINK,
                    "打开链接",
                    "使用默认浏览器打开所选网址。",
                    11,
                    cx,
                ))
                .child(self.setting(
                    SELECTION_EXTRAS,
                    "单行复制、查历史和收录",
                    "在浮条中显示本地处理按钮。",
                    12,
                    cx,
                )),
            2 => {
                let mut view = box_.child(title("剪贴板历史"));
                for (flag, label, detail) in [
                    (
                        ENABLED,
                        "启用剪贴板历史",
                        "启用后在本机加密保存新复制的内容。复制敏感内容前请暂停。",
                    ),
                    (PAUSED, "暂停记录", "暂停期间保留已有记录。"),
                    (TEXT, "记录文本和链接", "包括多行文本和网页地址。"),
                    (IMAGES, "记录图片", "保存静态图片。"),
                    (FILES, "记录文件", "仅记录文件路径。"),
                ] {
                    view = view.child(self.setting(
                        CLIP_SETTINGS | flag as usize,
                        label,
                        detail,
                        0,
                        cx,
                    ));
                }
                view.child(
                    div().flex().justify_end().child(
                        control("save-clips", "保存", true)
                            .on_click(cx.listener(|this, _, w, cx| this.save_clipboard(w, cx))),
                    ),
                )
                .child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .child("剪贴板面板")
                                .child(note("本地加密保存，启动时清理超过 30 天的普通记录。")),
                        )
                        .child(
                            control("clipboard", "打开面板", true).on_click(
                                cx.listener(|this, _, w, cx| this.send(CLIPBOARD, w, cx)),
                            ),
                        ),
                )
                .child(
                    row()
                        .child(div().flex_1().child("打开剪贴板历史"))
                        .child(self.shortcut(CLIPBOARD, cx)),
                )
            }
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
                )),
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
    }
}
