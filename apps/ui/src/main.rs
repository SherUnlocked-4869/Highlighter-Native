#![windows_subsystem = "windows"]
use highlighter_host::ai;
mod answer;
mod clipboard;
mod document;
mod file_drag;
mod file_pin;
#[cfg(feature = "frame-probe")]
mod frames;
mod home;
mod input;
mod local_search;
#[cfg(feature = "input-probe")]
mod input_probe;
mod motion;
mod palette;
mod panel_chrome;
mod qr;
mod review;
mod selection;
mod split;
mod tones;
mod todo;
mod window_frame;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, ListAlignment, ListState,
    Role, TitlebarOptions, Toggled, Window, WindowBounds, WindowOptions, actions, div, list,
    prelude::*, px, rgb, size,
};
use std::rc::Rc;
const NAME: &str = "Highlighter";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const COUNT: usize = 10_000;
const TOPICS: [(&str, &str); 4] = [
    ("截图标注", "在副屏框选一段文字，添加箭头和中文批注。"),
    (
        "跨屏贴图",
        "固定选区后切换鼠标穿透，检查底图位置。\n🖼️ 拖动贴图时，保留原图像素。",
    ),
    (
        "剪贴板",
        "返回输入框，用键盘选择上一条记录。连续切换目标时，确认粘贴仍然进入原先的输入框。",
    ),
    ("录屏回放", "核对声音与画面是否同步，检查暂停后的时间轴。"),
];
actions!(
    lab,
    [
        Next,
        Previous,
        Toggle,
        Preferences,
        Save,
        Cancel,
        MoveUp,
        MoveDown,
        ExtendUp,
        ExtendDown,
        CopyRows
    ]
);
fn filtered(query: &str) -> Vec<usize> {
    let q = query.trim();
    let matched = TOPICS.map(|(title, body)| title.contains(q) || body.contains(q));
    (0..COUNT).filter(|i| matched[i % 4]).collect()
}
struct Workspace {
    input: Entity<input::TextInput>,
    rows: Rc<Vec<usize>>,
    list: ListState,
    compact: bool,
    density: FocusHandle,
    query: String,
    settings: FocusHandle,
    messages: FocusHandle,
    apply: FocusHandle,
    cancel: FocusHandle,
    draft: Option<Entity<input::TextInput>>,
    font_size: u8,
    invalid: bool,
    selection: Option<(usize, usize)>,
    body: selection::Selection,
}
fn parse_size(raw: &str) -> Option<u8> {
    raw.trim().parse().ok().filter(|v| (12..=22).contains(v))
}
fn selected_text(rows: &[usize], (a, b): (usize, usize)) -> Option<String> {
    let mut output = String::new();
    for &i in rows.get(a.min(b)..=a.max(b))? {
        if !output.is_empty() {
            output.push_str("\r\n\r\n");
        }
        let (heading, body) = TOPICS[i % TOPICS.len()];
        output.push_str(heading);
        output.push_str("\r\n");
        output.push_str(&body.replace('\n', "\r\n"));
    }
    Some(output)
}
impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input::field(
            cx,
            window,
            "搜索消息",
            "搜索 10,000 条消息",
            1,
            String::new(),
        );
        if std::env::args_os().any(|a| a == "--verify-release") {
            type Previous = (
                gpui::WeakEntity<Workspace>,
                gpui::WeakEntity<input::TextInput>,
            );
            thread_local! {static PREVIOUS:std::cell::RefCell<Option<Previous>>=const {std::cell::RefCell::new(None)};}
            let previous = PREVIOUS.replace(Some((cx.entity().downgrade(), input.downgrade())));
            if let Some((root, edit)) = previous
                && (root.upgrade().is_some() || edit.upgrade().is_some())
            {
                eprintln!("previous workspace or input still alive on reopen");
                std::process::exit(9)
            }
        }
        #[cfg(feature = "input-probe")]
        if std::env::args_os().any(|a| a == "--ime-probe") {
            let field = input.clone();
            window.on_next_frame(move |w, cx| input::ime_probe::run(field, w, cx));
        }
        #[cfg(feature = "input-probe")]
        if std::env::args_os().any(|a| a == "--selection-probe") {
            let view = cx.entity();
            window.on_next_frame(move |w, cx| input_probe::selection(view, w, cx, 0));
        }
        #[cfg(feature = "input-probe")]
        if std::env::args_os().any(|a| a == "--input-probe") {
            let view = cx.entity();
            window.on_next_frame(move |w, cx| input_probe::step(view, w, cx, 0));
        }
        #[cfg(feature = "frame-probe")]
        if std::env::args_os().any(|a| a == "--frame-probe") {
            cx.on_next_frame(window, |this, w, cx| {
                frames::step(this, w, cx, Default::default())
            });
        }
        window.focus(&input.focus_handle(cx), cx);
        cx.observe(&input, |this, input, cx| {
            let field = input.read(cx);
            if field.composing() || field.query() == this.query {
                return;
            }
            this.query = field.query().to_string();
            this.rows = Rc::new(filtered(&this.query));
            this.selection = None;
            this.body.clear();
            this.list.reset(this.rows.len());
            cx.notify()
        })
        .detach();
        let messages = cx.focus_handle().tab_stop(true).tab_index(7);
        cx.on_blur(&messages, window, |this, _, _| this.body.cancel())
            .detach();
        cx.observe_window_activation(window, |this, w, _| {
            if !w.is_window_active() {
                this.body.cancel();
            }
        })
        .detach();
        Self {
            input,
            rows: Rc::new(filtered("")),
            list: ListState::new(COUNT, ListAlignment::Top, px(240.)),
            compact: false,
            density: cx.focus_handle().tab_stop(true).tab_index(2),
            query: String::new(),
            settings: cx.focus_handle().tab_stop(true).tab_index(3),
            messages,
            apply: cx.focus_handle().tab_stop(true).tab_index(5),
            cancel: cx.focus_handle().tab_stop(true).tab_index(6),
            font_size: 14,
            draft: None,
            invalid: false,
            selection: None,
            body: selection::Selection::default(),
        }
    }
    fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).composing()
            || self.draft.as_ref().is_some_and(|d| d.read(cx).composing())
    }
    fn preferences(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        if let Some(draft) = &self.draft {
            w.focus(&draft.focus_handle(cx), cx);
        } else {
            let draft = input::field(
                cx,
                w,
                "正文字号",
                "12 至 22",
                4,
                self.font_size.to_string(),
            );
            draft.update(cx, |field, cx| field.focus_and_select_all(w, cx));
            self.draft = Some(draft);
        }
        cx.notify()
    }
    fn finish(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        if self.composing(cx) {
            return;
        }
        if save {
            let Some(value) = parse_size(draft.read(cx).query()) else {
                self.invalid = true;
                w.focus(&draft.focus_handle(cx), cx);
                cx.notify();
                return;
            };
            self.font_size = value;
            self.list.reset(self.rows.len());
        }
        self.invalid = false;
        self.draft = None;
        w.focus(&self.settings, cx);
        cx.notify()
    }
    fn select(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        self.body.clear();
        if self.rows.is_empty() {
            return;
        }
        let (start, cursor) = self.selection.unwrap_or((0, 0));
        let end = if self.selection.is_none() && !extend {
            0
        } else {
            cursor.saturating_add_signed(delta).min(self.rows.len() - 1)
        };
        self.selection = Some((if extend { start } else { end }, end));
        self.list.scroll_to_reveal_item(end);
        cx.notify();
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.compact = !self.compact;
        self.list.reset(self.rows.len());
        cx.notify()
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let compact = self.compact;
        let selection = self.selection;
        let draw_body = self.body.new_frame();
        let description = self.body.row_description();
        let font_size = self.font_size;
        let workspace = cx.entity().downgrade();
        let focused = self.input.focus_handle(cx).is_focused(window);
        div()
            .id("workspace")
            .role(Role::Application)
            .aria_label("Highlighter")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf6f7fa))
            .text_color(rgb(0x14283b))
            .p_6()
            .gap_3()
            .on_action(cx.listener(|this, _: &Next, w, cx| {
                if !this.composing(cx) {
                    w.focus_next(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Previous, w, cx| {
                if !this.composing(cx) {
                    w.focus_prev(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Preferences, w, cx| this.preferences(w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| this.finish(true, w, cx)))
            .on_action(cx.listener(|this, _: &Cancel, w, cx| this.finish(false, w, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().bg(rgb(0xffc847)).w(px(22.)).h(px(6.)).rounded_full())
                    .child(div().text_xl().child(NAME))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x526379))
                            .child("交互验证  /  A02"),
                    ),
            )
            .child(
                div()
                    .border_1()
                    .rounded_md()
                    .overflow_hidden()
                    .border_color(rgb(if focused { 0x2866cb } else { 0xd6dbe1 }))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("消息  ·  {} 条", rows.len()))
                    .child(div().flex_1())
                    .gap_2()
                    .child(
                        div()
                            .id("density")
                            .role(Role::Switch)
                            .aria_label("紧凑布局")
                            .aria_toggled(if compact {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .key_context("Density")
                            .track_focus(&self.density)
                            .cursor_pointer()
                            .rounded_md()
                            .px_3()
                            .py_1()
                            .text_sm()
                            .bg(rgb(0xe3e9f1))
                            .border_1()
                            .border_color(rgb(if self.density.is_focused(window) {
                                0x2866cb
                            } else {
                                0xe3e9f1
                            }))
                            .on_action(cx.listener(|this, _: &Toggle, _, cx| this.toggle(cx)))
                            .on_click(cx.listener(|this, _, w, cx| {
                                w.focus(&this.density, cx);
                                this.toggle(cx)
                            }))
                            .child(if compact {
                                "紧凑布局  ·  开"
                            } else {
                                "紧凑布局  ·  关"
                            }),
                    )
                    .child(
                        div()
                            .id("preferences")
                            .role(Role::Button)
                            .aria_label("显示设置")
                            .track_focus(&self.settings)
                            .key_context("PreferencesButton")
                            .rounded_md()
                            .text_sm()
                            .px_3()
                            .py_1()
                            .bg(rgb(0xe3e9f1))
                            .border_1()
                            .border_color(rgb(if self.settings.is_focused(window) {
                                0x2866cb
                            } else {
                                0xe3e9f1
                            }))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, w, cx| this.preferences(w, cx)))
                            .child(format!("字号  ·  {font_size}")),
                    ),
            )
            .when_some(self.draft.clone(), |root, draft| {
                root.child(
                    div()
                        .id("form")
                        .role(Role::Group)
                        .aria_label("显示设置")
                        .key_context("Form")
                        .bg(rgb(0xffffff))
                        .rounded_lg()
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .child(if self.invalid {
                                    "请输入 12 至 22 的整数"
                                } else {
                                    "正文字号（12–22）"
                                })
                                .text_color(rgb(if self.invalid { 0xb52534 } else { 0x234260 })),
                        )
                        .child(
                            div()
                                .w(px(94.))
                                .overflow_hidden()
                                .border_1()
                                .rounded_md()
                                .border_color(rgb(if draft.focus_handle(cx).is_focused(window) {
                                    0x2866cb
                                } else {
                                    0xc4cfdd
                                }))
                                .child(draft),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("apply")
                                .track_focus(&self.apply)
                                .role(Role::Button)
                                .aria_label("应用字号")
                                .bg(rgb(0x1759ae))
                                .text_color(rgb(0xffffff))
                                .rounded_md()
                                .px_3()
                                .py_1()
                                .cursor_pointer()
                                .border_2()
                                .border_color(rgb(if self.apply.is_focused(window) {
                                    0xffbd30
                                } else {
                                    0x1759ae
                                }))
                                .on_click(cx.listener(|this, _, w, cx| this.finish(true, w, cx)))
                                .child("应用"),
                        )
                        .child(
                            div()
                                .id("cancel")
                                .track_focus(&self.cancel)
                                .key_context("CancelButton")
                                .role(Role::Button)
                                .aria_label("取消修改")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if self.cancel.is_focused(window) {
                                    0x2866cb
                                } else {
                                    0xd4dce7
                                }))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, w, cx| this.finish(false, w, cx)))
                                .child("取消"),
                        ),
                )
            })
            .child(
                div()
                    .id("messages")
                    .role(Role::List)
                    .aria_label("消息列表")
                    .aria_description(self.body.description(self.selection))
                    .aria_keyshortcuts("Control+C Shift+ArrowUp Shift+ArrowDown")
                    .key_context("Messages")
                    .track_focus(&self.messages)
                    .relative()
                    .child(self.drag_surface(cx))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, w, cx| {
                            if this.body.begin(event.position, event.modifiers.shift) {
                                w.focus(&this.messages, cx);
                                this.selection = None;
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                            if this.body.extend(event.position, true) {
                                this.selection = None;
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                            if this.body.extend(event.position, true) {
                                this.selection = None;
                                cx.notify();
                            }
                        }),
                    )
                    .border_1()
                    .border_color(rgb(if self.messages.is_focused(window) {
                        0x2866cb
                    } else {
                        0xffffff
                    }))
                    .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.select(1, false, cx)))
                    .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.select(-1, false, cx)))
                    .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.select(1, true, cx)))
                    .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.select(-1, true, cx)))
                    .on_action(cx.listener(|this, _: &CopyRows, _, cx| {
                        if let Some(text) = this.copied_messages() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }))
                    .flex_1()
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .when(rows.is_empty(), |d| {
                        d.child(div().p_4().child("没有匹配的消息"))
                    })
                    .child(
                        list(self.list.clone(), move |index, _, _| {
                            let view = workspace.clone();
                            let i = rows[index];
                            let selected = selection
                                .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&index));
                            let (title, text) = TOPICS[i % 4];
                            div()
                                .id(("message", i))
                                .role(Role::ListItem)
                                .aria_label(format!("{title}，{text}"))
                                .when_some(description(index, text), |row, desc| {
                                    row.aria_description(desc)
                                })
                                .aria_selected(selected)
                                .aria_size_of_set(rows.len())
                                .aria_position_in_set(index + 1)
                                .when(selected, |row| row.bg(rgb(0xdcecff)))
                                .on_click(move |event, w, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        if this.rows.get(index) != Some(&i) {
                                            return;
                                        }
                                        if matches!(event, gpui::ClickEvent::Mouse(_))
                                            && this.body.active()
                                        {
                                            return;
                                        }
                                        if matches!(event, gpui::ClickEvent::Keyboard(_)) {
                                            this.body.clear();
                                        }
                                        w.focus(&this.messages, cx);
                                        let first = if event.modifiers().shift {
                                            this.selection.map_or(index, |p| p.0)
                                        } else {
                                            index
                                        };
                                        this.selection = Some((first, index));
                                        cx.notify();
                                    });
                                })
                                .w_full()
                                .flex()
                                .flex_col()
                                .px_4()
                                .py(if compact { px(5.) } else { px(13.) })
                                .gap_1()
                                .border_b_1()
                                .border_color(rgb(0xe9edf2))
                                .child(
                                    div().flex().justify_between().child(title).child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x6a7c91))
                                            .child(format!("{:05}", i + 1)),
                                    ),
                                )
                                .child(
                                    draw_body(index, text)
                                        .text_size(px(font_size as f32))
                                        .text_color(rgb(0x465b71)),
                                )
                                .when(!compact && i.is_multiple_of(3), |d| {
                                    d.child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x18725b))
                                            .child("待复核  ·  多屏与缩放"),
                                    )
                                })
                                .into_any_element()
                        })
                        .size_full(),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x536479))
                    .child("Tab 切换焦点     Shift + ↑↓ 连选消息     Ctrl + C 复制"),
            )
    }
}
#[test]
fn search_samples() {
    assert_eq!(filtered("").len(), COUNT);
    assert_eq!(filtered(" 中文 ").len(), 2500);
    assert!(filtered("∅").is_empty());
}
#[test]
fn size_is_bounded() {
    assert_eq!(parse_size(" 12 "), Some(12));
    assert_eq!(parse_size("22"), Some(22));
    for value in ["", "11", "23", "0", "14.5", "256", "中文"] {
        assert_eq!(parse_size(value), None);
    }
}
#[test]
fn copy_uses_filtered_order_and_preserves_paragraphs() {
    let rows = [2, 3, 5];
    let text = format!(
        "{}\r\n{}\r\n\r\n{}\r\n{}",
        TOPICS[3].0,
        TOPICS[3].1,
        TOPICS[1].0,
        TOPICS[1].1.replace('\n', "\r\n")
    );
    assert_eq!(selected_text(&rows, (2, 1)), Some(text));
    assert_eq!(selected_text(&rows, (0, 1)), selected_text(&rows, (1, 0)));
    assert_eq!(selected_text(&rows, (2, 3)), None);
    assert_eq!(selected_text(&[], (0, 0)), None);
}

