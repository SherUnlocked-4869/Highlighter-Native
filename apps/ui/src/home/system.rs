//! System and data actions are explicit. Never enumerate archives or
//! collect a report as part of opening or painting a page.
use platform_win::locale::tr;
use super::*;
use general::label;
use highlighter_host::settings::{self, data, diagnostics};
use std::path::PathBuf;
mod backups;
mod bridge;

#[derive(Default)]
pub(super) struct System {
    pub(super) scroll: gpui::ScrollHandle,
    root: Option<gpui::SharedString>,
    preview: Option<gpui::SharedString>,
    pending: bool,
    backups: backups::Backups,
    bridge: Option<bridge::Form>,
}
impl System {
    pub(super) fn allow_close(&mut self) -> bool {
        self.backups.allow_close()
    }

    pub(super) fn busy(&self) -> bool {
        self.pending || self.backups.busy()
    }

    fn show(&mut self) {
        self.root = settings::data_root()
            .ok()
            .map(|path| path.display().to_string().into());
    }
}
impl Home {
    fn choose_root(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        self.system.pending = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("选择空的软件数据目录").into()),
        });
        cx.spawn_in(w, async move |home, cx| {
            let path = picker
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut p| p.pop());
            let _ = home.update_in(cx, |this, w, cx| {
                this.system.pending = false;
                if let Some(path) = path {
                    match data::destination(&path) {
                        Err(reason) => this.message = Some(reason),
                        Ok(()) => this.confirm_restart(Some(path), w, cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn confirm_restart(&mut self, path: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let answer = if let Some(dest) = path.as_ref() {
            w.prompt(
                gpui::PromptLevel::Warning,
                tr("更改软件数据目录并重启？"),
                Some(&platform_win::tr_format!(
                    "将剪贴板、截图历史、已保存的对话和日志复制到 {}。原目录会保留。重启将关闭贴图和编辑窗口，请先保存工作。",
                    "Copy clipboard and capture history, saved conversations and logs to {}. The original folder will be kept. Save your work before restarting. Pinned images and editors will close.",
                    "將剪貼簿、截圖歷史、已儲存的對話和記錄檔複製到 {}。原目錄會保留。重新啟動將關閉貼圖和編輯視窗，請先儲存工作。",
                    dest.display()
                )),
                &[tr("更改并重启"), tr("取消")],
                cx,
            )
        } else {
            w.prompt(
                gpui::PromptLevel::Warning,
                tr("确定恢复默认设置？"),
                Some(tr("将清除快捷键、模型与 API 密钥、自定义功能和个人偏好。数据目录及历史文件保留。重启将关闭贴图和编辑窗口，请先保存工作。")),
                &[tr("恢复并重启"), tr("取消")],
                cx,
            )
        };
        self.system.pending = true;
        cx.spawn_in(w, async move |home, cx| {
            let yes = matches!(answer.await, Ok(0));
            let _ = home.update_in(cx, |this, _, cx| {
                this.system.pending = false;
                if yes {
                    match data::request_restart(path.as_deref()) {
                        Ok(()) => {
                            this.system.pending = true;
                            this.message = Some("正在处理，请等待应用重启。");
                        }
                        Err(e) => this.message = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn clear_shots(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending {
            return;
        }
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("确定清空截图历史并删除对应图片文件？"),
            Some(tr("同时删除历史中的缩略图、标签和图中文字索引。手动保存的文件会保留。")),
            &[tr("清除"), tr("取消")],
            cx,
        );
        self.system.pending = true;
        cx.spawn(async move |home, cx| {
            let result = if matches!(answer.await, Ok(0)) && home.upgrade().is_some() {
                cx.background_spawn(async move {
                    Some(match gallery::list() {
                        Err(reason) => reason,
                        Ok(items) if items.is_empty() => "没有可清除的截图历史",
                        Ok(items) => {
                            let failed = items.into_iter().filter(|item| !item.remove()).count();
                            if failed == 0 {
                                "已清除截图历史"
                            } else {
                                "部分历史未能删除，请检查文件占用或权限"
                            }
                        }
                    })
                })
                .await
            } else {
                None
            };
            let _ = home.update(cx, |this, cx| {
                this.system.pending = false;
                this.message = result;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn diagnostics(&mut self, export: bool, w: &Window, cx: &mut Context<Self>) {
        let Some(owner) = handle(w).map(|h| h as isize) else {
            return;
        };
        if self.system.pending {
            return;
        }
        let shown = self
            .system
            .preview
            .as_ref()
            .map(|text| text.to_string())
            .unwrap_or_default();
        self.system.pending = true;
        self.message = None;
        cx.spawn(async move |home, cx| {
            let result = cx
                .background_spawn(async move {
                    if export {
                        diagnostics::export(owner, &shown).map(|saved| (None, saved))
                    } else {
                        Ok((Some(diagnostics::preview()), false))
                    }
                })
                .await;
            let _ = home.update(cx, |this, cx| {
                this.system.pending = false;
                this.message = match result {
                    Err(e) => Some(e),
                    Ok((Some(text), _)) => {
                        this.system.preview = Some(text.into());
                        None
                    }
                    Ok((None, true)) => Some("诊断包已保存"),
                    _ => None,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn system_page(&self, container: Div, cx: &Context<Self>) -> Div {
        let idle = !self.system.pending;
        let button = |id: &'static str, text: &'static str, primary| {
            control(id, text, primary)
                .tab_index(0)
                .when(!idle, |b| b.opacity(0.55).cursor_default())
        };
        container
            .child(note("软件数据目录、本地备份与恢复、翻译服务、诊断和重置。"))
            .child(title("软件数据"))
            .child(
                self.spot("软件数据目录", row())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr("软件数据目录"))
                            .child(note("保存剪贴板历史、截图历史、划词对话和运行日志。"))
                            .child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(12.))
                                    .truncate()
                                    .child(self.system.root.clone().unwrap_or_else(|| tr("软件数据目录不可用").into())),
                            ),
                    )
                    .child(button("open-root", "打开", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            if this.system.pending {
                                return;
                            }
                            this.message = settings::open_root().err();
                            cx.notify();
                        },
                    )))
                    .child(
                        button("change-root", "更改", false)
                            .on_click(cx.listener(|this, _, w, cx| this.choose_root(w, cx))),
                    ),
            )
            .child(title("本地备份与恢复"))
            .child(self.backup_card(cx))
            .child(title("翻译服务（Index-Translate 代理）"))
            .child(self.bridge_card(cx))
            .child(title("本地诊断"))
            .child(
                self.spot("预览诊断信息", row())
                    .child(label(
                        "预览诊断信息",
                        "仅展示版本、系统、显示器、组件和日志文件大小，不上传任何数据。",
                    ))
                    .child(
                        button("preview-diagnostics", "预览", false)
                            .on_click(cx.listener(|this, _, w, cx| this.diagnostics(false, w, cx))),
                    ),
            )
            .when_some(self.system.preview.clone(), |d, report| {
                d.child(
                    div()
                        .p(px(12.))
                        .bg(rgb(0xffffff))
                        .rounded(general::radius())
                        .border_1()
                        .border_color(rgb(0xd7e1ec))
                        .font_family("Cascadia Mono")
                        .text_size(px(12.))
                        .child(report),
                )
            })
            .child(
                self.spot("导出诊断包", row())
                    .child(label(
                        "导出诊断包",
                        "不包含配置、凭据、划词内容、截图、识别结果或历史记录。",
                    ))
                    .child(
                        button("export-diagnostics", "导出 ZIP", true)
                            .on_click(cx.listener(|this, _, w, cx| this.diagnostics(true, w, cx))),
                    ),
            )
            .child(title("危险操作"))
            .child(
                self.spot("清除截图历史", row())
                    .child(label(
                        "清除截图历史",
                        "同时删除截图历史目录中的对应图片文件。",
                    ))
                    .child(
                        button("clear-shots", "清除", false)
                            .text_color(rgb(0xb42318))
                            .on_click(cx.listener(|this, _, w, cx| this.clear_shots(w, cx))),
                    ),
            )
            .child(
                self.spot("恢复默认设置", row())
                    .child(label("恢复默认设置", "将应用设置恢复为默认值。"))
                    .child(
                        button("reset-settings", "恢复默认设置", false)
                            .text_color(rgb(0xb42318))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.confirm_restart(None, w, cx)),
                            ),
                    ),
            )
    }
}
