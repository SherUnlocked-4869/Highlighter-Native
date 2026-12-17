//! Folder pickers and preview stay in the home process. Restore sends only
//! the selected locations and the digest approved in the confirmation.
use super::*;
use highlighter_host::settings::data::backup::{self, Inspection, Interrupted, Module, Preview};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct Backups {
    modules: [bool; 4],
    target: Option<PathBuf>,
    source: Option<PathBuf>,
    external: Option<PathBuf>,
    preview: Option<Preview>,
    interrupted: Option<Interrupted>,
    busy: Option<&'static str>,
    cancel: Option<Arc<AtomicBool>>,
    closing: bool,
}
impl Default for Backups {
    fn default() -> Self {
        Self {
            modules: [true, true, false, true],
            target: None,
            source: None,
            external: None,
            preview: None,
            interrupted: None,
            busy: None,
            cancel: None,
            closing: false,
        }
    }
}

impl Backups {
    fn cancel(&mut self) {
        if let Some(token) = &self.cancel {
            token.store(true, Ordering::Relaxed);
            self.busy = Some("正在取消…");
        }
    }

    pub(super) fn allow_close(&mut self) -> bool {
        if self.cancel.is_none() {
            return true;
        }
        self.closing = true;
        self.cancel();
        false
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Location {
    Target,
    Source,
    External,
    Restore,
}
impl Location {
    fn label(self) -> &'static str {
        match self {
            Self::Target => "备份目标目录",
            Self::Source => "备份来源目录",
            Self::External => "外部截图历史目录",
            Self::Restore => "选择空文件夹作为新的软件数据目录",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Create,
    Inspect,
    Restore,
    Remove,
}
impl Job {
    fn label(self) -> &'static str {
        match self {
            Self::Create => "创建备份",
            Self::Inspect => "预览备份",
            Self::Restore => "恢复备份",
            Self::Remove => "删除未完成备份",
        }
    }
}

fn size_label(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n as f64 / 1_048_576.),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.),
    }
}

fn preview_card(info: &Preview) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(12.))
        .border_t_1()
        .border_color(rgb(0xe0e6ee))
        .bg(rgb(0xf7f9fc));
    let count: usize = info
        .modules
        .iter()
        .filter(|s| s.module != Module::Settings)
        .map(|s| s.count)
        .sum();
    card = card
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("备份预览"),
        )
        .child(note(format!(
            "Native {}   ·   格式 {}   ·   {} 个文件   ·   {}",
            info.version,
            info.format,
            count + 1,
            size_label(info.total)
        )))
        .child(note(format!("清单 SHA-256   {}…", &info.checksum[..16])));
    for summary in &info.modules {
        let unit = if summary.module == Module::Settings {
            "项偏好"
        } else {
            "个文件"
        };
        let value = if summary.count == 0 {
            "无记录，恢复时保留当前数据".into()
        } else {
            format!(
                "{} {}   ·   {}",
                summary.count,
                unit,
                size_label(summary.bytes)
            )
        };
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(summary.module.label())
                .child(note(value)),
        );
    }
    if info.external && info.has(Module::Captures) {
        card = card.child(note(
            "包含外部截图历史。恢复后从新数据目录读取，原外部目录保留。",
        ));
    }
    if info.has(Module::Captures) {
        card =
            card.child(note("截图、标签和识别文字未加密，请妥善保管。").text_color(rgb(0xb42318)));
    }
    if !info.needs_folder() && !info.has(Module::Settings) {
        card = card.child(note("没有可恢复的数据。"));
    }
    card
}

