//! Variable height virtual rows. Group headers and task rows share a single
//! scroll state. Editing an unrelated item preserves the first visible task.
use super::*;
use gpui::{ClickEvent, WeakEntity};
use platform_win::locale::tr;
use std::collections::HashMap;

// A user list can itself be called "已完成". Its heading and the history
// heading must stay independent, even when their rendered labels coincide.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Primary(String),
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Heading(Group, usize),
    Task(u64),
    // A row changing sections must not drag the viewport along with it.
    Finished(u64),
}

impl Line {
    fn id(&self) -> Option<u64> {
        match self {
            Self::Task(id) | Self::Finished(id) => Some(*id),
            Self::Heading(..) => None,
        }
    }
}

pub(super) struct Timeline {
    // Only the primary query feeds the calendar, drag order and Select All.
    pub ids: Vec<u64>,
    pub completions: Vec<u64>,
    pub folded: HashSet<Group>,
    pub counts: HashMap<View, usize>,
    pub lists: HashMap<u64, usize>,
    pub today_done: usize,
    pub smart: model::SmartIndex,
    lines: Vec<Line>,
    index: HashMap<u64, usize>,
    status: HashMap<u64, model::TaskStatus>,
    following: Option<(u64, Arc<[u64]>)>,
    snapshot: std::sync::Weak<Board>,
    minute: i64,
    state: ListState,
}

impl Timeline {
    pub fn status(&self, id: u64) -> model::TaskStatus {
        self.status.get(&id).copied().unwrap_or_default()
    }

    pub fn waiting(&self, board: &Board, t: &Task) -> String {
        let state = self.status(t.id);
        state.waiting(
            t,
            state.first.and_then(|id| self.task(board, id)),
            self.minute,
        )
    }

    // Scrolling, folding groups and editing a search must not walk dependencies
    // again. Compare the actual snapshot, including after restoring a backup.
    fn update(&mut self, board: &Arc<Board>, at: i64) {
        if self.minute == at && std::sync::Weak::ptr_eq(&self.snapshot, &Arc::downgrade(board)) {
            return;
        }
        self.snapshot = Arc::downgrade(board);
        self.following = None;
        self.minute = at;
        self.status = board.statuses(at);
        self.smart = board.smart_index(at, &self.status);
        self.counts = board.with_status(at, &self.status).counts();
        self.lists.clear();
        self.index.clear();
        self.today_done = 0;
        for (i, t) in board.tasks.iter().enumerate() {
            self.index.insert(t.id, i);
            if t.active() {
                *self.lists.entry(t.list).or_default() += 1;
            }
            if t.done.is_some_and(|d| day(d) == day(at)) && t.trash.is_none() && !t.skipped {
                self.today_done += 1;
            }
        }
    }

    pub fn task<'a>(&self, board: &'a Board, id: u64) -> Option<&'a Task> {
        self.index
            .get(&id)
            .and_then(|&i| board.tasks.get(i))
            .filter(|t| t.id == id)
    }

    pub fn positions(&self, ids: Vec<u64>) -> Vec<usize> {
        ids.into_iter()
            .filter_map(|id| self.index.get(&id).copied())
            .collect()
    }

    /// Cache just the current inspector's reverse links. Do not build another
    /// copy of the entire dependency graph for every open window.
    pub fn prepare_links(&mut self, board: &Board, selected: Option<u64>) {
        if self.following.as_ref().map(|p| p.0) != selected {
            self.following = selected.map(|id| (id, board.after(id).into()));
        }
    }

    pub fn following(&self, board: &Board, id: u64) -> Arc<[u64]> {
        match &self.following {
            Some((task, ids)) if *task == id => ids.clone(),
            _ => board.after(id).into(),
        }
    }
    pub fn new() -> Self {
        Self {
            ids: vec![],
            completions: vec![],
            folded: HashSet::new(),
            counts: HashMap::new(),
            lists: HashMap::new(),
            today_done: 0,
            smart: Default::default(),
            lines: vec![],
            index: HashMap::new(),
            status: HashMap::new(),
            following: None,
            snapshot: Default::default(),
            minute: 0,
            state: ListState::new(0, ListAlignment::Top, px(110.)),
        }
    }

    pub fn reveal(&self, id: u64) {
        if let Some(i) = self.lines.iter().position(|l| l.id() == Some(id)) {
            // An unmeasured gap has no pixel height, even if the target
            // itself was visible earlier. Jump by index for distant rows,
            // but keep the normal one-line scroll for adjacent arrow keys.
            if i > self.state.logical_scroll_top().item_ix
                && self.state.item_is_below_viewport(i - 1) != Some(false)
            {
                self.state.scroll_to(gpui::ListOffset {
                    item_ix: i - 1,
                    offset_in_item: px(0.),
                });
            } else {
                self.state.scroll_to_reveal_item(i);
            }
        }
    }

    pub fn next(&self, selected: Option<u64>, down: bool) -> Option<u64> {
        let mut visible = self.lines.iter().filter_map(Line::id).peekable();
        let first = visible.peek().copied();
        let mut last = None;
        while let Some(id) = visible.next() {
            if selected.is_none() {
                return Some(id);
            }
            if Some(id) == selected {
                return Some(if down {
                    visible.peek().copied().unwrap_or(id)
                } else {
                    last.unwrap_or(id)
                });
            }
            last = Some(id);
        }
        first
    }
}

