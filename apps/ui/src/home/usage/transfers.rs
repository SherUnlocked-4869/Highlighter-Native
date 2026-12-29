//! File pickers stay on the window thread. Build the export before opening
//! the save dialog to preserve the report date range and price version.
use super::*;

fn dialog_path(
    w: &mut Window,
    open: bool,
    title: &str,
    ext: &str,
    suggested: &str,
) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let owner = handle(w).unwrap_or(std::ptr::null_mut());
    let mut path = vec![0u16; 32768];
    let suggested = platform_win::wide(suggested);
    let count = suggested.len().min(path.len());
    path[..count].copy_from_slice(&suggested[..count]);
    let title = platform_win::wide(title);
    let filter = platform_win::wide(&format!("{}\0*.{ext}\0\0", title_to_filter(ext)));
    let ext = platform_win::wide(ext);
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | if open {
                OFN_FILEMUSTEXIST
            } else {
                OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT
            },
        ..Default::default()
    };
    let result = unsafe {
        if open {
            GetOpenFileNameW(&mut dialog)
        } else {
            GetSaveFileNameW(&mut dialog)
        }
    };
    if result == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(u("无法打开文件对话框"))
        };
    }
    let n = path
        .iter()
        .position(|&v| v == 0)
        .ok_or_else(|| u("无效的文件名"))?;
    Ok(Some(std::path::PathBuf::from(
        std::ffi::OsString::from_wide(&path[..n]),
    )))
}
fn title_to_filter(ext: &str) -> String {
    match ext {
        "json" => u("config.usage.dashboard.export-json-filter"),
        "csv" => u("config.usage.dashboard.export-csv-filter"),
        _ => ext.to_owned(),
    }
}

impl Usage {
    pub(super) fn transfer_status(&self, cx: &Context<Self>) -> Option<Div> {
        let caption = match self.jobs.active()? {
            Operation::Prices | Operation::Clear => return None,
            Operation::Preview => "config.usage.dashboard.previewing",
            Operation::Export | Operation::WriteExport => "config.usage.dashboard.exporting",
            Operation::Import => "config.usage.dashboard.importing",
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.5))
            .text_color(muted())
            .child(u(caption));
        if self.jobs.active() == Some(Operation::Preview) {
            row = row.child(
                button("usage-cancel-preview", tr("取消").to_owned(), false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_import(cx))),
            );
        }
        Some(row)
    }

    pub(in crate::home::usage) fn can_transfer(&self) -> bool {
        self.visible && self.has_report() && self.pending_filter.is_none() && !self.jobs.busy()
    }

    pub(super) fn export_report(&mut self, w: &mut Window, cx: &mut Context<Self>, json: bool) {
        if !self.can_transfer() {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let Ok(spec) = self.make_spec() else {
            self.message = Some(u(RANGE_INVALID));
            cx.notify();
            return;
        };
        let Some(ticket) = self.jobs.begin(Operation::Export) else {
            return;
        };
        self.message = None;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move { jobs::prepare_export(&store, &spec, json) })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this.jobs.current(ticket) {
                    return;
                }
                let export = match result {
                    Ok(report) => report,
                    Err(error) => {
                        this.jobs.finish(ticket);
                        this.message = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let ext = if json { "json" } else { "csv" };
                let title = u("config.usage.dashboard.export-title");
                match dialog_path(w, false, &title, ext, &export.name) {
                    Ok(Some(path)) => this.write_export(ticket, export, path, cx),
                    other => {
                        this.jobs.finish(ticket);
                        this.message = other.err();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn write_export(
        &mut self,
        ticket: u64,
        export: jobs::Export,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !self.jobs.confirm_export(ticket) {
            return;
        }
        let write = cx.background_spawn(async move {
            std::fs::write(&path, export.text.as_bytes()).map(|()| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(export.name);
                (name, export.rows)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            let _ = this.update(cx, |this, cx| {
                if !this.jobs.finish(ticket) {
                    return;
                }
                this.message = Some(match result {
                    Ok((file, rows)) => uf(
                        "config.usage.dashboard.export-done",
                        &[("file", file), ("rows", rows.to_string())],
                    ),
                    Err(_) => u("无法保存导出文件，请检查目标目录权限。"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_transfer() {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let title = u("config.usage.dashboard.import-title");
        let path = match dialog_path(w, true, &title, "json", "") {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(ticket) = self.jobs.begin(Operation::Preview) else {
            return;
        };
        self.import_preview = None;
        self.import_text = None;
        self.import_error = None;
        self.message = None;
        let read = cx.background_spawn(async move { jobs::preview_file(&store, &path) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if !this.jobs.finish(ticket) {
                    return;
                }
                match result {
                    Ok((text, preview)) => {
                        this.import_text = Some(text);
                        this.import_preview = Some(preview);
                    }
                    Err(error) => {
                        let message = if error.starts_with("config.usage.") {
                            u(&error)
                        } else {
                            error
                        };
                        this.message = Some(message.clone());
                        this.import_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn confirm_import(&mut self, cx: &mut Context<Self>) {
        if self.jobs.busy() || !self.import_preview.as_ref().is_some_and(|p| p.mergeable) {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(text) = self.import_text.take() else {
            return;
        };
        let Some(ticket) = self.jobs.begin(Operation::Import) else {
            return;
        };
        self.import_error = None;
        let commit = cx.background_spawn(async move {
            let result = husage::exchange::commit_import(&store, &text, Self::now());
            (result, text)
        });
        cx.spawn(async move |this, cx| {
            let (result, text) = commit.await;
            let _ = this.update(cx, |this, cx| {
                if !this.jobs.finish(ticket) {
                    return;
                }
                match result {
                    Ok(result) => {
                        this.message = Some(if result.imported {
                            uf(
                                "config.usage.dashboard.import-done",
                                &[("rows", result.total_rows.to_string())],
                            )
                        } else if result.duplicate {
                            u("config.usage.dashboard.import-duplicate")
                        } else {
                            u("config.usage.dashboard.import-overlap")
                        });
                        this.import_preview = None;
                        this.queries.invalidate_cache();
                        this.reload_queries(cx);
                    }
                    Err(error) => {
                        this.import_text = Some(text);
                        let message = error.message();
                        this.import_error = Some(message.clone());
                        this.message = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_import(&mut self, cx: &mut Context<Self>) {
        if self.jobs.active() == Some(Operation::Preview) {
            self.jobs.invalidate();
        }
        if self.jobs.busy() {
            return;
        }
        self.import_text = None;
        self.import_preview = None;
        self.import_error = None;
        cx.notify();
    }
}
