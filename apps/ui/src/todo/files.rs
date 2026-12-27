//! The picker owns a single cancellable read. Dropping the foreground task
//! also drops its reply, even if a background disk operation finishes later.
use super::*;
use model::import_file::{self, Preview};
use platform_win::locale::tr;

fn flag_existing(preview: &mut Preview, board: &Board) {
    let existing: HashSet<_> = board
        .tasks
        .iter()
        .filter(|t| t.trash.is_none())
        .map(|t| t.title.trim())
        .collect();
    for row in &mut preview.rows {
        if existing.contains(row.task.title.trim()) {
            if !row.warning.is_empty() {
                row.warning.push_str(" · ");
            }
            row.warning.push_str(tr("已有同名任务"));
        }
    }
}

impl Page {
    pub(super) fn choose_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal() || self.saving {
            return;
        }
        self.menu = None;
        if !self.loaded {
            return self.fail("待办尚未读取完成，请稍后重试", cx);
        }
        self.error = None;
        self.opening.file_error = None;
        w.focus(&self.focus, cx);
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择 Markdown 或 CSV 文件").into()),
        });
        self.file_import = Some(cx.spawn_in(w, async move |owner, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let path = paths.remove(0);
                    // Another window may have changed the board while the
                    // native picker was open. Compare against the latest load.
                    let Ok(board) = owner.read_with(cx, |this, _| this.board.clone()) else {
                        return;
                    };
                    cx.background_spawn(async move {
                        let mut preview = import_file::read(&path)?;
                        flag_existing(&mut preview, &board);
                        Ok(Some(preview))
                    })
                    .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("无法打开文件选择窗口".to_owned()),
            };
            let _ = owner.update_in(cx, |this, w, cx| {
                this.file_import = None;
                if this.modal() || this.saving {
                    return;
                }
                match result {
                    Ok(Some(preview)) => this.open_file_import(preview, w, cx),
                    Ok(None) => this.show_request(w, cx),
                    Err(message) => {
                        this.opening.file_error = Some(message);
                        this.show_request(w, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn cancel_file_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.file_import = None;
        self.show_request(w, cx);
        cx.notify();
    }
}