#[derive(Clone)]
struct Drag(u64, String);

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        card()
            .shadow_md()
            .max_w(px(310.))
            .py(px(9.))
            .px(px(14.))
            .text_color(rgb(colors().link))
            .child(text(self.1.clone()))
    }
}

pub(super) fn click<F: Fn(&mut Page, &mut Window, &mut Context<Page>) + 'static>(
    owner: &WeakEntity<Page>,
    act: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F> {
    let owner = owner.clone();
    move |_, w, cx| {
        cx.stop_propagation();
        let _ = owner.update(cx, |page, cx| {
            if !page.saving && !page.modal() {
                act(page, w, cx);
            }
        });
    }
}

impl Page {
    pub(super) fn set_multi(&mut self, multi: bool, cx: &mut Context<Self>) {
        if self.multi == multi {
            return;
        }
        self.multi = multi;
        self.checked.clear();
        self.selected = None;
        // The batch editor only accepts open tasks. Hide history until the
        // user exits multi-select, including Escape and explicit navigation.
        self.refresh(true, cx);
    }

    pub(super) fn refresh_stars(&mut self, cx: &mut Context<Self>) {
        if self.sort == Sort::Star || self.filter.star || self.smart.is_some() || self.at != now() {
            self.refresh(true, cx);
            return;
        }
        // Stars alone cannot change readiness, row geometry, or the current
        // order here. Keep measured heights and the exact viewport intact.
        self.rows.snapshot = Arc::downgrade(&self.board);
        if !self.board.smart_lists.is_empty() {
            self.rows.smart = self.board.smart_index(self.at, &self.rows.status);
        }
        cx.notify();
    }

    pub(super) fn refresh(&mut self, keep_position: bool, cx: &mut Context<Self>) {
        self.at = now();
        let board = &self.board;
        let rows = &mut self.rows;
        let mut top = rows.state.logical_scroll_top();
        let anchor = rows.lines.get(top.item_ix).cloned();
        let inspecting_completion = self
            .selected
            .is_some_and(|id| rows.completions.contains(&id));
        rows.lines.clear();
        rows.ids.clear();
        rows.completions.clear();
        rows.update(board, self.at);
        self.alert_ids.retain(|&id| {
            rows.task(board, id)
                .is_some_and(|t| session::relevant_alert(t, self.at))
        });
        let view = if self.agenda.open {
            View::All
        } else {
            self.view
        };
        self.smart = self
            .smart
            .filter(|&id| board.smart_lists.iter().any(|l| l.id == id));
        let query = board.with_status(self.at, &rows.status);
        for (name, mut ids) in query.groups(view, self.sort, &self.filter) {
            if let Some(list) = self.smart {
                ids.retain(|id| {
                    rows.index
                        .get(id)
                        .is_some_and(|&i| rows.smart.contains(list, i))
                });
                if ids.is_empty() {
                    continue;
                }
            }
            let mini = self.surface == Surface::Widget;
            let group = Group::Primary(name);
            if !mini {
                rows.lines.push(Line::Heading(group.clone(), ids.len()));
            }
            if mini || !rows.folded.contains(&group) {
                rows.lines.extend(ids.iter().copied().map(Line::Task));
            }
            rows.ids.extend(ids);
        }
        if self.surface == Surface::Main && !self.agenda.open && !self.multi {
            rows.completions = board.list_completions(view, &self.filter, self.smart, self.at);
            if !rows.completions.is_empty() {
                rows.lines
                    .push(Line::Heading(Group::Completed, rows.completions.len()));
                if !rows.folded.contains(&Group::Completed) {
                    rows.lines
                        .extend(rows.completions.iter().copied().map(Line::Finished));
                }
            }
        }
        if self
            .completed_target
            .is_some_and(|id| !rows.completions.contains(&id))
        {
            self.completed_target = None;
        }
        self.agenda.index(board, rows);
        let total = rows.lines.len();
        rows.state.reset_with_uniform_height(
            total,
            px(if self.surface == Surface::Widget {
                44.
            } else {
                56.
            }),
        );
        // At the very top, pin the viewport to its edge. Otherwise the old
        // history heading would hide the first new task added above it.
        if keep_position && total > 0 && (top.item_ix > 0 || top.offset_in_item > px(0.)) {
            top.item_ix = anchor
                .and_then(|old| rows.lines.iter().position(|l| *l == old))
                .unwrap_or(top.item_ix.min(total - 1));
            rows.state.scroll_to(top);
        }
        if !self.checked.is_empty() {
            let shown = rows.ids.iter().copied().collect::<HashSet<_>>();
            self.checked.retain(|id| shown.contains(id));
        }
        // Checking the selected task should still advance to the next open
        // row. Explicitly inspecting a completed task keeps its own detail.
        if self.selected.is_some_and(|id| {
            !(rows.ids.contains(&id)
                || inspecting_completion
                    && !rows.folded.contains(&Group::Completed)
                    && rows.completions.contains(&id))
        }) {
            self.selected = None;
        }
        self.sync_graph(false, cx);
        cx.notify();
    }

