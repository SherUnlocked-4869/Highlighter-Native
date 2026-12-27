//! An analysis has no write access. Only the current, uncancelled request
//! can install drafts, and the user must then submit the reviewed rows.
#[cfg(all(test, todo_view_tests))]
use super::super::fixture::analysis as service;
use super::*;
#[cfg(not(all(test, todo_view_tests)))]
use highlighter_host::ai::todo as service;
use highlighter_host::ai::todo::Extraction;
use review::Review;
use std::sync::atomic::{AtomicBool, Ordering};

struct Request(Arc<AtomicBool>);

impl Drop for Request {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Analysis {
    pub target: Option<Result<service::Destination, String>>,
    pub review: Option<Review>,
    pub replacing: bool,
    source: bool,
    request: Option<Request>,
}

impl Analysis {
    pub fn new(cx: &mut Context<Import>) -> Self {
        let mut this = Self::default();
        this.read_target(cx);
        this
    }

    fn read_target(&mut self, cx: &mut Context<Import>) {
        self.target = None;
        cx.spawn(async move |owner, cx| {
            let result = cx.background_spawn(async { service::destination() }).await;
            let _ = owner.update(cx, |this, cx| {
                this.analysis.target = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn running(&self) -> bool {
        self.request.is_some()
    }
    pub fn cancel(&mut self) -> bool {
        self.request.take().is_some()
    }
    pub fn at_source(&self) -> bool {
        self.source
    }
    pub fn active(&self) -> Option<&Review> {
        if self.source {
            None
        } else {
            self.review.as_ref()
        }
    }
    pub fn active_mut(&mut self) -> Option<&mut Review> {
        if self.source {
            None
        } else {
            self.review.as_mut()
        }
    }
}

impl Import {
    pub(super) fn stop_analysis(&mut self, cx: &mut Context<Self>) {
        self.analysis.cancel();
        self.analysis.replacing = false;
        self.error = None;
        cx.notify();
    }

    pub(super) fn show_source(&mut self, source: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.analysis.running()
            || self.editing(cx)
            || self.analysis.review.is_none()
        {
            return;
        }
        if let Some(review) = self.analysis.active_mut() {
            review.flush(cx);
        }
        self.list_picker.close();
        self.analysis.replacing = false;
        self.analysis.source = source;
        self.error = None;
        self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.focus(w, cx);
    }

    /// Refreshing a missing assignment only updates the displayed destination.
    /// Reading settings must never implicitly send text, even after a retry.
    pub(super) fn reload_model(&mut self, cx: &mut Context<Self>) {
        if !self.busy && !self.suspended && matches!(self.analysis.target, Some(Err(_))) {
            self.error = None;
            self.analysis.read_target(cx);
            cx.notify();
        }
    }

    pub(super) fn start_analysis(&mut self, replace: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.suspended
            || self.analysis.running()
            || self.analysis.active().is_some()
        {
            return;
        }
        if self.editing(cx) {
            return self.failed("请先完成文字输入，再分析勾选的内容。".into(), cx);
        }
        if self.draft.sync(self.editor.read(cx).query()) {
            self.changed(cx);
            return self.failed("文字已更新，请核对勾选行后再分析。".into(), cx);
        }
        let Some(Ok(target)) = self.analysis.target.as_ref() else {
            return;
        };
        let target = target.clone();
        // Always honor row exclusions, even in the single-task mode. Never
        // submit the clipboard, an image, the source path, or the user's board.
        let text = match self.draft.confirmed(ImportMode::One) {
            Ok(value) => value,
            Err(msg) => return self.failed(msg, cx),
        };
        if self.analysis.review.is_some() && !(replace && self.analysis.replacing) {
            self.analysis.replacing = true;
            self.error = None;
            cx.notify();
            return;
        }
        self.analysis.replacing = false;
        self.list_picker.close();
        self.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.analysis.request = Some(Request(cancel.clone()));
        let version = self.version;
        cx.spawn_in(w, async move |owner, cx| {
            let signal = cancel.clone();
            let result = cx
                .background_spawn(async move { service::analyze(&text, &target, &signal) })
                .await;
            #[cfg(all(test, todo_view_tests))]
            service::hold_reply().await;
            let _ = owner.update_in(cx, |this, w, cx| {
                if !this
                    .analysis
                    .request
                    .as_ref()
                    .is_some_and(|job| Arc::ptr_eq(&job.0, &cancel))
                {
                    return;
                }
                this.analysis.request = None;
                if this.version != version
                    || this.editor.read(cx).query() != this.draft.raw()
                    || this.editor.read(cx).composing()
                {
                    return this.failed("内容已更改，已停止分析。".into(), cx);
                }
                match result {
                    // Empty reanalysis is not permission to replace the user's
                    // edited drafts with locally inferred suggestions.
                    Ok(batch) if batch.local && this.analysis.review.is_some() => {
                        this.failed("AI 本次未提取到待办，已保留原草稿。".into(), cx)
                    }
                    Ok(Extraction { rows, local, times }) => {
                        this.install_review(rows, w, cx);
                        if let Some(review) = this.analysis.active_mut() {
                            review.local_suggestions = local;
                            review.times = Some(times);
                            review.sent_rows = (0..this.draft.len())
                                .filter(|&n| this.draft.row(n).is_some_and(|(_, keep, _)| keep))
                                .collect();
                        }
                    }
                    Err(message) => {
                        this.analysis.read_target(cx);
                        this.failed(message, cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn manual_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.editing(cx)
            || self.analysis.running()
            || self.analysis.review.is_some()
        {
            return;
        }
        if self.draft.sync(self.editor.read(cx).query()) {
            self.changed(cx);
            return;
        }
        let mut board = Board::default();
        if self.draft.selected() > 0 {
            let text = match self.draft.confirmed(self.mode) {
                Ok(t) => t,
                Err(e) => return self.failed(e, cx),
            };
            if let Err(e) = board.import(&text, self.mode, Task::default()) {
                return self.failed(e, cx);
            }
        } else {
            board.tasks.push(Task {
                id: 1,
                ..Default::default()
            });
        }
        self.install_review(board.tasks, w, cx);
    }

    fn install_review(&mut self, mut rows: Vec<Task>, w: &mut Window, cx: &mut Context<Self>) {
        for row in &mut rows {
            // An availability time (e.g. an expected service restart) does
            // not imply a deadline on the day selected in the calendar.
            if row.start.is_none() {
                row.due = row.due.or(self.due);
            }
        }
        self.analysis.review = Some(Review::new(rows, w, cx));
        self.analysis.source = false;
        self.error = None;
        self.list_picker.close();
        self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
        if !self.suspended {
            self.focus(w, cx);
        }
        cx.notify();
    }
}
