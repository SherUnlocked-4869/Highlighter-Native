use super::*;
use gpui::PathPromptOptions;

fn chooser(files: bool) -> PathPromptOptions {
    PathPromptOptions {
        files,
        directories: !files,
        multiple: false,
        prompt: Some(
            if files {
                "打开 PNG"
            } else {
                "选择导出目录"
            }
            .into(),
        ),
    }
}
impl Editor {
    pub(super) fn open_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let prompt = cx.prompt_for_paths(chooser(true));
        self.pending = true;
        cx.spawn_in(w, async move |editor, cx| {
            let path = prompt
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut p| p.pop());
            let loaded = if let Some(path) = path {
                Some(cx.background_spawn(async move { Source::open(path) }).await)
            } else {
                None
            };
            let _ = editor.update_in(cx, |this, w, cx| {
                this.pending = false;
                match loaded {
                    Some(Ok(source)) => {
                        this.version += 1;
                        this.plan = Plan::new(source.dim, Mode::Precise);
                        cx.drop_image(this.source.thumbnail.clone(), None);
                        this.source = source;
                        this.profile = None;
                        this.past.clear();
                        this.future.clear();
                        this.picked = None;
                        this.drag = None;
                        this.retry = None;
                        this.fit = true;
                        this.pan = [0.; 2];
                        this.sync(w, cx);
                        this.analyze(cx);
                    }
                    Some(Err(e)) => this.status = e.into(),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.export {
            cancel.store(true, Ordering::Release);
            self.status = "正在取消导出…".into();
            cx.notify();
            return;
        }
        if self.pending || self.plan.mode == Mode::Smart && self.analyzing {
            return;
        }
        if self.plan.pending() != 0 {
            self.status = "请先确认可能切字的切线".into();
            cx.notify();
            return;
        }
        if let Some((folder, pending)) = self.retry.take() {
            self.start_export(folder, pending, cx);
            return;
        }
        let selection: Vec<_> = self
            .plan
            .chosen
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.then_some(i))
            .collect();
        if selection.is_empty() {
            self.status = "请先勾选要导出的块".into();
            cx.notify();
            return;
        }
        let picker = cx.prompt_for_paths(chooser(false));
        self.pending = true;
        cx.spawn(async move |editor, cx| {
            let path = picker
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut p| p.pop());
            let _ = editor.update(cx, |this, cx| {
                this.pending = false;
                if let Some(folder) = path {
                    this.start_export(folder, selection, cx)
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn start_export(&mut self, folder: PathBuf, selection: Vec<usize>, cx: &mut Context<Self>) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.export = Some(cancel.clone());
        let image = self.source.full.clone();
        let blocks = self.plan.blocks(self.source.dim);
        let total = selection.len();
        self.status = format!("正在导出 0/{total}");
        cx.notify();
        cx.spawn(async move |editor, cx| {
            let mut written = 0;
            let mut reason = None;
            for &index in &selection {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let rect = blocks[index];
                let source = image.clone();
                let dir = folder.clone();
                let result = cx
                    .background_spawn(async move {
                        highlighter_host::write_block(
                            &dir,
                            index + 1,
                            source.as_raw(),
                            source.width(),
                            source.height(),
                            rect,
                        )
                    })
                    .await;
                if let Err(e) = result {
                    reason = Some(e);
                    break;
                }
                written += 1;
                if editor
                    .update(cx, |this, cx| {
                        this.status = format!("正在导出 {written}/{total}");
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = editor.update(cx, |this, cx| {
                this.export = None;
                this.status = if written == total {
                    format!("已导出 {written} 张 PNG 到 {}", folder.display())
                } else {
                    this.retry = Some((folder, selection[written..].to_vec()));
                    format!(
                        "{}，已写 {written} 张，待补 {} 张",
                        reason.unwrap_or("已取消导出"),
                        total - written
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }
}