    pub(super) fn list_view(&self, cx: &mut Context<Self>) -> Div {
        if self.rows.lines.is_empty() {
            let filtering = self.has_query() || self.smart.is_some();
            let message = if !self.loaded {
                "正在读取待办…"
            } else if filtering {
                "没有符合条件的任务"
            } else {
                match self.view {
                    View::Next
                        if self
                            .rows
                            .counts
                            .get(&View::Wait)
                            .copied()
                            .unwrap_or_default()
                            > 0 =>
                    {
                        "其余任务还在等待"
                    }
                    View::Next => "还没有待办",
                    View::Today => "今天暂时没有安排",
                    View::Inbox => "没有未分类的任务",
                    View::All => "没有未完成的任务",
                    View::Wait => "没有等待中的任务",
                    View::Done => "还没有完成记录",
                    View::Trash => "回收站是空的",
                }
            };
            return column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(9.))
                .child(glyph(view_label(self.view).1, 26., rgb(colors().outline)))
                .child(bold(tr(message)))
                .when(filtering, |d| {
                    d.child(
                        button("reset-empty", "清除筛选", "")
                            .text_color(rgb(colors().link))
                            .on_click(cx.listener(|this, _, w, cx| this.clear_query(w, cx))),
                    )
                })
                .when(
                    !filtering
                        && self.loaded
                        && matches!(
                            self.view,
                            View::Next | View::Today | View::Inbox | View::All
                        ),
                    |d| d.child(muted(tr("在下方输入任务，回车添加"))),
                );
        }
        let owner = cx.weak_entity();
        div().flex_1().min_h_0().w_full().child(
            list(self.rows.state.clone(), move |i, _, cx| {
                let Some(page) = owner.upgrade() else {
                    return div().into_any_element();
                };
                page.read(cx).line_view(i, &owner).into_any_element()
            })
            .size_full(),
        )
    }

    fn line_view(&self, i: usize, owner: &WeakEntity<Self>) -> Div {
        let c = colors();
        let Some(line) = self.rows.lines.get(i) else {
            return div();
        };
        let id = match line {
            Line::Heading(group, n) => {
                let name = group.clone();
                let history = *group == Group::Completed;
                let title = match group {
                    Group::Primary(title) => title.as_str(),
                    Group::Completed => "已完成",
                };
                let named = !history
                    && self.sort == Sort::List
                    && !matches!(self.view, View::Done | View::Trash | View::Wait)
                    && self.board.lists.iter().any(|l| l.name == title);
                let heading = if named { title } else { tr(title) };
                let folded = self.rows.folded.contains(group);
                let daily = history
                    && (matches!(self.view, View::Next | View::Today) || self.smart.is_some());
                return div().pt(px(if i == 0 { 4. } else { 6. })).child(
                    tap(("todo-group", i), format!("{heading} {n}"))
                        .w_full()
                        .gap(px(9.))
                        .h(px(if compact() { 26. } else { 31. }))
                        .aria_toggled(if folded {
                            Toggled::False
                        } else {
                            Toggled::True
                        })
                        .child(glyph(
                            if folded { "\u{e76c}" } else { "\u{e70d}" },
                            10.,
                            rgb(c.secondary),
                        ))
                        .when(history, |d| d.child(glyph("\u{e73e}", 12., rgb(c.success))))
                        .child(bold(heading.to_owned()).text_color(rgb(if history {
                            c.success
                        } else if !named && title == "已逾期" {
                            c.danger
                        } else {
                            c.ink
                        })))
                        .child(muted(n.to_string()))
                        .when(daily, |d| d.child(muted(tr("今天"))))
                        .on_click(click(owner, move |this, _, cx| {
                            if !this.rows.folded.remove(&name) {
                                this.rows.folded.insert(name.clone());
                            }
                            this.refresh(true, cx);
                        })),
                );
            }
            Line::Task(id) | Line::Finished(id) => *id,
        };
        let Some(t) = self.rows.task(&self.board, id) else {
            return div();
        };
        // Keep pointer state attached to the task across watcher refreshes.
        let i = id as usize;
        let mini = self.surface == Surface::Widget;
        let selected = if self.multi {
            self.checked.contains(&id)
        } else {
            self.selected == Some(id)
        };
        let open = t.active();
        let waiting = open && !self.rows.status(id).ready;
        let manual = self.sort == Sort::Manual && !mini && !self.multi && open;
        let title_color = if selected {
            c.selected_ink
        } else if t.done.is_some() {
            c.secondary
        } else {
            c.ink
        };
        let h = match (mini, compact()) {
            (true, true) => 38.,
            (true, false) => 46.,
            (false, true) => 50.,
            _ => 62.,
        };
        let title = text(t.title.clone())
            .text_size(px(if mini { 13. } else { 14. }))
            .text_color(rgb(title_color))
            .when(selected, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
            .when(t.done.is_some(), |d| d.line_through());
        let center = column()
            .flex_1()
            .gap(px(4.))
            .child(title)
            .when(!mini, |d| d.child(self.meta(t, waiting)));
        let due = if let Some(done) = t.done.filter(|_| t.trash.is_none()) {
            model::minute_label(done, self.at)
        } else if let Some(date) = t.due {
            let value = time_label(date, self.at);
            value
                .strip_prefix(tr("今天"))
                .and_then(|rest| rest.strip_prefix(' '))
                .unwrap_or(&value)
                .to_owned()
        } else {
            String::new()
        };
        let color = if open && t.due.is_some_and(|due| due < self.at) {
            c.danger
        } else if open && t.due.is_some_and(|d| day(d) == day(self.at)) {
            c.link
        } else {
            c.secondary
        };
        let body = tap(("task-open", i), t.title.clone())
            .flex_1()
            .min_w_0()
            .h_full()
            .px_0()
            .gap(px(6.))
            .child(center)
            .when(t.reminders().next().is_some() && open, |d| {
                d.child(glyph("\u{ea8f}", 12., rgb(c.secondary)))
            })
            .when(!due.is_empty(), |d| {
                d.child(
                    text(due)
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .max_w(px(if mini { 92. } else { 122. })),
                )
            })
            .on_click(click(owner, move |this, w, cx| this.choose(id, w, cx)));
        let target = owner.clone();
        let drag_id = id;
        let content = row()
            .id(("todo-line", i))
            .h(px(h))
            .w_full()
            .px(px(4.))
            .rounded(edge(8.))
            .when(selected, |d| d.bg(rgb(c.selected)))
            .when(!selected, |d| d.hover(move |s| s.bg(rgb(c.hover))))
            .when(manual, |d| {
                d.drag_over::<Drag>(move |s, _, _, _| {
                    s.bg(rgb(c.selected)).border_b_2().border_color(rgb(c.link))
                })
                .on_drop::<Drag>(move |drag, w, cx| {
                    let _ = target.update(cx, |this, cx| {
                        if drag.0 == drag_id || this.sort != Sort::Manual || this.modal() {
                            return;
                        }
                        let pos = |id| this.rows.ids.iter().position(|n| *n == id);
                        let (Some(from), Some(to)) = (pos(drag.0), pos(drag_id)) else {
                            return;
                        };
                        this.save(
                            Change::Reorder(drag.0, drag_id, from < to),
                            session::Then::Stay,
                            w,
                            cx,
                        );
                    });
                })
                .child(
                    glyph("\u{e7c2}", 13., rgb(c.secondary))
                        .id(("drag-task", i))
                        .cursor(gpui::CursorStyle::OpenHand)
                        .on_drag(Drag(id, t.title.clone()), |v, _, _, cx| {
                            cx.new(|_| v.clone())
                        }),
                )
            })
            .child(
                self.checkbox(t, ("task-done", i))
                    .on_click(click(owner, move |this, w, cx| this.check(id, w, cx))),
            )
            .child(body)
            .when(!mini && t.trash.is_none(), |d| {
                d.child(star_button(("task-star", i), self.starred(t)).on_click({
                    let owner = owner.clone();
                    move |_, w, cx| {
                        cx.stop_propagation();
                        let _ = owner.update(cx, |this, cx| this.toggle_star(id, w, cx));
                    }
                }))
            });
        div().w_full().child(content).when(!selected, |d| {
            d.child(
                div()
                    .h(px(1.))
                    .ml(px(38.))
                    .mr(px(9.))
                    .bg(rgb(c.divider).alpha(0.65)),
            )
        })
    }

    pub(super) fn checkbox(&self, t: &Task, id: impl Into<gpui::ElementId>) -> Button {
        let c = colors();
        let checked = if self.multi {
            self.checked.contains(&t.id)
        } else {
            t.done.is_some()
        };
        let waiting = !self.multi && t.active() && !self.rows.status(t.id).ready;
        let trash = t.trash.is_some();
        let label = if self.multi {
            "选择任务"
        } else if trash {
            "恢复任务"
        } else if checked {
            "重新打开"
        } else if waiting {
            "查看等待原因"
        } else {
            "完成任务"
        };
        tap(id, format!("{} · {}", tr(label), t.title))
            .flex_none()
            .justify_center()
            .size(px(30.))
            .px_0()
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(waiting || trash, |v| {
                v.child(glyph(
                    if trash { "\u{e7a7}" } else { "\u{e72e}" },
                    15.,
                    rgb(c.secondary),
                ))
            })
            .when(!waiting && !trash, |v| {
                v.child(
                    row()
                        .justify_center()
                        .size(px(17.))
                        .border_1()
                        .rounded(px(if self.multi { 4. } else { 9. }))
                        .border_color(rgb(if checked { c.success } else { c.outline }))
                        .when(checked, |d| d.child(glyph("\u{e73e}", 10., rgb(c.success)))),
                )
            })
    }

    fn meta(&self, t: &Task, waiting: bool) -> Div {
        let c = colors();
        let mut info = row()
            .w_full()
            .gap(px(8.))
            .overflow_hidden()
            .text_size(px(12.))
            .text_color(rgb(c.secondary));
        if waiting {
            info = info.child(text(self.rows.waiting(&self.board, t)).text_color(rgb(c.warning)));
        } else {
            info = info.child(folder(&self.board, t.list).max_w(px(128.)));
            if t.active() {
                let count = self.rows.status(t.id).unlocks;
                if count > 0 {
                    info = info.child(
                        muted(platform_win::tr_format!(
                            "解锁 {count} 项",
                            "Unlocks {count}",
                            "解鎖 {count} 項"
                        ))
                        .text_color(rgb(c.link)),
                    );
                }
            }
            if !t.source.is_empty() {
                info = info.child(muted(tr(&t.source).to_owned()));
            }
        }
        if t.plan == Some(day(self.at)) && t.active() {
            info = info.child(glyph("\u{e706}", 12., rgb(c.link)));
        }
        if t.repeat.is_some() {
            info = info.child(glyph("\u{e8ee}", 12., rgb(c.secondary)));
        }
        if !t.steps.is_empty() {
            info = info.child(muted(format!(
                "{}/{}",
                t.steps.iter().filter(|s| s.done).count(),
                t.steps.len()
            )));
        }
        if let Some(first) = t.tags.first() {
            info = info.child(muted(format!("#{first}")));
        }
        info
    }
}

pub(super) fn star_button(id: impl Into<gpui::ElementId>, star: bool) -> Button {
    let c = colors();
    tap(id, tr(if star { "取消星标" } else { "标星" }))
        .flex_none()
        .px_0()
        .justify_center()
        .size(px(28.))
        .aria_toggled(if star { Toggled::True } else { Toggled::False })
        .child(glyph(
            if star { "\u{e735}" } else { "\u{e734}" },
            15.,
            rgb(if star { c.warning } else { c.outline }),
        ))
}