impl Home {
    fn backup_picker(&mut self, which: Location, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        self.system.pending = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(which.label().into()),
        });
        cx.spawn_in(w, async move |home, cx| {
            let choice = picker.await;
            let _ = home.update_in(cx, |this, w, cx| {
                this.system.pending = false;
                let path = match choice {
                    Ok(Ok(Some(mut paths))) => paths.pop(),
                    Ok(Ok(None)) => None,
                    _ => {
                        this.message = Some("无法打开文件夹选择窗口");
                        None
                    }
                };
                if let Some(path) = path {
                    this.message = None;
                    let state = &mut this.system.backups;
                    match which {
                        Location::Target => state.target = Some(path),
                        Location::Source => {
                            state.source = Some(path);
                            state.preview = None;
                            state.interrupted = None;
                            this.backup_action(Job::Inspect, w, cx);
                        }
                        Location::External => {
                            state.external = Some(path);
                            state.modules[0] = true;
                        }
                        Location::Restore => this.submit_restore(Some(path)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn backup_action(&mut self, job: Job, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let state = &mut self.system.backups;
        let create = job == Job::Create;
        let modules: Vec<_> = Module::ALL
            .into_iter()
            .zip(state.modules)
            .filter_map(|(module, on)| on.then_some(module))
            .collect();
        if create && modules.is_empty() {
            self.message = Some("请至少选择一个备份模块。");
            cx.notify();
            return;
        }
        let folder = if create {
            state.target.clone()
        } else {
            state.source.clone()
        };
        let Some(folder) = folder else {
            self.message = Some(if create {
                "请先选择备份目标目录。"
            } else {
                "请先选择备份来源目录。"
            });
            cx.notify();
            return;
        };
        // Recheck on Restore before closing any work. The host also binds
        // the actual copy to the manifest approved in the prompt.
        let previous = state.preview.as_ref().map(|p| p.checksum.clone());
        let remove = if job == Job::Remove {
            let Some(info) = state.interrupted.take().filter(|v| v.path == folder) else {
                self.message = Some("请重新预览未完成的备份。");
                cx.notify();
                return;
            };
            Some(info)
        } else {
            None
        };
        let external = state.external.clone();
        state.interrupted = None;
        if !create {
            state.preview = None;
        }
        state.busy = Some(if create {
            "正在创建备份…"
        } else if remove.is_some() {
            "正在核对并删除未完成的备份…"
        } else {
            "正在校验备份…"
        });
        let cancel = Arc::new(AtomicBool::new(false));
        state.cancel = Some(cancel.clone());
        self.system.pending = true;
        self.message = None;
        cx.spawn_in(w, async move |home, cx| {
            let result = cx
                .background_spawn(async move {
                    if let Some(info) = remove {
                        info.remove(&cancel).map(|_| None)
                    } else if create {
                        backup::create(&folder, modules, external.as_deref(), &cancel)
                            .map(|v| Some(Inspection::Complete(v)))
                    } else {
                        backup::inspect(&folder, &cancel).map(Some)
                    }
                })
                .await;
            let _ = home.update_in(cx, |this, w, cx| {
                this.system.pending = false;
                let state = &mut this.system.backups;
                state.busy = None;
                state.cancel = None;
                if state.closing {
                    w.remove_window();
                    return;
                }
                match result {
                    Err(reason) => this.message = Some(reason),
                    Ok(None) => {
                        state.source = None;
                        this.message = Some("已删除未完成的备份。");
                    }
                    Ok(Some(Inspection::Incomplete(info))) => {
                        state.source = Some(info.path.clone());
                        state.interrupted = Some(info);
                        this.message = Some("这份备份没有完成，无法恢复。");
                    }
                    Ok(Some(Inspection::Complete(preview))) => {
                        let changed = previous.is_some_and(|hash| hash != preview.checksum);
                        state.source = Some(preview.path.clone());
                        state.preview = Some(preview);
                        this.message = Some(if create {
                            "备份已创建，来源目录已更新。"
                        } else {
                            "备份校验完成。"
                        });
                        if job == Job::Restore && this.page == 8 {
                            if changed {
                                this.message = Some("备份已变化，请核对新预览后再恢复。");
                            } else {
                                this.confirm_restore(w, cx);
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_delete_backup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let Some(info) = &self.system.backups.interrupted else {
            return;
        };
        let detail = format!(
            "{}\n共 {} 个文件，{}。此操作不可撤销，中止清理也不会恢复已删除的文件。",
            info.path.display(),
            info.count,
            size_label(info.bytes)
        );
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            "删除这个未完成的备份？",
            Some(&detail),
            &["取消", "删除未完成备份"],
            cx,
        );
        self.system.pending = true;
        cx.spawn_in(w, async move |home, cx| {
            let confirmed = matches!(answer.await, Ok(1));
            let _ = home.update_in(cx, |home, w, cx| {
                home.system.pending = false;
                if confirmed && home.page == 8 {
                    home.backup_action(Job::Remove, w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.system.backups.preview.as_ref() else {
            return;
        };
        let select = info.needs_folder();
        if !select && !info.has(Module::Settings) {
            self.message = Some("备份中没有可恢复的数据。");
            cx.notify();
            return;
        }
        if info.has(Module::Conversations) && !highlighter_host::ai::transcript::enabled() {
            self.message = Some("请先在划词工具中启用「保存对话到本地」，再恢复含对话的备份。");
            cx.notify();
            return;
        }
        let modules = info
            .modules
            .iter()
            .filter(|s| s.count > 0)
            .map(|s| s.module.label())
            .collect::<Vec<_>>()
            .join("、");
        let mut detail = format!("从 {} 恢复{}。", info.path.display(), modules);
        if select {
            detail.push_str(
                "请选择新的空目录。备份中的历史将替代对应记录，其他历史沿用当前数据。原目录保留。",
            );
        }
        if info.has(Module::Captures) {
            detail.push_str("截图历史将切换到新数据目录。");
        }
        if info.has(Module::Settings) {
            detail.push_str(
                "会覆盖快捷键、自动划词、剪贴板记录开关等偏好。保留供应商、API 密钥及自启动设置。",
            );
        }
        detail.push_str("重启会关闭贴图和编辑窗口，请先保存工作。");
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            "确定恢复备份并重启？",
            Some(&detail),
            &[
                if select {
                    "选择目录并恢复"
                } else {
                    "恢复并重启"
                },
                "取消",
            ],
            cx,
        );
        self.system.pending = true;
        self.message = None;
        cx.spawn_in(w, async move |home, cx| {
            let confirmed = matches!(answer.await, Ok(0));
            let _ = home.update_in(cx, |this, w, cx| {
                this.system.pending = false;
                if confirmed {
                    if select {
                        this.backup_picker(Location::Restore, w, cx);
                    } else {
                        this.submit_restore(None);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_restore(&mut self, dest: Option<PathBuf>) {
        let Some(info) = &self.system.backups.preview else {
            return;
        };
        self.message = Some(match backup::request_restore(info, dest) {
            Ok(()) => {
                self.system.pending = true;
                "正在恢复备份，请等待应用重启。"
            }
            Err(e) => e,
        });
    }

    pub(super) fn backup_card(&self, cx: &Context<Self>) -> Div {
        let idle = !self.system.pending;
        let state = &self.system.backups;
        let line = || {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .flex_none()
                .px(px(10.))
                .py(px(if general::compact() { 6. } else { 10. }))
                .border_b_1()
                .border_color(rgb(0xe0e6ee))
        };
        let mut options = div().flex().items_center().flex_wrap().gap(px(12.));
        for (i, module) in Module::ALL.into_iter().enumerate() {
            let on = state.modules[i];
            options = options.child(
                div()
                    .id(("backup-module", i))
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(module.label())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .child(
                        div()
                            .size(px(16.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(if on { 0x155fb0 } else { 0xb7c3d2 }))
                            .bg(rgb(if on { 0x155fb0 } else { 0xffffff }))
                            .text_color(general::on_accent())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if on { "✓" } else { "" }),
                    )
                    .child(module.label())
                    .when(!idle, |d| d.opacity(0.55).cursor_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.system.pending {
                            return;
                        }
                        this.system.backups.modules[i] = !this.system.backups.modules[i];
                        this.message = None;
                        cx.notify();
                    })),
            );
        }
        let mut card = div().flex().flex_col().flex_none().overflow_hidden()
            .rounded(general::radius()).bg(rgb(0xffffff)).border_1().border_color(rgb(0xe0e6ee))
            .child(self.spot("备份模块", line()).flex_col().items_start()
                .child("备份模块").child(options)
                .child(note("勾选项只用于创建备份。截图和识别文字未加密。设置不含供应商、API 密钥和自启动。")));
        for (which, path, hint) in [
            (
                Location::Target,
                &state.target,
                "在此新建带日期的备份文件夹",
            ),
            (
                Location::Source,
                &state.source,
                "选择 Native 备份文件夹后自动预览",
            ),
            (
                Location::External,
                &state.external,
                "留空时使用当前截图历史目录，不含另存图片",
            ),
        ] {
            let name = which.label();
            let value = path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| hint.to_owned());
            card = card.child(
                self.spot(name, line())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name)
                            .child(note(value).truncate()),
                    )
                    .child(
                        control(("backup-folder", which as usize), "选择", false)
                            .tab_index(0)
                            .when(!idle, |d| d.opacity(0.55).cursor_default())
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.backup_picker(which, w, cx)),
                            ),
                    )
                    .when(
                        which == Location::Source && state.preview.is_some(),
                        |line| {
                            line.child(
                                control("open-backup-folder", "打开", false)
                                    .tab_index(0)
                                    .when(!idle, |d| d.opacity(0.55).cursor_default())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.system.pending
                                            && let Some(preview) = &this.system.backups.preview
                                        {
                                            this.message = preview.open().err();
                                            cx.notify();
                                        }
                                    })),
                            )
                        },
                    )
                    .when(which == Location::External, |line| {
                        line.child(
                            control("clear-backup-folder", "清空", false)
                                .tab_index(0)
                                .when(!idle || path.is_none(), |d| {
                                    d.opacity(0.55).cursor_default()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.system.pending {
                                        this.system.backups.external = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            );
        }
        let mut actions = div().flex().items_center().flex_wrap().gap(px(8.));
        for job in [Job::Create, Job::Inspect, Job::Restore] {
            let disabled = !idle || (job == Job::Restore && state.interrupted.is_some());
            actions = actions.child(
                self.spot(job.label(), div()).rounded_md().child(
                    control(
                        ("backup-job", job as usize),
                        job.label(),
                        job == Job::Create,
                    )
                    .tab_index(0)
                    .when(disabled, |d| d.opacity(0.55).cursor_default())
                    .when(!disabled, |d| {
                        d.on_click(
                            cx.listener(move |this, _, w, cx| this.backup_action(job, w, cx)),
                        )
                    }),
                ),
            );
        }
        card.child(
            line()
                .flex_wrap()
                .child(
                    note(state.busy.unwrap_or("仅限本机当前 Windows 账户恢复。"))
                        .flex_1()
                        .min_w(px(144.)),
                )
                .when_some(state.cancel.as_ref(), |d, token| {
                    d.child(
                        control("cancel-backup", "取消", false)
                            .tab_index(0)
                            .when(token.load(Ordering::Relaxed), |b| {
                                b.opacity(0.55).cursor_default()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.system.backups.cancel();
                                cx.notify();
                            })),
                    )
                })
                .child(actions),
        )
        .when_some(state.preview.as_ref(), |card, info| {
            card.child(preview_card(info))
        })
        .when_some(state.interrupted.as_ref(), |card, info| {
            card.child(
                line()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child("未完成的备份")
                            .child(note(format!(
                                "{} 个文件，{}。仅能清理，无法恢复。",
                                info.count,
                                size_label(info.bytes)
                            ))),
                    )
                    .child(
                        control("remove-incomplete-backup", Job::Remove.label(), false)
                            .tab_index(0)
                            .text_color(rgb(0xb42318))
                            .when(!idle, |d| d.opacity(0.55).cursor_default())
                            .when(idle, |d| {
                                d.on_click(
                                    cx.listener(|home, _, w, cx| home.confirm_delete_backup(w, cx)),
                                )
                            }),
                    ),
            )
        })
    }
}
