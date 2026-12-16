//! Screenshot exports and the managed screenshot history have separate roots.
use super::*;
use highlighter_host::settings::output as directory;

pub(super) struct Output {
    pub(super) path: Entity<input::TextInput>,
    saved: String,
    error: Option<&'static str>,
    picking: bool,
}

impl Output {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let (saved, error) = match directory::configured() {
            Ok(Some(folder)) => (folder.to_string_lossy().into_owned(), None),
            Ok(None) => (String::new(), None),
            Err(message) => (String::new(), Some(message)),
        };
        let path = input::field(cx, w, "截图导出目录", "Screenshots", 0, saved.clone());
        path.update(cx, |field, _| field.compact = true);
        let focus = path.focus_handle(cx);
        cx.on_blur(&focus, w, |home, w, cx| home.commit_output(w, cx))
            .detach();
        Self {
            path,
            saved,
            error,
            picking: false,
        }
    }

    fn display(&self, value: &str, w: &mut Window, cx: &mut App) {
        self.path.update(cx, |field, cx| {
            if field.query() != value {
                let len = field.query().encode_utf16().count();
                field.replace_text_in_range(Some(0..len), value, w, cx);
            }
        });
    }
}

impl Home {
    fn commit_output(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let field = self.output.path.read(cx);
        if field.composing() {
            return;
        }
        let value = field.query().trim().to_owned();
        if field.query() == self.output.saved && self.output.error.is_none() {
            return;
        }
        match directory::save(&value) {
            Ok(()) => {
                self.output.display(&value, w, cx);
                self.output.saved = value;
                self.output.error = None;
            }
            Err(message) => self.output.error = Some(message),
        }
        cx.notify();
    }

    fn choose_output(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.output.picking {
            return;
        }
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择截图导出目录".into()),
        });
        self.output.picking = true;
        cx.spawn_in(w, async move |view, cx| {
            let choice = match prompt.await {
                Ok(Ok(Some(paths))) => paths
                    .into_iter()
                    .next()
                    .map(|p| {
                        p.into_os_string()
                            .into_string()
                            .map_err(|_| "目录名称无法显示，请重新选择")
                    })
                    .transpose(),
                Ok(Ok(None)) => Ok(None),
                _ => Err("无法打开目录选择窗口"),
            };
            let _ = view.update_in(cx, |home, w, cx| {
                home.output.picking = false;
                match choice {
                    Ok(Some(path)) => {
                        home.output.display(&path, w, cx);
                        home.commit_output(w, cx);
                    }
                    Ok(None) => (),
                    Err(message) => home.output.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn output_row(&self, cx: &mut Context<Self>) -> Div {
        let detail = if self.output.saved.is_empty() {
            "未自定义时使用程序目录下的 Screenshots 文件夹"
        } else {
            "当前使用自定义目录"
        };
        let label = general::label("截图导出目录", detail)
            .when_some(self.output.error, |d, error| {
                d.child(note(error).text_color(rgb(0xb33137)))
            });
        let entry = div()
            .min_w_0()
            .w(gpui::relative(0.45))
            .px(px(5.))
            .border_1()
            .rounded_md()
            .border_color(rgb(if self.output.error.is_some() {
                0xc95753
            } else {
                0xd3dfec
            }))
            .bg(rgb(0xffffff))
            .capture_key_down(cx.listener(|home, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "enter" && !home.output.path.read(cx).composing() {
                    w.focus(&home.focus, cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.output.path.clone());
        let picker = control("choose-output-folder", "选择", false)
            .aria_label("选择截图导出目录")
            .flex_none()
            .when(self.output.picking, |b| b.opacity(0.55))
            .when(!self.output.picking, |b| {
                b.tab_index(0)
                    .on_click(cx.listener(|home, _, w, cx| home.choose_output(w, cx)))
            });
        row().child(label).child(entry).child(picker)
    }
}
