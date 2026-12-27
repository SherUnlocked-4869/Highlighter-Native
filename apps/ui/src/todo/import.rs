//! Explicit conversion only. No source record, excluded OCR lines or original
//! text is sent back to the board. Cancel drops the whole transient editor.
use super::*;
use draft::{Draft, Edit};
use gpui::{EventEmitter, ScrollStrategy, UniformListScrollHandle};
use model::{ImportMode, List, Reference, runtime::Transfer};

mod analysis;
mod draft;
mod review;
mod view;

/// The originating foreground panel is authenticated by the host. Nothing
/// is written to the clipboard or passed as a process argument.
pub(crate) fn present(w: &Window, transfer: Transfer) -> Result<(), &'static str> {
    let panel = home::handle(w).ok_or("无法定位当前窗口")?;
    runtime::panel_import(panel, transfer)
}

pub(crate) enum Submission {
    Text(String, ImportMode),
    Tasks(Vec<Task>),
}

pub(crate) enum ImportEvent {
    Cancel,
    Submit {
        content: Submission,
        base: Box<Task>,
    },
}

pub(crate) struct Import {
    source: String,
    reference: Option<Reference>,
    attach: bool,
    editor: Input,
    due: Option<i64>,
    picker: Option<planner::Picker>,
    suspended: bool,
    close_focus: FocusHandle,
    save_focus: FocusHandle,
    draft: Draft,
    analysis: analysis::Analysis,
    mode: ImportMode,
    lists: Vec<List>,
    list: u64,
    list_picker: home::Picker,
    resume_list: Option<FocusHandle>,
    reassigned: bool,
    star: bool,
    plan: bool,
    plan_day: Option<i64>,
    standalone: bool,
    busy: bool,
    error: Option<String>,
    rows_scroll: UniformListScrollHandle,
    body_scroll: ScrollHandle,
    version: u64,
}

impl EventEmitter<ImportEvent> for Import {}

impl planner::Owner for Import {
    fn picker(&mut self) -> &mut Option<planner::Picker> {
        &mut self.picker
    }

    fn open_picker(&mut self, picker: planner::Picker, cx: &mut Context<Self>) {
        self.stop_analysis(cx);
        self.list_picker.close();
        self.picker = Some(picker);
        cx.notify();
    }

    fn finish_picker(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.take()
            && apply
        {
            if let Some(review) = self.analysis.active_mut() {
                review.set_time(picker.start_id(), picker.value);
            } else {
                self.due = picker.value;
            }
            self.error = None;
        }
        self.focus(w, cx);
        cx.notify();
    }
}

fn destinations(mut lists: Vec<List>, selected: u64) -> (Vec<List>, u64) {
    lists.retain(|list| list.id != 0);
    let available = lists.iter().any(|list| list.id == selected);
    (lists, if available { selected } else { 0 })
}

impl Import {
    pub(crate) fn new(
        transfer: Transfer,
        file: Option<model::import_file::Preview>,
        lists: Vec<List>,
        list: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let raw = transfer.text.replace("\r\n", "\n").replace('\r', "\n");
        let editor = input::field(
            cx,
            w,
            "核对并编辑文字",
            "填写待办，或粘贴多行文字…",
            0,
            raw.clone(),
        );
        let rows = |w: &Window| {
            if w.viewport_size().height < px(280.) {
                2
            } else {
                3
            }
        };
        let mut row_count = rows(w);
        editor.update(cx, |field, _| field.multiline(row_count));
        cx.observe_window_bounds(w, move |this, w, cx| {
            if row_count == rows(w) {
                return;
            }
            row_count = rows(w);
            this.editor.update(cx, |field, cx| {
                field.set_rows(row_count);
                cx.notify();
            });
        })
        .detach();
        cx.observe(&editor, |this, editor, cx| {
            let field = editor.read(cx);
            if !field.composing() && this.draft.sync(field.query()) {
                this.changed(cx);
            }
        })
        .detach();
        let (lists, target) = destinations(lists, list);
        // File review never reads a model assignment or retains source text.
        let analysis = if let Some(preview) = file {
            let mut state = analysis::Analysis::default();
            state.review = Some(review::Review::from_file(preview, w, cx));
            state
        } else {
            analysis::Analysis::new(cx)
        };
        Self {
            source: transfer.source,
            attach: transfer.reference.is_some(),
            reference: transfer.reference,
            editor,
            due: None,
            picker: None,
            suspended: false,
            close_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            save_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            draft: Draft::new(raw),
            analysis,
            mode: ImportMode::One,
            lists,
            list: target,
            list_picker: home::Picker::new(w, cx),
            resume_list: None,
            reassigned: target != list,
            star: false,
            plan: false,
            plan_day: None,
            standalone: false,
            busy: false,
            error: None,
            rows_scroll: UniformListScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
            version: 0,
        }
    }

