//! Passwords stay in the home process. Archive restore passes a temporary
//! account-sealed ticket and the approved digest over the private host pipe.
use super::*;
use highlighter_host::settings::data::backup::legacy::{self, LegacyPreview, SourceKind};
use highlighter_host::settings::data::backup::{self, Inspection, Interrupted, Module, Preview};
use highlighter_host::todo::BackupScope;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;

pub(super) struct Backups {
    modules: [bool; Module::ALL.len()],
    target: Option<PathBuf>,
    source: Option<PathBuf>,
    external: Option<PathBuf>,
    password: Option<Entity<input::TextInput>>,
    visible: bool,
    preview: Option<Preview>,
    legacy: Option<LegacyPreview>,
    interrupted: Option<Interrupted>,
    busy: Option<&'static str>,
    cancel: Option<Arc<AtomicBool>>,
    closing: bool,
}
impl Default for Backups {
    fn default() -> Self {
        Self {
            modules: Module::ALL.map(|m| !matches!(m, Module::Conversations | Module::Todo)),
            target: None,
            source: None,
            external: None,
            password: None,
            visible: false,
            preview: None,
            legacy: None,
            interrupted: None,
            busy: None,
            cancel: None,
            closing: false,
        }
    }
}

#[test]
fn only_conversations_and_tasks_require_opt_in() {
    let state = Backups::default();
    for (module, selected) in Module::ALL.into_iter().zip(state.modules) {
        assert_eq!(selected, matches!(module, Module::Captures | Module::Clipboard | Module::Settings | Module::Usage));
    }
}

impl Backups {
    pub(super) fn busy(&self) -> bool {
        self.cancel.is_some() || self.closing
    }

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
    Export,
    Import,
}
impl Location {
    fn label(self) -> &'static str {
        match self {
            Self::Target => "备份目标目录",
            Self::Source => "备份来源目录",
            Self::External => "外部截图历史目录",
            Self::Restore => "选择空文件夹作为新的软件数据目录",
            Self::Export => "选择单文件备份的保存目录",
            Self::Import => "选择 Native 单文件备份（.hnbackup）或原版备份 ZIP",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Create,
    Inspect,
    Restore,
    Remove,
    Export,
    Import,
}
impl Job {
    fn label(self) -> &'static str {
        match self {
            Self::Create => "创建目录备份",
            Self::Inspect => "预览备份",
            Self::Restore => "恢复备份",
            Self::Remove => "删除未完成备份",
            Self::Export => "导出单文件",
            Self::Import => "导入单文件",
        }
    }
}

fn legacy_preview_card(info: &LegacyPreview) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(12.))
        .border_t_1()
        .border_color(rgb(0xe0e6ee))
        .bg(rgb(0xf7f9fc))
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(tr("原版备份预览（ZIP）")))
        .child(note(platform_win::tr_format!(
            "{} · 共 {} 项：支持 {} 张截图（{}），冲突 {}，跳过 {}",
            "{} · {} entries: {} screenshots supported ({}), {} conflicts, {} skipped",
            "{} · 共 {} 項：支援 {} 張截圖（{}），衝突 {}，略過 {}",
            info.path.display(),
            info.entries,
            info.supported,
            size_label(info.supported_bytes),
            info.conflicts,
            info.skipped
        )));
    if info.encrypted {
        card = card.child(note(tr("包含加密条目，需要原版密码的条目已跳过。")));
    }
    let separator = platform_win::locale::pick("、", ", ", "、");
    if !info.supported_names.is_empty() {
        card = card.child(note(format!("{}：{}", tr("将导入"), info.supported_names.join(separator))));
    }
    if !info.conflict_names.is_empty() {
        card = card.child(note(format!("{}：{}", tr("冲突跳过"), info.conflict_names.join(separator))).text_color(rgb(0xc17e21)));
    }
    for (reason, count) in &info.reasons {
        card = card.child(note(format!("{}：{} × {count}", tr("跳过原因"), tr(reason))));
    }
    if !info.skipped_names.is_empty() {
        card = card.child(note(format!("{}：{}", tr("跳过示例"), info.skipped_names.join(separator))));
    }
    if info.supported == 0 {
        card = card.child(note(if info.conflicts > 0 {
            tr("支持的截图已全部存在（冲突），不会重复导入。")
        } else {
            tr("没有可导入的截图。")
        }));
    }
    card
}

