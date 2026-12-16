#![windows_subsystem = "windows"]
#[cfg(feature = "frame-probe")]
mod frames;
mod input;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, ListAlignment, ListState,
    TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div, list, prelude::*, px, rgb,
    size,
};
use std::rc::Rc;
const NAME: &str = "Highlighter";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const COUNT: usize = 10_000;
const TOPICS: [(&str, &str); 4] = [
    ("截图标注", "在副屏框选一段文字，添加箭头和中文批注。"),
    ("跨屏贴图", "固定选区后切换鼠标穿透，检查底图位置。"),
    ("剪贴板", "返回输入框，用键盘选择上一条记录。"),
    ("录屏回放", "核对声音与画面是否同步，检查暂停后的时间轴。"),
];
actions!(lab, [Next, Previous, Toggle]);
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
}
impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input::field(cx);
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
            this.list.reset(this.rows.len());
            cx.notify()
        })
        .detach();
        Self {
            input,
            rows: Rc::new(filtered("")),
            list: ListState::new(COUNT, ListAlignment::Top, px(240.)),
            compact: false,
            density: cx.focus_handle().tab_stop(true).tab_index(2),
            query: String::new(),
        }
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
        let focused = self.input.focus_handle(cx).is_focused(window);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf6f7fa))
            .text_color(rgb(0x14283b))
            .p_6()
            .gap_3()
            .on_action(cx.listener(|this, _: &Next, w, cx| {
                if !this.input.read(cx).composing() {
                    w.focus_next(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Previous, w, cx| {
                if !this.input.read(cx).composing() {
                    w.focus_prev(cx)
                }
            }))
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
                    .child(
                        div()
                            .id("density")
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
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .when(rows.is_empty(), |d| {
                        d.child(div().p_4().child("没有匹配的消息"))
                    })
                    .child(
                        list(self.list.clone(), move |index, _, _| {
                            let i = rows[index];
                            let (title, text) = TOPICS[i % 4];
                            div()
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
                                .child(div().text_sm().text_color(rgb(0x465b71)).child(text))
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
                    .child("Tab 切换焦点     Shift + Tab 返回     空格切换布局"),
            )
    }
}
#[test]
fn search_samples() {
    assert_eq!(filtered("").len(), COUNT);
    assert_eq!(filtered(" 中文 ").len(), 2500);
    assert!(filtered("∅").is_empty());
}
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("{NAME} Native {VERSION}");
        return;
    }

    if let Err(e) = platform_win::initialize() {
        eprintln!("{e}");
        std::process::exit(1)
    };
    let inline = std::env::args_os().any(|arg| arg == "--embedded");
    let warm = !inline && std::env::args_os().any(|arg| arg == "--warm-ui");
    let secondary =
        inline || std::env::args_os().any(|arg| arg == "--secondary" || arg == "--frame-probe");
    let commands = if inline {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || highlighter_host::run(Some(tx)));
        if rx.recv_blocking().is_err() {
            return;
        }
        Some(rx)
    } else if warm {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            use std::io::Read;
            let mut pipe = std::io::stdin().lock();
            let mut signal = [0; 2];
            while pipe.read_exact(&mut signal).is_ok() && signal == *b"A1" {
                if tx.send_blocking(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    } else {
        None
    };
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        cx.bind_keys([
            KeyBinding::new("tab", Next, None),
            KeyBinding::new("shift-tab", Previous, None),
            KeyBinding::new("space", Toggle, Some("Density")),
        ]);
        if let Some(commands) = commands {
            cx.set_quit_mode(gpui::QuitMode::Explicit);
            if warm {
                let mut expiry = None;
                cx.on_window_closed(move |cx, _| {
                    if cx.windows().is_empty() {
                        let timer = cx
                            .background_executor()
                            .timer(std::time::Duration::from_secs(60));
                        expiry.replace(cx.spawn(async move |cx| {
                            timer.await;
                            cx.update(|cx| {
                                if cx.windows().is_empty() {
                                    cx.quit()
                                }
                            });
                        }));
                    }
                })
                .detach();
            }
            cx.spawn(async move |cx| {
                while commands.recv().await.is_ok() {
                    cx.update(|cx| {
                        if cx.windows().is_empty() {
                            open(cx, true)
                        }
                    });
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
        }
        open(cx, secondary);
    });
}
fn open(cx: &mut App, secondary: bool) {
    let display_id = if secondary {
        let primary = cx.primary_display().map(|display| display.id());
        let other = cx.displays().into_iter().find(|d| Some(d.id()) != primary);
        let (Some(_), Some(display)) = (primary, other) else {
            eprintln!("No secondary display available");
            cx.quit();
            return;
        };
        Some(display.id())
    } else {
        None
    };
    let bounds = Bounds::centered(display_id, size(px(660.), px(740.)), cx);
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
        if let Err(error) = opening.await {
            eprintln!("Could not open Highlighter: {error:#}");
            cx.update(|cx| cx.quit());
        } else if !secondary {
            cx.update(|cx| cx.activate(true));
        }
    })
    .detach();
}