// The Windows GPUI platform owns a shared D3D session and vsync thread even
// after the last window has been destroyed. Keep them through rapid reopens
// only in this opt-in experiment. The host still owns process expiry.
fn release_idle_graphics(cx: &mut App) -> gpui::Task<()> {
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_secs(2));
    cx.spawn(async move |cx| {
        timer.await;
        let detach = cx.update(|cx| {
            cx.windows()
                .is_empty()
                .then(|| cx.request_windowing(gpui::WindowingRequest::Headless))
        });
        if let Some(detach) = detach {
            if let Err(error) = detach.await {
                eprintln!("Could not release idle graphics: {error:#}");
            } else if std::env::args_os().any(|arg| arg == "--verify-release") {
                eprintln!("warm-graphics detached");
            }
        }
    })
}

fn main() {
    if std::env::args_os().any(|arg| arg == "--clipboard-isolated-edit")
        && (!cfg!(feature = "input-probe")
            || !std::env::args_os().skip(1).eq([
                "--secondary",
                "--clipboard",
                "--clipboard-isolated-edit",
            ]))
    {
        eprintln!("isolated EDIT requires the input-probe build and exact secondary panel flags");
        std::process::exit(2);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("{NAME} Native {VERSION}");
        return;
    }

    if let Err(e) = platform_win::initialize() {
        eprintln!("{e}");
        std::process::exit(1)
    };
    #[cfg(feature = "input-probe")]
    if std::env::args_os()
        .skip(1)
        .eq(["--secondary", "--tools-overlap-probe"])
    {
        if let Err(e) = highlighter_host::overlap_probe() {
            eprintln!("tools overlap failed: {e}");
            std::process::exit(3);
        }
        return;
    }
    #[cfg(feature = "input-probe")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--session-link-probe")
    {
        if let Err(e) = highlighter_host::session_probe() {
            eprintln!("session probe: {e}");
            std::process::exit(2);
        }
        return;
    }
    if let Some(arg) = std::env::args_os().nth(1)
        && (arg == "--selection-answer" || arg == "--restore-answer")
    {
        answer::launch(arg == "--restore-answer");
        return;
    }
    if std::env::args_os().skip(1).eq(["--pin-file"]) {
        file_pin::open();
        return;
    }
    if std::env::args_os().skip(1).eq(["--image-translation"]) {
        review::image_translation::launch();
        return;
    }
    if std::env::args_os()
        .skip(1)
        .eq(["--paragraph-review", "--proofread"])
    {
        review::proofread::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--paragraph-review")
    {
        review::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--document-ui")
    {
        document::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--qr-ui")
    {
        qr::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--split-ui")
    {
        split::launch();
        return;
    }
    if std::env::args_os().skip(1).eq(["--todo-ui"]) {
        todo::launch();
        return;
    }
    if std::env::args_os().skip(1).eq(["--local-search-ui"]) {
        local_search::launch();
        return;
    }
    if std::env::args_os().any(|arg| arg == "--clipboard") {
        clipboard::launch();
        return;
    }
    let inline = std::env::args_os().any(|arg| arg == "--embedded");
    let home = std::env::args_os().any(|arg| arg == "--home-ui");
    let warm = !inline && std::env::args_os().any(|arg| arg == "--warm-ui");
    let secondary = inline
        || warm
        || std::env::args_os().any(|arg| {
            arg == "--secondary"
                || arg == "--frame-probe"
                || arg == "--input-probe"
                || arg == "--ime-probe"
                || arg == "--selection-probe"
        });
    // Running the UI executable by hand must enter the same single-instance
    // route as the installed shortcut. Only the host creates a home child.
    if !secondary && !home {
        highlighter_host::run(None);
        return;
    }
    let warm = warm || home;
    let commands = if inline {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || highlighter_host::run(Some(tx)));
        if rx.recv_blocking().is_err() {
            return;
        }
        Some(rx)
    } else if warm {
        let (tx, rx) = async_channel::bounded(1);
        if home {
            // Authenticate before the wake thread starts its blocking read.
            // A failed check leaves privileged requests disabled.
            drop(platform_win::session::host_channel());
        }
        std::thread::spawn(move || {
            use std::io::Read;
            let mut pipe = std::io::stdin().lock();
            let mut signal = [0; 2];
            while pipe.read_exact(&mut signal).is_ok() {
                if signal[0] == b'P' && home {
                    let mut rest = [0; 6];
                    if pipe.read_exact(&mut rest).is_err() {
                        break;
                    }
                    highlighter_host::proxy::reply(signal[1], rest);
                } else if signal != *b"A1" || tx.send_blocking(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    } else {
        None
    };
    gpui_platform::application().run(move |cx: &mut App| {
        motion::refresh(cx);
        input::bind(cx);
        cx.bind_keys([
            KeyBinding::new("tab", Next, None),
            KeyBinding::new("shift-tab", Previous, None),
            KeyBinding::new("space", Toggle, Some("Density")),
            KeyBinding::new("enter", Preferences, Some("PreferencesButton")),
            KeyBinding::new("enter", Save, Some("Form")),
            KeyBinding::new("enter", Cancel, Some("CancelButton")),
            KeyBinding::new("escape", Cancel, Some("Form")),
            KeyBinding::new("up", MoveUp, Some("Messages")),
            KeyBinding::new("down", MoveDown, Some("Messages")),
            KeyBinding::new("shift-up", ExtendUp, Some("Messages")),
            KeyBinding::new("shift-down", ExtendDown, Some("Messages")),
            KeyBinding::new("ctrl-c", CopyRows, Some("Messages")),
        ]);
        if let Some(commands) = commands {
            cx.set_quit_mode(gpui::QuitMode::Explicit);
            let generation = Rc::new(std::cell::Cell::new(1_u64));
            let trim_gpu = warm && std::env::args_os().any(|arg| arg == "--trim-gpu");
            let idle_graphics = Rc::new(std::cell::Cell::new(None));
            if warm {
                let generation = generation.clone();
                let idle_graphics = idle_graphics.clone();
                cx.on_window_closed(move |cx, _| {
                    if cx.windows().is_empty() {
                        // The private parent pipe carries no text or window contents.
                        // Only the host can decide whether a later wake is in flight.
                        use std::io::Write;
                        let mut out = std::io::stdout().lock();
                        if out
                            .write_all(&generation.get().to_le_bytes())
                            .and_then(|_| out.flush())
                            .is_err()
                        {
                            cx.quit();
                        } else if trim_gpu {
                            idle_graphics.set(Some(release_idle_graphics(cx)));
                        }
                    }
                })
                .detach();
            }
            let initial = if home {
                home::open(cx)
            } else {
                open(cx, secondary)
            };
            cx.spawn(async move |cx| {
                // GPUI registers windows only when the returned Task runs. Await
                // each request before checking windows() for another wake.
                initial.await;
                while commands.recv().await.is_ok() {
                    generation.set(generation.get().wrapping_add(1));
                    // Dropping a GPUI task cancels the old timer before any
                    // asynchronous open. Windows applies mode switches inline.
                    drop(idle_graphics.take());
                    if trim_gpu {
                        let resume = cx.update(|cx| {
                            cx.graphical_environment().is_none().then(|| {
                                cx.request_windowing(gpui::WindowingRequest::Windowed(
                                    gpui::GraphicalEnvironment::detect(),
                                ))
                            })
                        });
                        if let Some(resume) = resume {
                            if let Err(error) = resume.await {
                                eprintln!("Could not restore graphics: {error:#}");
                                break;
                            }
                            if std::env::args_os().any(|arg| arg == "--verify-release") {
                                eprintln!("warm-graphics attached");
                            }
                        }
                    }
                    let pending = cx.update(|cx| {
                        if let Some(window) = cx.windows().first() {
                            if home {
                                let _ = window.update(cx, |_, w, cx| home::restore(w, cx));
                            }
                            None
                        } else if home {
                            Some(home::open(cx))
                        } else {
                            Some(open(cx, true))
                        }
                    });
                    if let Some(task) = pending {
                        task.await;
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        } else {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            open(cx, secondary).detach();
        }
    });
}
fn open(cx: &mut App, secondary: bool) -> gpui::Task<()> {
    let display_id = if secondary {
        let primary = cx.primary_display().map(|display| display.id());
        let other = cx.displays().into_iter().find(|d| Some(d.id()) != primary);
        let (Some(_), Some(display)) = (primary, other) else {
            eprintln!("No secondary display available");
            cx.quit();
            return gpui::Task::ready(());
        };
        Some(display.id())
    } else {
        None
    };
    let bounds = Bounds::centered(display_id, size(px(660.), px(740.)), cx);
    let transitions = if secondary && std::env::args_os().any(|arg| arg == "--no-transitions") {
        match platform_win::Opening::without_transitions() {
            Ok(scope) => Some(scope),
            Err(error) => {
                eprintln!("Cannot configure window transitions: {error}");
                cx.quit();
                return gpui::Task::ready(());
            }
        }
    } else {
        None
    };
    let opening = cx.open_window(
        WindowOptions {
            #[cfg(feature = "frame-probe")]
            inactive_frame_interval: if std::env::args_os().any(|v| v == "--frame-probe")
                && std::env::args_os().any(|v| v == "--uncapped-probe")
            {
                None
            } else {
                WindowOptions::default().inactive_frame_interval
            },
            display_id,
            focus: !secondary,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(NAME.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Workspace::new(window, cx)),
    );
    cx.spawn(async move |cx| {
        let result = opening.await;
        let applied = transitions
            .as_ref()
            .is_none_or(platform_win::Opening::applied);
        drop(transitions);
        if let Err(error) = result {
            eprintln!("Could not open Highlighter: {error:#}");
            cx.update(|cx| cx.quit());
        } else if !applied {
            eprintln!("Window transition attribute not applied");
            cx.update(|cx| cx.quit());
        } else if !secondary {
            cx.update(|cx| cx.activate(true));
        }
    })
}