fn task_counts(scope: BackupScope) -> String {
    platform_win::tr_format!(
        "任务 {} 项（含已完成） · 回收站 {} 项 · 清单 {} 个 · 模板 {} 个 · 筛选 {} 个",
        "{} tasks incl. completed · {} in trash · {} lists · {} templates · {} filters",
        "任務 {} 項（含已完成） · 資源回收筒 {} 項 · 清單 {} 個 · 範本 {} 個 · 篩選 {} 個",
        scope.tasks, scope.trash, scope.lists, scope.templates, scope.filters
    )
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
                .child(tr(if info.is_archive() {
                    "单文件备份预览"
                } else {
                    "备份预览"
                })),
        )
        .child(note(platform_win::tr_format!(
            "Native {}   ·   格式 {}   ·   {} 个文件   ·   {}",
            "Native {}   ·   Format {}   ·   {} files   ·   {}",
            "Native {}   ·   格式 {}   ·   {} 個檔案   ·   {}",
            info.version,
            info.format,
            count + 1,
            size_label(info.total)
        )))
        .child(note(format!(
            "{} SHA-256   {}…",
            tr("清单"),
            &info.checksum[..16]
        )));
    for summary in &info.modules {
        let unit = if summary.module == Module::Settings {
            "项偏好"
        } else {
            "个文件"
        };
        let value = if summary.count == 0 {
            tr("无记录，恢复时保留当前数据").into()
        } else {
            format!(
                "{} {}   ·   {}",
                summary.count,
                tr(unit),
                size_label(summary.bytes)
            )
        };
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(tr(summary.module.label()))
                .child(note(value)),
        );
    }
    if info.external && info.has(Module::Captures) {
        card = card.child(note(
            "包含外部截图历史。恢复后从新数据目录读取，原外部目录保留。",
        ));
    }
    if info.has(Module::Usage) {
        card = card.child(note(tr(
            "用量统计仅包含账本与导入快照，不包含原始 CLI 会话日志。",
        )));
    }
    if let Some(scope) = info.todo {
        card = card.child(note(task_counts(scope)));
        card = card.child(note(platform_win::locale::pick(
            "待办清单含任务原文、回收站、模板和已保存的筛选。只保存引用地址，不复制引用的文件。",
            "Tasks include source text, trash, templates and saved filters. References store locations only. Linked files are excluded.",
            "待辦清單含任務原文、資源回收筒、範本與已儲存的篩選。只儲存參照位址，不複製參照的檔案。",
        )));
    }
    if !info.is_archive() && info.has(Module::Captures) {
        card =
            card.child(note("截图、标签和识别文字未加密，请妥善保管。").text_color(rgb(0xb42318)));
    }
    if !info.needs_folder() && !info.has(Module::Settings) {
        card = card.child(note("没有可恢复的数据。"));
    }
    card
}

impl Home {
    pub(in crate::home) fn archive_page(
        &mut self,
        active: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.system.backups;
        if !active {
            state.password = None;
            state.visible = false;
            if state.preview.as_ref().is_some_and(Preview::is_archive) {
                state.preview = None;
                state.source = None;
            }
        } else if state.password.is_none() {
            let field = input::field(cx, w, "备份密码", "可选密码", 0, String::new());
            field.update(cx, |f, _| {
                f.compact = true;
                f.set_password(true);
            });
            state.password = Some(field);
        }
    }

    pub(in crate::home) fn archive_field(&self) -> Option<&Entity<input::TextInput>> {
        self.system.backups.password.as_ref()
    }

