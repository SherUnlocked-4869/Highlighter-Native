//! Review all filtered results and verify the originals on a worker before
//! mutating the in-memory list. This action never touches the OS clipboard.
use super::*;
use history::{
    archive::{Verification, Watch},
    cleanup::Plan,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn source_warning() -> &'static str {
    locale::pick(
        "来源信息无法核对，已停用按来源清理",
        "Sources unavailable. Cleanup by source is disabled.",
        "來源資訊無法核對，已停用依來源清理",
    )
}

struct Review {
    plan: Plan,
    shown: Rc<Cell<bool>>,
}

#[derive(Default)]
pub(super) struct State {
    review: Option<Review>,
    checking: Option<Arc<AtomicBool>>,
    saving: bool,
    write_failed: bool,
}

impl State {
    pub(super) fn reviewing(&self) -> bool {
        self.review.is_some()
    }
    pub(super) fn invalidate(&mut self) {
        self.review = None;
        if let Some(stop) = self.checking.take() {
            stop.store(true, Ordering::Release);
        }
    }
    pub(super) fn track_review(&mut self, w: &mut Window, history: &History) {
        if self.write_failed && history.disk.load(Ordering::Relaxed) != usize::MAX {
            self.write_failed = false;
        }
        if let Some(review) = &self.review
            && !review.shown.get()
        {
            let shown = Rc::downgrade(&review.shown);
            w.on_next_frame(move |_, _| {
                if let Some(ready) = shown.upgrade() {
                    ready.set(true);
                }
            });
        }
    }
    pub(super) fn status(&self) -> Option<String> {
        if let Some(review) = &self.review {
            let (total, remove, pins) = review.plan.counts();
            return Some(tr_format!(
                "筛选匹配 {total} · 删除 {remove} · 保留置顶 {pins}",
                "{total} matches · Delete {remove} · Keep {pins} pinned",
                "篩選符合 {total} · 刪除 {remove} · 保留置頂 {pins}"
            ));
        }
        let text = if self.checking.is_some() {
            locale::pick(
                "正在核对原文和目录…",
                "Checking originals and folder…",
                "正在核對原文和目錄…",
            )
        } else if self.saving {
            locale::pick(
                "列表已更新，正在保存…",
                "List updated, saving…",
                "清單已更新，正在儲存…",
            )
        } else if self.write_failed {
            locale::pick(
                "列表已更新，磁盘清理失败，请重试",
                "List updated. Disk cleanup failed. Retry.",
                "清單已更新，磁碟清理失敗，請重試",
            )
        } else {
            return None;
        };
        Some(text.to_owned())
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.invalidate();
    }
}

enum Checked {
    Session,
    Archive(Watch),
}

fn verify(plan: &Plan, stop: &AtomicBool, archive: Option<Verification>) -> Option<Checked> {
    if !plan.persistent() {
        return plan.readable(stop).then_some(Checked::Session);
    }
    let root = || {
        highlighter_host::settings::data_root()
            .ok()
            .map(|p| p.join("History-v1"))
    };
    let configured = root()?;
    let watch = archive?.check(&configured)?;
    (plan.readable(stop) && watch.unchanged() && root()? == configured)
        .then_some(Checked::Archive(watch))
}

impl Panel {
    pub(super) fn filtered(&self) -> bool {
        self.scope.active()
            || self.category != Category::All
            || self.pinned_only
            || !self.query.trim().is_empty()
    }
    fn ready_to_clear(&self, cx: &App) -> bool {
        self.filtered()
            && self.search_ready(cx)
            && !self.history.source_cleanup_blocked(&self.scope)
            && !self.scope_picker.is_open()
            && !self.parked
            && !self.publishing
            && self.pending_copy.is_none()
            && !self.reading
            && self.recording.as_ref().is_none_or(|r| r.reading.is_none())
            && !self.file_dialog
            && !self.image_busy
            && self.table_ocr.is_none()
            && !self.recognition.busy()
            && self.merge.is_none()
            && !self.repairing
            && !self.archive_unavailable
            && self.history.disk.load(Ordering::Relaxed) != usize::MAX
            && self.history.anomalies() == 0
            && self.recent.is_none()
            && !self.grid.stale
            && self.scan.settled(&self.history, &self.query, &self.scope)
    }

    pub(super) fn clear_filtered(&mut self, cx: &mut Context<Self>) {
        if self.history.source_cleanup_blocked(&self.scope) {
            self.invalidate_intent();
            self.status = source_warning();
            cx.notify();
            return;
        }
        let stale = !self.scan.incomplete()
            && !self.scan.failed()
            && !self.scan.settled(&self.history, &self.query, &self.scope);
        if self.scope.refresh() || self.recent.is_some() || self.grid.stale || stale {
            self.status = locale::pick(
                "记录已变化，请重新核对",
                "Results changed. Review again.",
                "記錄已變化，請重新核對",
            );
            self.refresh(None, cx);
            return;
        }
        if !self.ready_to_clear(cx) {
            self.invalidate_intent();
            self.status = if self.scan.failed() {
                "部分历史暂时无法搜索，记录已保留"
            } else {
                locale::pick(
                    "请等搜索和读写完成后再清理",
                    "Wait for search and storage to finish.",
                    "請等搜尋和讀寫完成後再清理",
                )
            };
            cx.notify();
            return;
        }
        if let Some(review) = &self.cleanup.review {
            if self.confirming && review.shown.get() {
                let plan = self.cleanup.review.take().unwrap().plan;
                self.check_cleanup(plan, cx);
            }
            return;
        }
        let plan = self.history.removal_plan(
            &self.scope,
            &self.query,
            self.category,
            self.pinned_only,
            |id| self.scan.matches(id),
        );
        self.invalidate_intent();
        if plan.counts().1 == 0 {
            self.status = locale::pick(
                "没有匹配的未置顶记录",
                "No unpinned matches",
                "沒有符合的未置頂記錄",
            );
        } else {
            self.confirming = true;
            self.cleanup.review = Some(Review {
                plan,
                shown: Rc::default(),
            });
        }
        cx.notify();
    }

