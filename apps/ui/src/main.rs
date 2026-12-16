use gpui::{
    App, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, rgb, size,
};

const NAME: &str = "Highlighter";
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct StartupView;

impl Render for StartupView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_3()
            .bg(rgb(0x101821))
            .text_color(rgb(0xf4f7fb))
            .child(div().w(px(36.)).h(px(5.)).rounded_full().bg(rgb(0xf4cd61)))
            .child(div().text_3xl().child(NAME))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xb1c0d1))
                    .child(format!("Native   /   {VERSION}   /   Windows 11")),
            )
    }
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("{NAME} Native {VERSION}");
        return;
    }

    let secondary = std::env::args_os().any(|arg| arg == "--secondary");
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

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
        let bounds = Bounds::centered(display_id, size(px(520.), px(320.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                focus: !secondary,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(NAME.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| StartupView),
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
    });
}
