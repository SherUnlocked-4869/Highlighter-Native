//! Screenshot exports and the managed screenshot history have separate roots.
use platform_win::locale::tr;
use super::*;
use highlighter_host::settings::output as directory;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Folder {
    Export,
    History,
}

impl Folder {
    fn title(self) -> &'static str {
        match self {
            Self::Export => "截图导出目录",
            Self::History => "截图历史存储目录",
        }
    }

    fn prompt(self) -> &'static str {
        match self {
            Self::Export => "选择截图导出目录",
            Self::History => "选择截图历史存储目录",
        }
    }
}

pub(super) struct Output {
    pub(super) path: Entity<input::TextInput>,
    saved: String,
    error: Option<&'static str>,
    picking: bool,
}

impl Output {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(kind: Folder, w: &mut Window, cx: &mut Context<Home>) -> Self {
        let saved = "sample-path-".repeat(25);
        let path = input::field(cx, w, kind.title(), "", 0, saved.clone());
        path.update(cx, |field, _| field.compact = true);
        Self { path, saved, error: None, picking: false }
    }

    pub(super) fn prepare(kind: Folder) -> impl FnOnce(&mut Window, &mut Context<Home>) -> Self {
        let path = match kind {
            Folder::Export => directory::preferred(),
            Folder::History => gallery::history_directory()
                .map(Some)
                .ok_or("无法读取截图历史存储目录"),
        };
        let (saved, error) = match path {
            Ok(Some(folder)) => (folder.to_string_lossy().into_owned(), None),
            Ok(None) => (String::new(), None),
            Err(message) => (String::new(), Some(message)),
        };
        move |w, cx| {
            let hint = if kind == Folder::Export {
                "请选择保存目录"
            } else {
                "请选择本地目录"
            };
            let path = input::field(cx, w, kind.title(), hint, 0, saved.clone());
            path.update(cx, |field, _| field.compact = true);
            let focus = path.focus_handle(cx);
            cx.on_blur(&focus, w, move |home, w, cx| {
                home.commit_output(kind, w, cx)
            })
            .detach();
            Self {
                path,
                saved,
                error,
                picking: false,
            }
        }
    }

    pub(super) fn refresh_destination(&mut self, w: &mut Window, cx: &mut App) {
        if self.picking
            || self.error.is_some()
            || self.path.read(cx).query() != self.saved
            || self.path.focus_handle(cx).is_focused(w)
        {
            return;
        }
        if let Ok(Some(path)) = directory::preferred()
            && let Some(value) = path.to_str()
            && value != self.saved
        {
            self.display(value, w, cx);
            self.saved = value.to_owned();
        }
    }

    fn display(&self, value: &str, w: &mut Window, cx: &mut App) {
        input::sync_text(&self.path, value, w, cx);
    }
}

impl Home {
    fn commit_output(&mut self, kind: Folder, w: &mut Window, cx: &mut Context<Self>) {
        let folder = &mut self.folders[kind as usize];
        let field = folder.path.read(cx);
        if field.composing() {
            return;
        }
        let value = field.query().trim().to_owned();
        if field.query() == folder.saved && folder.error.is_none() {
            return;
        }
        let result = match kind {
            Folder::Export => directory::save(&value),
            Folder::History if value.is_empty() => Err("请填写截图历史存储目录"),
            Folder::History => gallery::set_history_directory(&value),
        };
        match result {
            Ok(()) => {
                if kind == Folder::History {
                    // Discard any selection or decoded thumbnails from the old root.
                    self.shots_mark = None;
                    self.shots =
                        (self.page == 6).then(|| cx.new(|cx| shots::Gallery::new(w, cx, None)));
                    self.message = Some("已切换截图历史目录，原有文件留在原目录");
                }
                folder.display(&value, w, cx);
                folder.saved = value;
                folder.error = None;
            }
            Err(message) => folder.error = Some(message),
        }
        input::notify_after_edit(cx);
    }

    fn choose_output(&mut self, kind: Folder, w: &mut Window, cx: &mut Context<Self>) {
        let folder = &mut self.folders[kind as usize];
        if folder.picking {
            return;
        }
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr(kind.prompt()).into()),
        });
        folder.picking = true;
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
                home.folders[kind as usize].picking = false;
                match choice {
                    Ok(Some(path)) => {
                        home.folders[kind as usize].display(&path, w, cx);
                        home.commit_output(kind, w, cx);
                    }
                    Ok(None) => (),
                    Err(message) => home.folders[kind as usize].error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn output_row(&self, kind: Folder, cx: &Context<Self>) -> Div {
        let folder = &self.folders[kind as usize];
        let detail = if kind == Folder::History {
            "切换目录后，原有截图留在原目录，切回即可查看。"
        } else if folder.saved.is_empty() {
            "首次保存时选择位置，之后记住上次保存目录。"
        } else {
            "另存为 PNG 后，快速保存将使用上次选择的目录。"
        };
        let label = general::label(kind.title(), detail).when_some(folder.error, |d, error| {
            d.child(note(error).text_color(rgb(0xb33137)))
        });
        let entry = div()
            .min_w_0()
            .w(gpui::relative(0.45))
            .px(px(5.))
            .border_1()
            .rounded(general::edge(6.))
            .border_color(rgb(if folder.error.is_some() {
                0xc95753
            } else {
                0xd3dfec
            }))
            .bg(rgb(0xffffff))
            .capture_key_down(cx.listener(move |home, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "enter"
                    && !home.folders[kind as usize].path.read(cx).composing()
                {
                    w.focus(&home.focus, cx);
                    cx.stop_propagation();
                }
            }))
            .child(folder.path.clone());
        let picker = action_button(("choose-output-folder", kind as usize), tr("选择").into(), false, !folder.picking)
            .aria_label(tr(kind.prompt()))
            .flex_none()
            .when(!folder.picking, |b| {
                b.tab_index(0)
                    .on_click(cx.listener(move |home, _, w, cx| home.choose_output(kind, w, cx)))
            });
        toolbar::entry(false)
            .child(label)
            .child(entry)
            .child(picker)
    }
}