    fn check_cleanup(&mut self, plan: Plan, cx: &mut Context<Self>) {
        self.invalidate_intent();
        let revision = self.intent;
        let stop = Arc::new(AtomicBool::new(false));
        self.cleanup.checking = Some(stop.clone());
        self.managing = true;
        let archive = self
            .archive
            .as_ref()
            .map(|(writer, _)| writer.verification());
        cx.notify();
        cx.spawn(async move |panel, cx| {
            let (plan, checked) = cx
                .background_spawn(async move {
                    let checked = verify(&plan, &stop, archive);
                    (plan, checked)
                })
                .await;
            let result = panel.update(cx, |this, cx| {
                this.managing = false;
                if this.cleanup.checking.take().is_none() || this.intent != revision {
                    cx.notify();
                    return None;
                }
                let valid = match &checked {
                    Some(Checked::Session) => true,
                    Some(Checked::Archive(watch)) => this.archive.is_some() && watch.quiet(),
                    None => false,
                };
                if !valid
                    || this.scope.refresh()
                    || !this.ready_to_clear(cx)
                    || !this.history.remove_reviewed(
                        &plan,
                        &this.scope,
                        &this.query,
                        this.category,
                        this.pinned_only,
                        |id| this.scan.matches(id),
                    )
                {
                    this.status = if this.history.source_cleanup_blocked(&this.scope) {
                        source_warning()
                    } else {
                        locale::pick(
                            "记录或目录无法核对，未删除",
                            "Could not verify results or folder. Nothing deleted.",
                            "記錄或目錄無法核對，未刪除",
                        )
                    };
                    this.rebuild(Change::Filter, cx);
                    return None;
                }
                let receipt = if plan.persistent() {
                    let writer = &mut this.archive.as_mut().unwrap().0;
                    Some((writer.flush(&this.history), this.history.disk.clone()))
                } else {
                    None
                };
                this.dismiss_preview(cx);
                this.selected = None;
                this.detail_scroll = None;
                this.managing = receipt.is_some();
                this.cleanup.saving = this.managing;
                this.status = locale::pick("已清理筛选项", "Matches cleared", "已清理篩選項");
                this.rebuild(Change::Filter, cx);
                receipt
            });
            if let Ok(Some((receipt, disk))) = result {
                let saved = receipt.recv().await;
                let _ = panel.update(cx, |this, cx| {
                    this.managing = false;
                    this.cleanup.saving = false;
                    if Arc::ptr_eq(&this.history.disk, &disk) {
                        this.cleanup.write_failed = saved == Ok(false);
                        if saved.is_err() {
                            this.status = locale::pick(
                                "列表已更新，磁盘清理未确认",
                                "List updated. Disk cleanup unconfirmed.",
                                "清單已更新，磁碟清理未確認",
                            );
                        } else if saved == Ok(false) {
                            // The failure notice takes precedence until a successful
                            // retry. Do not leave an unverified success underneath it.
                            this.status = if this.recording.is_some() {
                                "正在记录"
                            } else {
                                "记录已暂停"
                            };
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn cleanup_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.cleanup.reviewing() && self.cleanup.checking.is_none() {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if key == "escape" && !modifiers.modified() {
            cx.stop_propagation();
            if !event.is_held {
                self.invalidate_intent();
                self.status = locale::pick("已取消清理", "Cleanup cancelled", "已取消清理");
                cx.notify();
            }
            return true;
        }
        if !self.cleanup.reviewing() {
            return false;
        }
        if key == "enter"
            && !modifiers.modified()
            && !matches!(self.nav.focused(w), Some(Stop::Clear | Stop::ClearBack))
        {
            // Enter from the search field normally copies the selection. During
            // review, only the dedicated confirmation and cancel controls act.
            cx.stop_propagation();
            return true;
        }
        if key == "tab" && (!modifiers.modified() || modifiers == Modifiers::shift()) {
            cx.stop_propagation();
            if !event.is_held {
                let stop = if self.nav.focused(w) == Some(Stop::ClearBack) {
                    Stop::Clear
                } else {
                    Stop::ClearBack
                };
                w.focus(self.nav.handle(stop), cx);
            }
            return true;
        }
        false
    }

    pub(super) fn cleanup_footer(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.nav.palette;
        let (footer, padding) = panel_chrome::footer(p, w);
        let revision = self.intent;
        footer
            .child(
                self.nav
                    .button(Stop::ClearBack, ("cleanup-back", revision), "取消", false)
                    .px(padding)
                    .aria_keyshortcuts("Escape")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if revision == this.intent {
                            this.invalidate_intent();
                            cx.notify();
                        }
                    })),
            )
            .child(div().flex_1())
            .child(
                self.nav
                    .button(
                        Stop::Clear,
                        ("cleanup-confirm", revision),
                        locale::pick("确认删除", "Delete matches", "確認刪除"),
                        false,
                    )
                    .px(padding)
                    .text_color(p.danger)
                    .aria_keyshortcuts("Control+Shift+Delete")
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                        if revision == this.intent && e.click_count() <= 1 {
                            this.clear(cx);
                        }
                    })),
            )
    }
}
