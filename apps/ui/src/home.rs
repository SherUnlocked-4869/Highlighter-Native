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
        size(px(780.).min(area.width), px(648.).min(area.height)),
        cx,
    );
    let opening = cx.open_window(
        WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(490.).min(area.width), px(360.).min(area.height))),
            titlebar: Some(TitlebarOptions {
                title: Some(NAME.into()),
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

struct Home {
    states: usize,
    stops: [FocusHandle; SELECTION_EXTRAS - CAPTURE + 1],
}

impl Home {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.send(STATUS, w, cx);
            }
        })
        .detach();
        let stops = std::array::from_fn(|i| {
            let tab = match i + CAPTURE {
                CAPTURE => 1,
                REGION_PIN..=REGION_SAVE_AS => i + CAPTURE - REGION_PIN + 2,
                _ => i + REGION_ACTIONS.len() + 1,
            };
            cx.focus_handle().tab_index(tab as isize).tab_stop(true)
        });
        w.focus(&stops[0], cx);
        let mut home = Self { states: 0, stops };
        home.send(STATUS, w, cx);
        home
    }

    fn send(&mut self, command: usize, w: &Window, cx: &mut Context<Self>) {
        if self.states & 128 != 0 && !matches!(command, STATUS | CLIPBOARD) {
            return;
        }
        let Some(window) = handle(w) else { return };
        let host = unsafe { FindWindowW(platform_win::HOST, std::ptr::null()) };
        let mut states = 0;
        if !host.is_null() {
            unsafe {
                if matches!(command, CAPTURE | CLIPBOARD | REGION_PIN..=REGION_SAVE_AS) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(host, &mut pid);
                    AllowSetForegroundWindow(pid);
                    if PostMessageW(host, COMMAND, command, window as isize) != 0 {
                        return;
                    }
                } else {
                    SendMessageTimeoutW(
                        host,
                        COMMAND,
                        command,
                        window as isize,
                        SMTO_BLOCK | SMTO_ABORTIFHUNG,
                        350,
                        &mut states,
                    );
                }
            }
        }
        self.states = states;
        cx.notify();
    }

    fn button(
        &self,
        command: usize,
        label: &'static str,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(("home", command))
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&self.stops[command - CAPTURE])
            .cursor_pointer()
            .px_4()
            .py_2()
            .rounded_md()
            .flex_none()
            .text_sm()
            .border_1()
            .border_color(rgb(if primary { 0x1759ae } else { 0xd2dfef }))
            .focus_visible(|s| s.border_color(rgb(0xe28a12)))
            .bg(rgb(if primary { 0x1759ae } else { 0xf2f6fb }))
            .text_color(rgb(if primary { 0xffffff } else { 0x234260 }))
            .hover(move |s| s.bg(rgb(if primary { 0x104a94 } else { 0xdce9fa })))
            .child(label)
            .on_click(cx.listener(move |this, _, w, cx| this.send(command, w, cx)))
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = || {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .rounded_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xdce4ee))
                .px_4()
        };
        let row = || div().flex().items_center().gap_3().py_3();
        let note = |text: &'static str| div().text_sm().text_color(rgb(0x536981)).child(text);
        let mut shortcuts = div().flex().flex_wrap().gap_2().pb_3();
        for (command, label) in REGION_ACTIONS {
            shortcuts = shortcuts.child(self.button(command, label, false, cx));
        }
        let mut bindings = card();
        for (command, title, keys) in [
            (SCREENSHOT_KEY, "截图", "F1"),
            (SELECTION_KEY, "划词工具栏", "Ctrl + Shift + F8"),
            (CLIPBOARD_KEY, "剪贴板", "Ctrl + Shift + F9"),
        ] {
            let state = (self.states >> ((command - SCREENSHOT_KEY) * 2)) & 3;
            let label = match state {
                1 => "停用",
                2 => "注册失败，重试",
                _ => "启用",
            };
            bindings = bindings.child(
                row()
                    .child(div().flex_1().child(title))
                    .child(note(keys))
                    .child(self.button(command, label, false, cx)),
            );
        }
        div()
            .id("home-page")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(0xf5f8fc))
            .text_color(rgb(0x152d47))
            .on_action(cx.listener(|_, _: &Next, w, cx| w.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, w, cx| w.focus_prev(cx)))
            .child(
                div()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(22.)).h(px(6.)).rounded_full().bg(rgb(0xffc847)))
                            .child(div().text_xl().child("快捷功能")),
                    )
                    .child(
                        card()
                            .child(
                                row()
                                    .child(
                                        div()
                                            .flex_1()
                                            .child("截图")
                                            .child(note("框选后可标注、复制、保存或贴图")),
                                    )
                                    .child(self.button(CAPTURE, "开始截图", true, cx)),
                            )
                            .child(shortcuts)
                            .child(
                                row()
                                    .child(
                                        div()
                                            .flex_1()
                                            .child("剪贴板")
                                            .child(note("查看历史、搜索内容或设置记录方式")),
                                    )
                                    .child(self.button(CLIPBOARD, "打开面板", false, cx)),
                            ),
                    )
                    .child(div().mt_2().text_lg().child("划词工具"))
                    .child(
                        card()
                            .child(
                                row()
                                    .child(
                                        div()
                                            .flex_1()
                                            .child("划词工具栏")
                                            .child(note("拖选或双击选中文字后显示工具栏")),
                                    )
                                    .child(self.button(
                                        AUTO_SELECTION,
                                        if self.states & 256 != 0 {
                                            "停用"
                                        } else {
                                            "启用"
                                        },
                                        self.states & 256 != 0,
                                        cx,
                                    )),
                            )
                            .child(row().child(div().flex_1().child("搜索引擎")).child(
                                self.button(
                                    SEARCH_ENGINE,
                                    match (self.states >> 9) & 3 {
                                        1 => "百度",
                                        2 => "Google",
                                        _ => "Bing",
                                    },
                                    false,
                                    cx,
                                ),
                            ))
                            .child(row().child(div().flex_1().child("打开链接")).child(
                                self.button(
                                    OPEN_LINK,
                                    if self.states & 2048 != 0 {
                                        "停用"
                                    } else {
                                        "启用"
                                    },
                                    self.states & 2048 != 0,
                                    cx,
                                ),
                            ))
                            .child(
                                row()
                                    .child(div().flex_1().child("单行复制、查历史和收录"))
                                    .child(self.button(
                                        SELECTION_EXTRAS,
                                        if self.states & 4096 != 0 {
                                            "停用"
                                        } else {
                                            "启用"
                                        },
                                        self.states & 4096 != 0,
                                        cx,
                                    )),
                            ),
                    )
                    .child(div().mt_2().text_lg().child("快捷键"))
                    .child(bindings)
                    .child(note(
                        "快捷键设置在本次运行期间生效。关闭主界面后，双击托盘图标可重新打开。",
                    ))
                    .when(self.states & 128 != 0, |v| {
                        v.child("游戏模式已开启，截图和快捷键已暂停。可在托盘菜单中关闭。")
                    })
                    .when(self.states == 0, |v| {
                        v.child(
                            div()
                                .text_color(rgb(0xa24020))
                                .child("托盘暂时无响应，请重新打开主界面。"),
                        )
                    }),
            )
    }
}