    fn backup_picker(&mut self, which: Location, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let archive = matches!(which, Location::Export | Location::Import);
        if which == Location::Export && !self.system.backups.modules.contains(&true) {
            self.message = Some("请至少选择一个备份模块。");
            cx.notify();
            return;
        }
        if archive && let Some(field) = self.archive_field() {
            let value = field.read(cx);
            if value.composing() || value.query().encode_utf16().count() > 256 {
                self.message = Some(if value.composing() {
                    "请先完成密码输入。"
                } else {
                    "备份密码最多 256 个 UTF-16 单元。"
                });
                cx.notify();
                return;
            }
        }
        self.system.pending = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: which == Location::Import,
            directories: which != Location::Import,
            multiple: false,
            prompt: Some(tr(which.label()).into()),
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
                if archive && (path.is_none() || this.page != 8) {
                    this.system.backups.password = None;
                    this.system.backups.visible = false;
                    this.archive_page(this.page == 8, w, cx);
                } else if let Some(path) = path {
                    this.message = None;
                    let state = &mut this.system.backups;
                    match which {
                        Location::Target => state.target = Some(path),
                        Location::Export => this.start_backup(Job::Export, Some(path), w, cx),
                        Location::Import => {
                            let kind = legacy::classify(&path);
                            state.source = Some(path.clone());
                            state.preview = None;
                            state.legacy = None;
                            state.interrupted = None;
                            match kind {
                                SourceKind::LegacyZip => this.start_legacy_preview(path, w, cx),
                                SourceKind::NativeArchive => this.backup_action(Job::Import, w, cx),
                                _ => {
                                    state.source = None;
                                    this.message = Some("请选择 Native 单文件备份（.hnbackup）或原版备份 ZIP。".into());
                                }
                            }
                        }
                        Location::Source => {
                            state.source = Some(path);
                            state.preview = None;
                            state.legacy = None;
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
        self.start_backup(job, None, w, cx)
    }

    fn backup_guard(&mut self, cx: &mut Context<Self>) -> Option<OwnedHandle> {
        match data::try_operation() {
            Ok(guard) => Some(guard),
            Err(reason) => {
                self.message = Some(reason);
                cx.notify();
                None
            }
        }
    }

    fn start_legacy_preview(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let Some(guard) = self.backup_guard(cx) else { return };
        self.system.pending = true;
        self.message = None;
        let state = &mut self.system.backups;
        state.busy = Some("正在解析原版备份…");
        state.cancel = None;
        state.preview = None;
        state.interrupted = None;
        cx.spawn_in(w, async move |home, cx| {
            let result = cx.background_spawn(async move {
                let _guard = guard;
                legacy::preview(&path)
            }).await;
            let _ = home.update_in(cx, |this, _, cx| {
                this.system.pending = false;
                let state = &mut this.system.backups;
                state.busy = None;
                match result {
                    Ok(preview) => {
                        state.legacy = Some(preview);
                        this.message = Some("原版备份已解析，请核对预览后导入。".into());
                    }
                    Err(error) => {
                        state.legacy = None;
                        state.source = None;
                        this.message = Some(error.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_legacy_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let Some(preview) = self.system.backups.legacy.clone() else { return; };
        if preview.supported == 0 {
            self.message = Some(
                if preview.conflicts > 0 { "支持的截图已全部存在（冲突），不会重复导入。" } else { "原版备份中没有可导入的截图。" }.into(),
            );
            cx.notify();
            return;
        }
        let detail = platform_win::tr_format!(
            "将导入 {} 张截图（{}），跳过 {} 个冲突和 {} 个不支持项目。只读读取原版备份，不修改原版数据；失败会回退本次新建文件。",
            "{} screenshots ({}) will be imported; {} conflicts and {} unsupported items will be skipped. The original backup is read-only and is not modified; new files are rolled back on failure.",
            "將匯入 {} 張截圖（{}），略過 {} 個衝突和 {} 個不支援項目。唯讀讀取原版備份，不修改原版資料；失敗會還原本次新建檔案。",
            preview.supported,
            size_label(preview.supported_bytes),
            preview.conflicts,
            preview.skipped
        );
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("导入原版备份中的截图？"),
            Some(&detail),
            &[tr("导入截图"), tr("取消")],
            cx,
        );
        self.system.pending = true;
        self.message = None;
        cx.spawn_in(w, async move |home, cx| {
            let confirmed = matches!(answer.await, Ok(0));
            let _ = home.update_in(cx, |this, w, cx| {
                if !confirmed {
                    this.system.pending = false;
                    cx.notify();
                    return;
                }
                let Some(guard) = this.backup_guard(cx) else {
                    this.system.pending = false;
                    return;
                };
                let state = &mut this.system.backups;
                let Some(path) = state.source.clone() else {
                    this.system.pending = false;
                    cx.notify();
                    return;
                };
                state.busy = Some("正在导入原版截图…");
                let cancel = Arc::new(AtomicBool::new(false));
                state.cancel = Some(cancel.clone());
                cx.spawn_in(w, async move |home, cx| {
                    let result = cx.background_spawn(async move {
                        let _guard = guard;
                        legacy::import(&path, &cancel)
                    }).await;
                    let _ = home.update_in(cx, |this, w, cx| {
                        if this.system.backups.closing {
                            w.remove_window();
                            return;
                        }
                        this.system.pending = false;
                        let state = &mut this.system.backups;
                        state.busy = None;
                        state.cancel = None;
                        match result {
                            Ok(summary) => {
                                let _ = summary;
                                state.legacy = None;
                                this.message = Some("已导入原版截图，冲突和不支持项目已跳过。");
                            }
                            Err(error) => {
                                this.message = Some(error.into());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_backup(
        &mut self,
        job: Job,
        export_folder: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.system.pending {
            return;
        }
        let Some(guard) = self.backup_guard(cx) else { return };
        let state = &mut self.system.backups;
        let create = matches!(job, Job::Create | Job::Export);
        if matches!(job, Job::Create | Job::Inspect | Job::Import) {
            state.legacy = None;
        }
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
        let folder = if job == Job::Export {
            export_folder
        } else if create {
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
        let existing = if create { None } else { state.preview.take() };
        let archive = matches!(job, Job::Export | Job::Import)
            || existing.as_ref().is_some_and(Preview::is_archive);
        let mut password = Zeroizing::new(String::new());
        if matches!(job, Job::Export | Job::Import) {
            let Some(field) = state.password.take() else {
                return;
            };
            password.push_str(field.read(cx).query());
            state.visible = false;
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
        self.archive_page(true, w, cx);
        self.system.pending = true;
        self.message = None;
        cx.spawn_in(w, async move |home, cx| {
            let result = cx
                .background_spawn(async move {
                    let _guard = guard;
                    if let Some(info) = remove {
                        info.remove(&cancel).map(|_| None)
                    } else if job == Job::Export {
                        backup::export_archive(
                            &folder,
                            modules,
                            external.as_deref(),
                            &password,
                            &cancel,
                        )
                        .map(|v| Some(Inspection::Complete(v)))
                    } else if job == Job::Import {
                        backup::inspect_archive(&folder, &password, &cancel).map(Some)
                    } else if create {
                        backup::create(&folder, modules, external.as_deref(), &cancel)
                            .map(|v| Some(Inspection::Complete(v)))
                    } else if let Some(info) = existing {
                        info.recheck(&cancel).map(Some)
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
                    Err(reason) => {
                        if archive && !create {
                            state.source = None;
                        }
                        this.message = Some(reason);
                    }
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
                        if preview.is_archive() && this.page != 8 {
                            state.source = None;
                            state.preview = None;
                            cx.notify();
                            return;
                        }
                        let changed = previous.is_some_and(|hash| hash != preview.checksum);
                        state.source = Some(preview.path.clone());
                        state.preview = Some(preview);
                        this.message = Some(if job == Job::Export {
                            "单文件备份已保存。"
                        } else if job == Job::Import {
                            "单文件校验完成，请核对预览后选择恢复备份。"
                        } else if create {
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
        let detail = platform_win::tr_format!(
            "{}\n共 {} 个文件，{}。此操作不可撤销，中止清理也不会恢复已删除的文件。",
            "{}\n{} files, {}. Deletion is permanent, even if you stop partway through.",
            "{}\n共 {} 個檔案，{}。刪除後無法復原，中止清理也不會還原已刪除的檔案。",
            info.path.display(),
            info.count,
            size_label(info.bytes)
        );
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("删除这个未完成的备份？"),
            Some(&detail),
            &[tr("取消"), tr("删除未完成备份")],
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
            .map(|s| tr(s.module.label()))
            .collect::<Vec<_>>()
            .join(platform_win::locale::pick("、", ", ", "、"));
        let mut detail = platform_win::tr_format!(
            "从 {} 恢复{}。",
            "Restore from {}. Selected data includes {}. ",
            "從 {} 還原{}。",
            info.path.display(),
            modules
        );
        if select {
            detail.push_str(tr(
                "请选择新的空目录。备份中的历史将替代对应记录，其他历史沿用当前数据。原目录保留。",
            ));
        }
        if info.has(Module::Captures) {
            detail.push_str(tr("截图历史将切换到新数据目录。"));
            if info.is_archive() {
                detail.push_str(tr("还原后的截图和识别文字为明文，请选择私有的本地目录。"));
            }
        }
        if info.has(Module::Settings) {
            detail.push_str(tr(
                "会覆盖快捷键、界面语言、自动划词等偏好。保留供应商、API 密钥及自启动设置。",
            ));
        }
        if info.has(Module::Usage) {
            detail.push_str(tr(
                "用量统计将恢复账本与导入快照，不包含原始会话日志，也不会与当前账本合并。",
            ));
        }
        if let Some(scope) = info.todo {
            detail.push_str(platform_win::locale::pick(
                "备份中的待办清单将整体替换当前待办，不会合并。原目录仍会保留。",
                "The backup will replace all current tasks without merging. The original folder will be preserved. ",
                "備份中的待辦清單將整體取代目前的待辦，不會合併。原目錄仍會保留。",
            ));
            detail.push('\n');
            detail.push_str(&task_counts(scope));
            detail.push('\n');
        }
        detail.push_str(tr("重启会关闭贴图和编辑窗口，请先保存工作。"));
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("确定恢复备份并重启？"),
            Some(&detail),
            &[
                if select {
                    tr("选择目录并恢复")
                } else {
                    tr("恢复备份并重启")
                },
                tr("取消"),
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
        self.message = Some(match submit_restart(|| backup::request_restore(info, dest)) {
            Ok(guard) => {
                self.system.restart_guard = Some(guard);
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
                    .aria_label(tr(module.label()))
                    .border_1().border_color(gpui::transparent_black()).rounded_md()
                    .focus_visible(|v| v.border_color(rgb(0x20344a)))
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
                    .child(tr(module.label()))
                    .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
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
                .child(tr("备份模块")).child(options)
                .child(note("勾选项用于创建目录备份和导出单文件。目录备份中的截图和识别文字未加密。设置不含供应商、API 密钥和自启动。用量统计仅含账本与导入快照，不含原始 CLI 会话日志。"))
                .child(note(platform_win::locale::pick(
                    "待办清单默认不勾选。勾选后会备份任务原文与回收站，不会复制引用的文件。",
                    "Tasks are optional. Selecting them includes source text and trash, but excludes linked files.",
                    "待辦清單預設不勾選。勾選後會備份任務原文與資源回收筒，不會複製參照的檔案。",
                )))
                .child(note(platform_win::locale::pick(
                    "备份不含录屏项目、成片和分轨。请在录屏页单独导出项目记录，并另存视频和音轨文件。",
                    "Backups exclude recording projects, videos and separate audio tracks. Export project records from Recordings and copy the media files separately.",
                    "備份不含錄製專案、影片與分軌。請在錄製頁單獨匯出專案記錄，並另存影片與音軌檔案。",
                ))));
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
                .unwrap_or_else(|| tr(hint).to_owned());
            card = card.child(
                self.spot(name, line())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr(
                                if which == Location::Source
                                    && state.legacy.is_some()
                                {
                                    "原版备份 ZIP"
                                } else if which == Location::Source
                                    && state.preview.as_ref().is_some_and(Preview::is_archive)
                                {
                                    "备份来源文件"
                                } else {
                                    name
                                },
                            ))
                            .child(note(value).truncate()),
                    )
                    .child(
                        control(("backup-folder", which as usize), "选择", false)
                            .tab_index(0)
                            .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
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
                                    .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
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
                                    d.tab_stop(false).opacity(0.55).cursor_default()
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
                    .when(disabled, |d| d.tab_stop(false).opacity(0.55).cursor_default())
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
                                b.tab_stop(false).opacity(0.55).cursor_default()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.system.backups.cancel();
                                cx.notify();
                            })),
                    )
                })
                .child(actions),
        )
        .when_some(state.password.as_ref(), |card, field| {
            let visible = state.visible;
            let toggle = control("archive-show", if visible { "隐藏" } else { "显示" }, false)
                .tab_index(0)
                .on_click(cx.listener(|home, _, _, cx| {
                    let state = &mut home.system.backups;
                    if let Some(field) = &state.password {
                        state.visible = !state.visible;
                        field.update(cx, |f, cx| {
                            f.reveal_password(state.visible);
                            cx.notify();
                        });
                        cx.notify();
                    }
                }));
            let mut actions = div().flex().flex_wrap().gap(px(8.));
            for (job, which) in [(Job::Export, Location::Export), (Job::Import, Location::Import)] {
                actions = actions.child(
                    self.spot(job.label(), div()).rounded_md().child(
                        control(("archive-job", job as usize), job.label(), job == Job::Export)
                            .tab_index(0)
                            .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
                            .when(idle, |d| d.on_click(cx.listener(move |home, _, w, cx| {
                                home.backup_picker(which, w, cx);
                            }))),
                    ),
                );
            }
            card.child(
                self.spot("单文件加密备份", line()).flex_col().items_start()
                    .child(tr("单文件加密备份"))
                    .child(note("单文件始终使用当前 Windows 账户加密。可再设密码，忘记后无法恢复。导入后先预览。导入文件时会区分 .hnbackup 与原版备份 ZIP（原版 .hlbackup.zip 暂不解密）。"))
                    .child(self.spot("备份密码", div()).w_full().flex().flex_wrap().gap(px(8.)).items_center()
                        .child(tr("备份密码"))
                        .child(div().flex_1().min_w(px(132.)).px_2().rounded_md()
                            .border_1().border_color(rgb(0xd7e1ec)).bg(rgb(0xffffff))
                            .child(field.clone()))
                        .child(toggle)
                        .child(actions)),
            )
        })
        .when_some(state.preview.as_ref(), |card, info| {
            card.child(preview_card(info))
        })
        .when_some(state.legacy.as_ref(), |card, info| {
            let enabled = idle && info.supported > 0;
            card.child(legacy_preview_card(info)).child(
                line().justify_end().child(
                    div().flex().items_center().gap(px(8.))
                        .child(
                            control("legacy-import", "导入截图", true)
                                .tab_index(0)
                                .when(!enabled, |d| d.tab_stop(false).opacity(0.55).cursor_default())
                                .when(enabled, |d| d.on_click(cx.listener(|this, _, w, cx| this.confirm_legacy_import(w, cx)))),
                        )
                        .child(
                            control("legacy-cancel", "取消", false)
                                .tab_index(0)
                                .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
                                .when(idle, |d| d.on_click(cx.listener(|this, _, _, cx| {
                                    this.system.backups.legacy = None;
                                    this.system.backups.source = None;
                                    this.message = None;
                                    cx.notify();
                                }))),
                        ),
                ),
            )
        })
        .when_some(state.interrupted.as_ref(), |card, info| {
            card.child(
                line()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(tr("未完成的备份"))
                            .child(note(platform_win::tr_format!(
                                "{} 个文件，{}。仅能清理，无法恢复。",
                                "{} files, {}. Can be removed but cannot be restored.",
                                "{} 個檔案，{}。僅能清理，無法還原。",
                                info.count,
                                size_label(info.bytes)
                            ))),
                    )
                    .child(
                        control("remove-incomplete-backup", Job::Remove.label(), false)
                            .tab_index(0)
                            .text_color(rgb(0xb42318))
                            .when(!idle, |d| d.tab_stop(false).opacity(0.55).cursor_default())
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
