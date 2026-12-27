//! Local tasks. The workspace, quick capture, conversion and desktop list
//! share an editor and the same transactions. No application data is opened
//! before the user reaches one of those surfaces.
use super::*;
use crate::home::{
    general::{colors, compact, edge, tool_ink},
    icon,
};
use gpui::{Div, KeyDownEvent, MouseButton, Rgba, ScrollHandle, Stateful};
use highlighter_host::todo::{
    self as model, Board, Filter, Repeat, Sort, Task, View, day, format_day, format_time, now,
    parse_time, runtime, time_label,
};
use std::{collections::HashSet, sync::Arc, time::Duration};
use windows_sys::Win32::Foundation::HWND;

mod action;
mod agenda;
mod alarms;
mod controls;
mod dates;
mod desktop;
mod detail;
mod dialogs;
mod editor;
mod files;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod graph;
pub(crate) mod import;
mod menus;
mod navigation;
mod page;
mod planner;
mod query;
mod repetition;
mod report;
mod session;
mod smart;
mod source;
mod timeline;
mod widget;
use action::Change;
use controls::*;
pub(crate) use desktop::launch;
use editor::Form;
use import::{Import, ImportEvent};
use model::Bulk;
use timeline::Timeline;

// GPUI's test platform is an optional test target only. A product build
// always uses the encrypted store and the host's real window lifecycle.
const TEST_PLATFORM: bool = cfg!(all(test, todo_view_tests));
#[cfg(all(test, todo_view_tests))]
use fixture as repository;
#[cfg(not(all(test, todo_view_tests)))]
use model as repository;