    pub(crate) fn standalone(mut self) -> Self {
        self.standalone = true;
        self
    }

    /// Another panel may rename or delete a list while this review is open.
    /// Never replace the editor, its selection or the checked rows on reload.
    pub(crate) fn set_lists(&mut self, lists: Vec<List>, cx: &mut Context<Self>) {
        let (lists, target) = destinations(lists, self.list);
        if self.lists == lists {
            return;
        }
        self.lists = lists;
        if target != self.list {
            self.list = target;
            self.reassigned = true;
        }
        cx.notify();
    }

    pub(crate) fn with_defaults(
        mut self,
        plan: bool,
        plan_day: Option<i64>,
        star: bool,
        due: Option<i64>,
    ) -> Self {
        self.plan = plan;
        self.plan_day = plan_day;
        self.star = star;
        self.due = due;
        self
    }

    // A deferred calendar or list must never cover the parent's leave prompt.
    pub(super) fn suspend(&mut self, cx: &mut Context<Self>) {
        self.resume_list = self.list_picker.close_for_modal();
        self.suspended = true;
        cx.notify();
    }

    pub(crate) fn focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.suspended = false;
        if let Some(picker) = &self.picker {
            picker.focus(w, cx);
        } else if let Some(trigger) = self.resume_list.take() {
            w.focus(&trigger, cx);
        } else if let Some(links) = self.analysis.active().and_then(|r| r.links.as_ref()) {
            if let Some(search) = &links.search {
                w.focus(&search.focus_handle(cx), cx);
            } else {
                w.focus(&self.close_focus, cx);
            }
        } else {
            let input = self.analysis.active().map_or(&self.editor, |r| &r.title);
            w.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(crate) fn failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(platform_win::locale::tr_error(&message));
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.version = self.version.wrapping_add(1);
        // Keep the edited tasks, but detach evidence as soon as any source
        // text, ordering or checkbox changes, even if later changed back.
        if let Some(review) = &mut self.analysis.review {
            review.times = None;
            review.show_times = false;
            review.sent_rows.clear();
        }
        self.analysis.replacing = false;
        self.error = self
            .analysis
            .cancel()
            .then(|| platform_win::locale::tr("内容已更改，已停止分析。").to_owned());
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.analysis.cancel();
            cx.emit(ImportEvent::Cancel);
        }
    }

    fn editing(&self, cx: &App) -> bool {
        let editing = |input: &Input| {
            let field = input.read(cx);
            field.composing() || field.selecting()
        };
        self.picker.is_some()
            || self.list_picker.is_open()
            || self.analysis.active().map_or_else(
                || editing(&self.editor),
                |r| match &r.links {
                    Some(links) => links.search.as_ref().is_some_and(editing),
                    None => editing(&r.title) || editing(&r.notes),
                },
            )
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self.editing(cx)
            || self.analysis.running()
            || self.analysis.replacing
            || self.analysis.at_source()
        {
            return;
        }
        if self.draft.sync(self.editor.read(cx).query()) {
            self.changed(cx);
            return;
        }
        let content = if let Some(review) = self.analysis.active_mut() {
            if review.links.is_some() {
                return;
            }
            review.flush(cx);
            match review.selected_tasks() {
                Ok(rows) => Submission::Tasks(rows),
                Err(e) => return self.failed(e, cx),
            }
        } else {
            match self.draft.confirmed(self.mode) {
                Ok(value) => Submission::Text(value, self.mode),
                Err(message) => return self.failed(message, cx),
            }
        };
        let base = Task {
            source: self.source.clone(),
            reference: if self.attach {
                self.reference.clone()
            } else {
                None
            },
            list: self.list,
            due: self.due,
            plan: self
                .plan
                .then(|| self.plan_day.unwrap_or_else(|| day(now()))),
            star: self.star,
            ..Task::default()
        };
        self.busy = true;
        cx.emit(ImportEvent::Submit {
            content,
            base: Box::new(base),
        });
        cx.notify();
    }

    fn edit(&mut self, row: usize, op: Option<Edit>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editing(cx) || self.editor.read(cx).query() != self.draft.raw() {
            return;
        }
        if let Some(op) = op {
            match self.draft.edit(row, op) {
                Ok(dest) => {
                    if !matches!(op, Edit::Check) {
                        input::sync_text(&self.editor, self.draft.raw(), w, cx);
                        self.rows_scroll
                            .scroll_to_item(dest, ScrollStrategy::Nearest);
                    }
                    self.changed(cx);
                }
                Err(message) => self.failed(message.into(), cx),
            }
        } else if let Some((_, _, range)) = self.draft.row(row) {
            self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
            self.editor
                .update(cx, |field, cx| field.focus_range(range, w, cx));
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // Let ordinary keystrokes and IME composition reach the focused
        // text input. GPUI only dispatches character input if it propagates.
        if self.busy {
            cx.stop_propagation();
            return;
        }
        if self.editing(cx) || e.is_held {
            return;
        }
        let mods = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            // The surrounding page also handles Tab. Own traversal here so
            // it never lands on a control hidden behind the review.
            "tab" if !mods.control && !mods.alt && !mods.platform => {
                if mods.shift && self.close_focus.is_focused(w) {
                    w.focus(&self.save_focus, cx);
                } else if !mods.shift && self.save_focus.is_focused(w) {
                    w.focus(&self.close_focus, cx);
                } else if mods.shift {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
                if self.analysis.active().is_none() && self.editor.focus_handle(cx).is_focused(w) {
                    self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
                    cx.notify();
                }
            }
            "escape" if self.analysis.running() || self.analysis.replacing => {
                self.stop_analysis(cx)
            }
            "escape" if self.analysis.active().is_some_and(|r| r.links.is_some()) => {
                self.finish_links(false, w, cx)
            }
            "escape" if self.analysis.at_source() => self.show_source(false, w, cx),
            "escape" => self.cancel(cx),
            "enter" if mods.control && !mods.alt && !mods.platform => {
                if self.analysis.active().is_some_and(|r| r.links.is_some()) {
                    self.finish_links(true, w, cx);
                } else if self.analysis.at_source() && !self.analysis.running() {
                    self.show_source(false, w, cx);
                } else {
                    self.submit(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

#[test]
fn refreshed_destinations_preserve_valid_ids_and_leave_inbox_to_the_picker() {
    let named = |id, name: &str| List {
        id,
        created: None,
        name: name.into(),
        color: 1,
    };
    let (lists, selected) = destinations(vec![named(8, "renamed"), named(0, "obsolete")], 8);
    assert_eq!(selected, 8);
    assert_eq!(lists.iter().map(|l| l.id).collect::<Vec<_>>(), [8]);
    assert_eq!(lists[0].name, "renamed");
    let (lists, selected) = destinations(vec![named(9, "renamed")], 8);
    assert_eq!(selected, 0);
    assert_eq!(lists[0].id, 9);
    assert_eq!(destinations(vec![], 0).1, 0);
}
