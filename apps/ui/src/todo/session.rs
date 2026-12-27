//! Window lifetime, file change notifications, and acknowledged writes.
use super::*;

/// A delayed click must not present a task that was already completed,
/// rescheduled or snoozed in another window.
pub(super) fn relevant_alert(t: &Task, at: i64) -> bool {
    t.active() && t.reminders().any(|(minute, _)| minute <= at)
}

/// A tool or a shell notification can request navigation during an editor.
/// Keep the latest explicit jump separately from the combined alert set.
#[derive(Default)]
pub(super) struct PendingOpen {
    alerts: Vec<u64>,
    jump: Option<u64>,
    // Navigation clears the page error. Show an import failure only after
    // any queued jump or reminder dialog has finished opening.
    pub file_error: Option<String>,
}

impl PendingOpen {
    fn enqueue(&mut self, ids: Vec<u64>, alerts: bool) {
        if alerts {
            let mut seen: HashSet<_> = self.alerts.iter().copied().collect();
            self.alerts
                .extend(ids.into_iter().filter(|id| seen.insert(*id)));
        } else if let Some(id) = ids.first() {
            self.jump = Some(*id);
        }
    }

    fn take(&mut self) -> Option<(Vec<u64>, bool)> {
        if self.alerts.is_empty() {
            self.jump.take().map(|id| (vec![id], false))
        } else {
            Some((std::mem::take(&mut self.alerts), true))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Then {
    Stay,
    Inline,
    Compose(bool),
    Imported,
    Alert(u64),
    Reopen(Dialog),
    Reschedule(u64),
}

fn next_change(board: &Board, at: i64) -> i64 {
    let mut next = (day(at) + 1) * 1440;
    for t in board.tasks.iter().filter(|t| t.active()) {
        for time in [t.start, t.due.and_then(|d| d.checked_add(1))]
            .into_iter()
            .flatten()
        {
            if time > at {
                next = next.min(time);
            }
        }
    }
    next
}

impl Page {
    pub(super) fn watch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.watcher = Some(cx.spawn_in(w, async move |owner, cx| {
            let Ok(watch) = cx.background_spawn(async { runtime::watch() }).await else {
                let _ = owner.update_in(cx, |this, _, cx| {
                    this.watcher = None;
                    this.toast("暂时无法监听待办变化，切回窗口时会刷新", cx);
                });
                return;
            };
            // Close the race between initial load and attaching the watcher.
            if owner.update_in(cx, |this, w, cx| this.load(w, cx)).is_err() {
                return;
            }
            while watch.events.recv().await.is_ok() {
                if owner.update_in(cx, |this, w, cx| this.load(w, cx)).is_err() {
                    return;
                }
            }
            let _ = owner.update_in(cx, |this, _, _| this.watcher = None);
        }));
    }

    pub(super) fn schedule(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if TEST_PLATFORM {
            return;
        }
        let at = now();
        let wait = next_change(&self.board, at) - at;
        let sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            % 60;
        let timer = cx.background_executor().timer(Duration::from_secs(
            (wait as u64 * 60).saturating_sub(sec).max(1),
        ));
        self.clock = Some(cx.spawn_in(w, async move |owner, cx| {
            timer.await;
            let _ = owner.update_in(cx, |this, w, cx| this.tick(w, cx));
        }));
    }

    pub(super) fn tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.at != now() {
            self.refresh(true, cx);
        }
        self.schedule(w, cx);
    }

    pub(super) fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.saving {
            self.reload_pending = true;
            return;
        }
        self.loading = true;
        self.reload_pending = false;
        let requested = Arc::clone(&self.board);
        cx.spawn_in(w, async move |owner, cx| {
            let result = cx.background_spawn(async { repository::load() }).await;
            let _ = owner.update_in(cx, |this, w, cx| {
                this.loading = false;
                if this.saving {
                    this.reload_pending = true;
                    return;
                }
                // A save may have finished after this read started. Its
                // acknowledgement is authoritative, even for older backups
                // whose revision counters do not form an increasing series.
                if !Arc::ptr_eq(&requested, &this.board) {
                    this.load(w, cx);
                    return;
                }
                match result {
                    Err(e) => this.fail(e, cx),
                    Ok(board) => {
                        if !this.loaded || *this.board != board {
                            if this.loaded && !this.board.same_content(&board) {
                                this.undo = None;
                                if this.board.lists != board.lists {
                                    if let Some(editor) = &this.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.set_lists(board.lists.clone(), cx)
                                        });
                                    }
                                    if this.form.list != 0
                                        && !board.lists.iter().any(|l| l.id == this.form.list)
                                    {
                                        this.form.list = 0;
                                        if matches!(
                                            this.dialog,
                                            Some(Dialog::Compose | Dialog::Edit(_))
                                        ) {
                                            this.error =
                                                Some("该清单已被移除，请重新选择。".into());
                                        }
                                    }
                                }
                                if this.filter.list.is_some_and(|id| {
                                    id != 0 && !board.lists.iter().any(|l| l.id == id)
                                }) {
                                    this.filter.list = None;
                                }
                                if this.error.is_none() && this.form.changed(this.dialog, cx) {
                                    this.error = Some(
                                        "其他窗口已更新清单，当前输入已保留，请核对后再保存".into(),
                                    );
                                }
                            } else if !this.loaded {
                                this.error = None;
                            }
                            this.loaded = true;
                            this.board = Arc::new(board);
                            this.refresh(true, cx);
                            this.schedule(w, cx);
                        }
                        if let Some(transfer) = this.form.incoming.take() {
                            this.begin_import(transfer, w, cx);
                        }
                        this.show_request(w, cx);
                    }
                }
                if this.reload_pending && !this.saving {
                    this.load(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_request(
        &mut self,
        ids: Vec<u64>,
        alerts: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        self.opening.enqueue(ids, alerts);
        if self.modal() {
            self.toast("处理完当前草稿后会打开提醒或指定的任务", cx);
        }
        self.load(w, cx);
    }

    pub(super) fn show_request(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal() || !self.loaded || self.loading || self.saving {
            return;
        }
        while let Some((mut ids, alerts)) = self.opening.take() {
            let at = now();
            ids.retain(|&id| {
                self.rows
                    .task(&self.board, id)
                    .is_some_and(|t| !alerts || relevant_alert(t, at))
            });
            let Some(&first) = ids.first() else {
                self.toast("此任务已处理或已被移除", cx);
                continue;
            };
            self.set_multi(false, cx);
            self.open_task(first, w, cx);
            if alerts {
                self.alert_ids = ids;
                self.alert_offset = 0;
                self.open_dialog(Dialog::Alerts, w, cx);
            }
            break;
        }
        if !self.modal()
            && let Some(message) = self.opening.file_error.take()
        {
            self.fail(message, cx);
        }
    }

    pub(super) fn begin_import(
        &mut self,
        transfer: runtime::Transfer,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_import(transfer, None, Then::Imported, w, cx);
    }

    pub(super) fn open_file_import(
        &mut self,
        preview: model::import_file::Preview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal() || !self.loaded {
            return;
        }
        self.open_import(
            runtime::Transfer {
                source: "文件导入".into(),
                ..Default::default()
            },
            Some(preview),
            Then::Imported,
            w,
            cx,
        );
    }

    pub(super) fn review_input(
        &mut self,
        text: String,
        then: Then,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_import(
            runtime::Transfer {
                text,
                ..Default::default()
            },
            None,
            then,
            w,
            cx,
        );
    }

    fn open_import(
        &mut self,
        transfer: runtime::Transfer,
        file: Option<model::import_file::Preview>,
        then: Then,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() || self.saving {
            return;
        }
        self.file_import = None;
        self.menu = None;
        self.error = None;
        let compose = matches!(then, Then::Compose(_));
        let list = if compose {
            self.form.list
        } else {
            self.filter.list.unwrap_or_default()
        };
        let plan_day = if compose {
            self.form.plan_day
        } else {
            self.agenda.default_plan()
        };
        let plan = if compose {
            self.form.plan
        } else {
            plan_day.is_some() || (!self.agenda.open && self.view == View::Today)
        };
        let star = compose && self.form.star;
        let due = if file.is_some() {
            // A missing or invalid file deadline must stay empty.
            None
        } else if compose {
            self.form.due.resolve(None)
        } else {
            self.agenda.default_due()
        };
        let editor = cx.new(|cx| {
            let editor = Import::new(transfer, file, self.board.lists.clone(), list, w, cx)
                .with_defaults(plan, plan_day, star, due);
            if self.surface != Surface::Main {
                editor.standalone()
            } else {
                editor
            }
        });
        cx.subscribe_in(
            &editor,
            w,
            move |this, source, event: &ImportEvent, w, cx| {
                if this.saving || this.discard.is_some() || this.editor.as_ref() != Some(source) {
                    return;
                }
                match event {
                    ImportEvent::Cancel => {
                        this.editor = None;
                        this.mark(cx);
                        if this.surface == Surface::Import {
                            this.close_tool(w);
                        } else {
                            let focus = match then {
                                Then::Compose(_) => this.form.title.focus_handle(cx),
                                Then::Inline => this.inline.focus_handle(cx),
                                _ => this.focus.clone(),
                            };
                            w.focus(&focus, cx);
                            this.show_request(w, cx);
                            cx.notify();
                        }
                    }
                    ImportEvent::Submit { content, base } => {
                        let mut draft = base.as_ref().clone();
                        if compose {
                            draft.notes = this.form.notes.read(cx).query().trim().to_owned();
                            draft.tags = editor::parse_tags(this.form.extra.read(cx).query());
                            draft.deps = this.form.related.clone();
                        }
                        let change = match content {
                            import::Submission::Text(text, mode) => {
                                Change::Import(text.clone(), *mode, draft)
                            }
                            import::Submission::Tasks(rows) => {
                                Change::ImportDrafts(rows.clone(), draft)
                            }
                        };
                        this.save(change, then, w, cx);
                    }
                }
            },
        )
        .detach();
        editor.update(cx, |editor, cx| editor.focus(w, cx));
        self.editor = Some(editor);
        self.mark(cx);
        cx.notify();
    }

    pub(super) fn undo(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let then = match self.dialog {
            Some(Dialog::Compose) if !self.form.changed(self.dialog, cx) => Then::Compose(true),
            Some(_) => return,
            None => Then::Stay,
        };
        if let Some(before) = &self.undo {
            self.save(Change::Undo(before.clone()), then, w, cx);
        }
    }

    pub(super) fn blocking_save(&self) -> bool {
        self.saving && self.pending_stars.is_empty()
    }

    pub(super) fn starred(&self, task: &Task) -> bool {
        self.pending_stars
            .get(&task.id)
            .copied()
            .unwrap_or(task.star)
    }

    // Keep the latest click for each task while a write is in flight. Do not
    // mutate the acknowledged snapshot or replay an edit over a conflict.
    pub(super) fn toggle_star(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.blocking_save() || self.modal() || !self.loaded {
            return;
        }
        let Some(task) = self
            .rows
            .task(&self.board, id)
            .filter(|t| t.trash.is_none())
        else {
            return;
        };
        self.pending_stars.insert(id, !self.starred(task));
        if self.saving {
            cx.notify();
        } else {
            self.toast = None;
            self.message = None;
            self.completed_target = None;
            self.save(Change::Stars(self.pending_stars.clone()), Then::Stay, w, cx);
        }
    }

    pub(super) fn save(
        &mut self,
        change: Change,
        then: Then,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        if !self.loaded {
            self.fail("待办尚未读取完成，请稍后重试", cx);
            self.load(w, cx);
            return;
        }
        self.saving = true;
        self.error = None;
        self.menu = None;
        self.mark(cx);
        let base = self.board.clone();
        let undoable = !matches!(change, Change::Undo(_) | Change::Erase(_));
        let reordering = matches!(change, Change::Reorder(..));
        let starring = matches!(change, Change::Stars(_));
        let completed = match &change {
            Change::Complete(id) => Some(*id),
            Change::Batch(ids, Bulk::Finish) => ids.first().copied(),
            _ => None,
        };
        let removing = matches!(
            change,
            Change::Trash(..)
                | Change::Erase(_)
                | Change::Restore(_)
                | Change::Reopen(_)
                | Change::Complete(_)
                | Change::Skip(..)
        );
        let strip_selected = self
            .rows
            .ids
            .iter()
            .position(|id| Some(*id) == self.selected);
        let before = self.selected;
        cx.spawn_in(w, async move |owner, cx| {
            let result = cx
                .background_spawn(async move {
                    let (mut changed, receipt) = change.apply(&base, now())?;
                    let previous = repository::save_from(&base, &mut changed)?;
                    Ok::<_, String>((Arc::new(changed), receipt, Arc::new(previous)))
                })
                .await;
            let _ = owner.update_in(cx, |this, w, cx| {
                this.saving = false;
                match result {
                    Err(e) => {
                        this.pending_stars.clear();
                        this.fail(e, cx);
                        // A conflicting revision cannot be blindly replayed over a newer task.
                        this.reload_pending = true;
                    }
                    Ok((board, _, previous)) if starring => {
                        this.undo = Some(previous);
                        this.board = board;
                        this.refresh_stars(cx);
                        this.pending_stars.retain(|&id, wanted| {
                            this.rows
                                .task(&this.board, id)
                                .is_some_and(|t| t.star != *wanted)
                        });
                        if !this.pending_stars.is_empty() {
                            this.save(Change::Stars(this.pending_stars.clone()), Then::Stay, w, cx);
                            return;
                        }
                        this.show_request(w, cx);
                    }
                    Ok((board, r, previous)) => {
                        let from_review = this.editor.is_some();
                        this.undo = undoable.then_some(previous);
                        this.board = board;
                        this.dialog = None;
                        this.form.picker = None;
                        this.editor = None;
                        this.discard = None;
                        this.multi = false;
                        this.checked.clear();
                        if reordering {
                            this.sort = Sort::Manual;
                        }
                        if this.filter.list.is_some_and(|id| {
                            id != 0 && !this.board.lists.iter().any(|l| l.id == id)
                        }) {
                            this.filter.list = None;
                        }
                        if let Some(id) = r.smart {
                            this.smart = Some(id);
                            this.selected = None;
                            this.view = View::All;
                            this.set_filter(Filter::default(), w, cx);
                            this.rows.folded.clear();
                        }
                        if let Some(list) = r.list {
                            this.view = View::All;
                            this.reset_filters(w, cx);
                            this.filter.list = Some(list);
                        }
                        this.refresh(true, cx);
                        this.schedule(w, cx);
                        if removing
                            && before.is_some()
                            && this.selected.is_none()
                            && !this.rows.ids.is_empty()
                            && !this.agenda.open
                            && layout(w).split
                            && this.surface == Surface::Main
                        {
                            this.selected = strip_selected
                                .map(|i| this.rows.ids[i.min(this.rows.ids.len() - 1)]);
                        }
                        this.toast(r.message, cx);
                        this.completed_target =
                            completed.filter(|id| this.rows.completions.contains(id));
                        if this.surface == Surface::Import {
                            this.standalone_success = true;
                        }
                        match then {
                            Then::Inline => {
                                input::sync_text(&this.inline, "", w, cx);
                                this.inline_preview = Default::default();
                                w.focus(&this.inline.focus_handle(cx), cx);
                            }
                            Then::Compose(true) => {
                                let draft = this.form.next_capture();
                                this.open_dialog(Dialog::Compose, w, cx);
                                this.form.restore_capture(draft, cx);
                            }
                            Then::Compose(false) if matches!(this.surface, Surface::Quick(_)) => {
                                if from_review {
                                    this.standalone_success = true;
                                    w.focus(&this.focus, cx);
                                } else {
                                    this.mark(cx);
                                    this.close_tool(w);
                                    return;
                                }
                            }
                            Then::Alert(id) => {
                                this.alert_ids.retain(|&other| other != id);
                                if !this.alert_ids.is_empty() {
                                    this.open_dialog(Dialog::Alerts, w, cx);
                                }
                            }
                            Then::Reopen(dialog) => this.open_dialog(dialog, w, cx),
                            Then::Reschedule(id) => {
                                if let Some(t) = this.rows.task(&this.board, id) {
                                    this.agenda.reveal(t);
                                }
                                w.focus(&this.focus, cx);
                            }
                            _ => {
                                w.focus(&this.focus, cx);
                            }
                        }
                        if !this.modal()
                            && this.surface == Surface::Main
                            && then != Then::Inline
                            && let Some(&first) = r.created.first()
                        {
                            this.open_task(first, w, cx);
                        }
                        this.show_request(w, cx);
                    }
                }
                this.mark(cx);
                if this.reload_pending {
                    this.load(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_notifications_and_widget_jumps_survive_the_same_editor() {
        let mut queue = PendingOpen::default();
        queue.enqueue(vec![1, 3], true);
        queue.enqueue(vec![4], false);
        queue.enqueue(vec![3, 2, 2], true);
        queue.enqueue(vec![7], false);
        assert_eq!(queue.take(), Some((vec![1, 3, 2], true)));
        assert_eq!(queue.take(), Some((vec![7], false)));
        assert_eq!(queue.take(), None);
    }

    #[test]
    fn stale_notice_drops_snoozed_completed_and_cancelled_tasks() {
        let mut t = Task {
            remind: Some(106),
            ..Task::default()
        };
        assert!(!relevant_alert(&t, 96));
        assert!(relevant_alert(&t, 106));
        t.done = Some(105);
        assert!(!relevant_alert(&t, 107));
        t.done = None;
        t.remind = None;
        assert!(!relevant_alert(&t, 107));
    }

    #[test]
    fn wake_only_for_eligibility_overdue_or_midnight() {
        let mut board = Board::default();
        board.tasks.push(Task {
            start: Some(60),
            due: Some(95),
            remind: Some(58),
            ..Task::default()
        });
        assert_eq!(next_change(&board, 57), 60);
        assert_eq!(next_change(&board, 60), 96);
        assert_eq!(next_change(&board, 96), 1440);
        board.tasks[0].done = Some(1);
        assert_eq!(next_change(&board, 57), 1440);
        assert_eq!(next_change(&board, -5), 0);
    }
}