type Input = Entity<input::TextInput>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leave {
    Page(usize, usize),
    Close,
}
#[derive(Clone, Copy)]
pub(crate) enum Event {
    Command(usize),
    Leave(Leave),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Main,
    Widget,
    Quick(usize),
    Import,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Range(query::RangeField),
    Options,
    Convert,
    Detail,
    Move,
    BatchList,
    Saved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateSlot {
    Plan(u64),
    Start(u64),
    Due(u64),
    Reminder(u64),
    Extra(u64, Option<usize>),
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialog {
    Compose,
    Edit(u64),
    List(u64),
    DeleteList(u64),
    Smart(u64),
    DeleteSmart(u64),
    Trash(u64),
    Erase(u64),
    Relation(u64),
    When(DateSlot),
    Repeat(u64),
    Steps(u64),
    Tags(u64),
    SaveFilter,
    Batch,
    ConfirmBatch(Bulk),
    Template,
    Templates,
    Review,
    Alerts,
    Alarms(u64),
    Advance(u64, Option<usize>),
}

pub(crate) struct Page {
    surface: Surface,
    hwnd: usize,
    focus: FocusHandle,
    board: Arc<Board>,
    loaded: bool,
    loading: bool,
    reload_pending: bool,
    saving: bool,
    pending_stars: std::collections::HashMap<u64, bool>,
    watcher: Option<gpui::Task<()>>,
    clock: Option<gpui::Task<()>>,
    at: i64,
    alert_ids: Vec<u64>,
    alert_offset: usize,
    opening: session::PendingOpen,
    view: View,
    sort: Sort,
    filter: Filter,
    smart: Option<u64>,
    rows: Timeline,
    agenda: agenda::Agenda,
    graph: Option<graph::Graph>,
    selected: Option<u64>,
    multi: bool,
    checked: HashSet<u64>,
    search: Input,
    query: query::Query,
    inline: Input,
    inline_preview: editor::TitlePreview,
    menu: Option<Menu>,
    menu_anchor: dates::Rect,
    menu_tags: Option<menus::Tags>,
    dialog: Option<Dialog>,
    dialog_first: FocusHandle,
    dialog_last: FocusHandle,
    form: Form,
    file_import: Option<gpui::Task<()>>,
    editor: Option<Entity<Import>>,
    source_preview: Option<Entity<source::Preview>>,
    discard: Option<Leave>,
    keep_focus: FocusHandle,
    drop_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    detail_scroll: ScrollHandle,
    undo: Option<Arc<Board>>,
    error: Option<String>,
    message: Option<String>,
    completed_target: Option<u64>,
    toast: Option<gpui::Task<()>>,
    pinned: bool,
    widget: widget::Widget,
    standalone_success: bool,
}

impl gpui::EventEmitter<Event> for Page {}

impl Page {
    pub(crate) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::create(Surface::Main, None, w, cx)
    }

    fn create(
        surface: Surface,
        incoming: Option<runtime::Transfer>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hwnd = if TEST_PLATFORM {
            0
        } else {
            home::handle(w).map_or(0, |h| h as usize)
        };
        let focus = cx.focus_handle();
        let search = field("待办关键字", "待办关键字", 1, w, cx);
        cx.observe(&search, |this, changed, cx| {
            let field = changed.read(cx);
            if field.composing() || this.filter.query == field.query().trim() {
                return;
            }
            this.filter.query = field.query().trim().to_owned();
            this.refresh(false, cx);
        })
        .detach();
        let inline = field("快速添加任务", "快速添加任务", 1, w, cx);
        inline.update(cx, |f, _| f.preserve_pasted_lines(true));
        let form = Form::new(w, cx);
        if matches!(surface, Surface::Quick(_)) {
            form.notes.update(cx, |field, _| field.multiline(2));
        }
        for input in form.inputs().into_iter().chain([&inline]) {
            cx.observe(input, |this, changed, cx| {
                let field = changed.read(cx);
                if !field.composing() {
                    if changed == this.inline {
                        this.inline_preview.update(field.query(), now());
                    } else if changed == this.form.title && this.dialog == Some(Dialog::Compose) {
                        this.form.preview.update(field.query(), now());
                    } else if changed == this.form.extra
                        && matches!(this.dialog, Some(Dialog::Repeat(_)))
                        && matches!(this.form.repeat, Some(Repeat::After(_)))
                    {
                        this.form.trial.reset(now());
                    }
                }
                this.mark(cx);
                cx.notify();
            })
            .detach();
        }
        let mut page = Self {
            surface,
            hwnd,
            focus,
            board: Arc::new(Board::default()),
            loaded: false,
            loading: false,
            reload_pending: false,
            saving: false,
            pending_stars: Default::default(),
            watcher: None,
            clock: None,
            at: now(),
            alert_ids: vec![],
            alert_offset: 0,
            opening: Default::default(),
            view: View::Next,
            sort: Sort::Due,
            filter: Default::default(),
            smart: None,
            rows: Timeline::new(),
            agenda: Default::default(),
            graph: None,
            selected: None,
            multi: false,
            checked: HashSet::new(),
            search,
            query: Default::default(),
            inline,
            inline_preview: Default::default(),
            menu: None,
            menu_anchor: Default::default(),
            menu_tags: None,
            dialog: None,
            dialog_first: cx.focus_handle().tab_index(0).tab_stop(true),
            dialog_last: cx.focus_handle().tab_index(0).tab_stop(true),
            form,
            file_import: None,
            editor: None,
            source_preview: None,
            discard: None,
            keep_focus: cx.focus_handle(),
            drop_focus: cx.focus_handle(),
            return_focus: None,
            detail_scroll: ScrollHandle::default(),
            undo: None,
            error: None,
            message: None,
            completed_target: None,
            toast: None,
            pinned: false,
            widget: Default::default(),
            standalone_success: false,
        };
        if TEST_PLATFORM {
            w.focus(&page.focus, cx);
        } else if surface != Surface::Main {
            page.install_tool(w, cx);
        }
        if matches!(surface, Surface::Quick(_)) {
            page.open_dialog(Dialog::Compose, w, cx);
        }
        page.mark(cx);
        page.load(w, cx);
        if let Some(transfer) = incoming {
            // The editor is constructed after reading available list names.
            page.form.incoming = Some(transfer);
            page.mark(cx);
        }
        if TEST_PLATFORM {
            return page;
        }
        page.watch(w, cx);
        page.schedule(w, cx);
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                this.reveal_widget(cx);
                if this.surface != Surface::Main {
                    palette::Palette::load(w);
                }
                this.tick(w, cx);
                if this.loaded && !this.saving && this.watcher.is_none() {
                    this.watch(w, cx);
                    this.load(w, cx);
                }
            }
        })
        .detach();
        page
    }

    fn handle(&self) -> Option<HWND> {
        (self.hwnd != 0).then_some(self.hwnd as HWND)
    }

    /// Route requests may arrive while a review, confirmation or IME is active.
    /// Preserve the current edit, otherwise give keyboard navigation to the list.
    pub(crate) fn activate(&self, w: &mut Window, cx: &mut App) {
        if self.focus.contains_focused(w, cx) {
            return;
        }
        if self.discard.is_some() {
            w.focus(&self.keep_focus, cx);
        } else if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.focus(w, cx));
        } else if let Some(preview) = &self.source_preview {
            let focus = preview.read(cx).focus.clone();
            w.focus(&focus, cx);
        } else if self.dialog.is_some() {
            w.focus(&self.dialog_first, cx);
        } else {
            w.focus(&self.focus, cx);
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.editor.is_some()
            || self.form.incoming.is_some()
            || !self.inline.read(cx).query().trim().is_empty()
            || self.form.changed(self.dialog, cx)
    }

    fn mark(&self, cx: &App) {
        platform_win::draft::mark(self.handle(), self.dirty(cx), self.saving);
    }

    pub(crate) fn can_leave(&mut self, to: Leave, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.saving || self.discard.is_some() {
            return false;
        }
        self.file_import = None;
        let list_trigger = self.form.list_picker.close_for_modal();
        self.menu_tags = None;
        if self.dirty(cx) {
            self.menu = None;
            self.discard = Some(to);
            if let Some(editor) = &self.editor {
                editor.update(cx, |editor, cx| editor.suspend(cx));
            }
            self.return_focus = list_trigger.or_else(|| w.focused(cx));
            w.focus(&self.keep_focus, cx);
            cx.notify();
            return false;
        }
        true
    }

    fn keep_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.discard = None;
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.focus(w, cx));
            self.return_focus = None;
        } else {
            w.focus(self.return_focus.take().as_ref().unwrap_or(&self.focus), cx);
        }
        self.show_request(w, cx);
        cx.notify();
    }

    fn discard_changes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.discard.take() else {
            return;
        };
        self.return_focus = None;
        self.editor = None;
        self.dialog = None;
        self.form.picker = None;
        self.form.incoming = None;
        input::sync_text(&self.inline, "", w, cx);
        self.mark(cx);
        if self.surface == Surface::Main {
            cx.emit(Event::Leave(to));
        } else {
            self.close_tool(w);
        }
    }

    fn toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.message = Some(message.into());
        self.completed_target = None;
        self.toast = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = page.update(cx, |this, cx| {
                this.message = None;
                this.completed_target = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn fail(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let msg = msg.into();
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.failed(msg, cx));
        } else {
            self.error = Some(msg);
        }
        cx.notify();
    }

    fn switch(&mut self, view: View, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.modal() {
            return;
        }
        self.agenda.close();
        self.graph = None;
        self.smart = None;
        self.view = view;
        self.selected = None;
        self.menu = None;
        self.multi = false;
        self.checked.clear();
        self.rows.folded.clear();
        self.filter.list = None;
        self.error = None;
        self.refresh(false, cx);
        w.focus(&self.focus, cx);
    }

    fn set_filter(&mut self, filter: Filter, w: &mut Window, cx: &mut Context<Self>) {
        self.filter = filter;
        input::sync_text(&self.search, &self.filter.query, w, cx);
        self.menu = None;
        self.rows.folded.clear();
    }

    fn reset_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.smart = None;
        self.set_filter(Filter::default(), w, cx);
        self.refresh(false, cx);
    }

    fn open_task(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.surface == Surface::Widget {
            if let Some(hwnd) = self.handle()
                && let Err(e) = runtime::locate(hwnd, id)
            {
                self.fail(e, cx);
            }
            return;
        }
        let Some(task) = self.board.get(id) else {
            self.fail("找不到此任务", cx);
            return;
        };
        self.graph = None;
        if task.done.is_some() && self.rows.completions.contains(&id) {
            if self.rows.folded.remove(&timeline::Group::Completed) {
                self.refresh(true, cx);
            }
        } else if !self.rows.ids.contains(&id) {
            self.agenda.close();
            self.view = if task.trash.is_some() {
                View::Trash
            } else if task.done.is_some() {
                View::Done
            } else {
                View::All
            };
            self.reset_filters(w, cx);
        } else if !self.rows.folded.is_empty()
            && self.rows.folded.remove(&timeline::Group::Primary(
                self.board.group(id, self.view, self.sort, self.at),
            ))
        {
            self.refresh(true, cx);
        }
        if let Some(t) = self.rows.task(&self.board, id) {
            self.agenda.reveal(t);
        }
        self.selected = Some(id);
        self.menu = None;
        self.error = None;
        self.rows.reveal(id);
        self.detail_scroll.set_offset(gpui::point(px(0.), px(0.)));
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn choose(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.multi {
            if !self.checked.remove(&id) {
                self.checked.insert(id);
            }
            cx.notify();
        } else {
            self.open_task(id, w, cx);
        }
    }

    fn check(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.multi {
            return self.choose(id, w, cx);
        }
        let Some(task) = self.board.get(id) else {
            return;
        };
        let action = if task.trash.is_some() {
            Change::Restore(id)
        } else if task.done.is_some() {
            Change::Reopen(id)
        } else if !self.board.ready(id, now()) {
            self.open_task(id, w, cx);
            return;
        } else {
            Change::Complete(id)
        };
        self.save(action, session::Then::Stay, w, cx);
    }

    fn edit(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut Task),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut task) = self.board.get(id).cloned() {
            change(&mut task);
            self.save(Change::Edit(task), session::Then::Stay, w, cx);
        }
    }

    fn modal(&self) -> bool {
        self.dialog.is_some()
            || self.file_import.is_some()
            || self.editor.is_some()
            || self.source_preview.is_some()
            || self.discard.is_some()
    }
    pub(crate) fn child_keys(&self) -> bool {
        !self.saving
            && self.discard.is_none()
            && (self.editor.is_some()
                || self.source_preview.is_some()
                || self.form.list_picker.is_open())
    }

    fn menu(&mut self, m: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(m) { None } else { Some(m) };
        self.error = None;
        cx.notify();
    }

    pub(crate) fn handle_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        if self.widget.folded() {
            self.reveal_widget(cx);
            return true;
        }
        if self.widget.settings && !self.modal() && !self.saving {
            if key == "escape" {
                self.toggle_widget_options(w, cx);
                return true;
            }
            return false;
        }
        let m = e.keystroke.modifiers;
        if self.saving {
            return true;
        }
        if self.file_import.is_some() {
            if key == "escape" {
                self.cancel_file_import(w, cx);
            }
            return true;
        }
        if self.discard.is_some() {
            if !e.is_held {
                match key {
                    "escape" => self.keep_draft(w, cx),
                    "tab" => {
                        let focus = if self.keep_focus.is_focused(w) {
                            &self.drop_focus
                        } else {
                            &self.keep_focus
                        };
                        w.focus(focus, cx);
                    }
                    "enter" | "space" if !m.control && !m.alt && !m.platform => {
                        if self.drop_focus.is_focused(w) {
                            self.discard_changes(w, cx);
                        } else {
                            self.keep_draft(w, cx);
                        }
                    }
                    _ => {}
                }
            }
            return true;
        }
        if self.child_keys() {
            return false;
        }
        if self
            .form
            .inputs()
            .into_iter()
            .chain([&self.inline])
            .chain([&self.search])
            .any(|f| f.focus_handle(cx).is_focused(w) && f.read(cx).composing())
        {
            return false;
        }
        if planner::key(self, e, w, cx) {
            return true;
        }
        if self.graph.is_some() && !self.modal() {
            return self.graph_key(e, w, cx);
        }
        if key == "escape" {
            if self.menu.take().is_some() {
                cx.notify();
            } else if self.dialog.is_some() {
                self.cancel_dialog(w, cx);
            } else if self.multi {
                self.set_multi(false, cx);
            } else if self.search.focus_handle(cx).is_focused(w) {
                input::sync_text(&self.search, "", w, cx);
                w.focus(&self.focus, cx);
            } else if self.selected.take().is_some() {
                cx.notify();
            } else if self.agenda.open {
                self.toggle_agenda(w, cx);
            } else if self.surface != Surface::Main && self.can_leave(Leave::Close, w, cx) {
                self.close_tool(w);
            } else {
                w.focus(&self.focus, cx);
            }
            return true;
        }
        if self.dialog.is_some() {
            if m.control && key == "k" {
                return true;
            }
            if key == "tab" && !m.control && !m.alt && !m.platform {
                if m.shift && self.dialog_first.is_focused(w) {
                    w.focus(&self.dialog_last, cx);
                } else if !m.shift && self.dialog_last.is_focused(w) {
                    w.focus(&self.dialog_first, cx);
                } else if m.shift {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
                return true;
            }
            if key == "enter"
                && !e.is_held
                && !m.alt
                && !m.platform
                && self
                    .form
                    .inputs()
                    .iter()
                    .any(|f| f.focus_handle(cx).is_focused(w))
                && (m.control || !self.form.notes.focus_handle(cx).is_focused(w))
            {
                self.submit(m.shift, w, cx);
                return true;
            }
            return false;
        }
        if key == "enter" && self.search.focus_handle(cx).is_focused(w) {
            // Single-line search must also consume Enter for an empty result.
            // When every match is folded, open_task expands its own group.
            if !m.alt
                && !m.platform
                && !e.is_held
                && let Some(id) = self
                    .rows
                    .next(None, true)
                    .or_else(|| self.rows.ids.first().copied())
                    .or_else(|| self.rows.completions.first().copied())
            {
                self.open_task(id, w, cx);
            }
            return true;
        }
        if m.alt || m.platform || e.is_held {
            return false;
        }
        if key == "f" && m.control && self.surface == Surface::Main {
            self.menu = None;
            self.search
                .update(cx, |f, cx| f.focus_and_select_all(w, cx));
            cx.notify();
            return true;
        }
        if self.inline.focus_handle(cx).is_focused(w) {
            if key == "enter" {
                self.submit_inline(w, cx);
                return true;
            }
            return false;
        }
        if self.search.focus_handle(cx).is_focused(w) {
            return false;
        }
        if self.menu.is_some() {
            return false;
        }
        match key {
            "z" if m.control => self.undo(w, cx),
            "n" if self.surface != Surface::Import
                && (!m.control || self.surface == Surface::Main) =>
            {
                if self.surface == Surface::Widget {
                    w.focus(&self.inline.focus_handle(cx), cx);
                } else {
                    self.open_dialog(Dialog::Compose, w, cx);
                }
            }
            "left" | "right" | "up" | "down"
                if self.agenda.open && self.selected.is_none() && self.focus.is_focused(w) =>
            {
                self.agenda.move_day(key);
                cx.notify();
            }
            "up" | "down" if self.surface == Surface::Main && self.focus.is_focused(w) => {
                if let Some(i) = self.rows.next(self.selected, key == "down") {
                    self.open_task(i, w, cx);
                }
            }
            "space" if self.focus.is_focused(w) && self.selected.is_some() => {
                self.check(self.selected.unwrap(), w, cx)
            }
            _ => return false,
        }
        true
    }
}
