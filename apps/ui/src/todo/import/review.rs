//! A temporary board lets the editor use the same dependency rules as
//! persisted tasks. Only the selected row allocates text fields.
use super::*;
use platform_win::locale::tr;
use std::collections::HashMap;

// Preserve source diagnostics even after an edit. Nothing here is copied to
// Task, and manually added rows have no origin and start out included.
pub(super) struct Origin {
    pub line: usize,
    pub warning: String,
}

struct FileReview {
    notice: String,
    origins: HashMap<u64, Origin>,
}

/// The original links are restored on cancel. A search only changes the
/// visible row indices, never the selection or the stable draft IDs.
pub(super) struct Links {
    saved: Vec<u64>,
    pub search: Option<Input>,
    pub scroll: UniformListScrollHandle,
    pub candidates: Vec<usize>,
    query: String,
}

pub(super) struct Review {
    pub board: Board,
    pub show_start: bool,
    pub local_suggestions: bool,
    pub times: Option<model::TimeEvidence>,
    pub sent_rows: Vec<usize>,
    pub show_times: bool,
    pub hit_index: [usize; 2],
    pub index: usize,
    pub title: Input,
    pub notes: Input,
    pub scroll: UniformListScrollHandle,
    pub links: Option<Links>,
    pub notice: Option<String>,
    // Draft IDs are stable across title edits and row deletion. Checking a
    // result is independent of which source lines were sent for analysis.
    excluded: HashSet<u64>,
    file: Option<FileReview>,
}

impl Review {
    pub fn new(rows: Vec<Task>, w: &mut Window, cx: &mut Context<Import>) -> Self {
        let title = field("任务标题", "填写任务标题", 1, w, cx);
        let notes = field("备注", "添加补充说明（可选）", 2, w, cx);
        for input in [&title, &notes] {
            cx.observe(input, |this, input, cx| {
                if let Some(review) = this.analysis.active_mut()
                    && (input == review.title || input == review.notes)
                    && !input.read(cx).composing()
                    && review.flush(cx)
                {
                    this.error = None;
                    cx.notify();
                }
            })
            .detach();
        }
        let mut review = Self {
            // Keep this control in place even after clearing a proposed start.
            show_start: rows.iter().any(|row| row.start.is_some()),
            local_suggestions: false,
            times: None,
            sent_rows: Vec::new(),
            show_times: false,
            hit_index: [0; 2],
            board: Board {
                tasks: rows,
                ..Default::default()
            },
            index: 0,
            title,
            notes,
            scroll: UniformListScrollHandle::new(),
            links: None,
            notice: None,
            excluded: HashSet::new(),
            file: None,
        };
        review.load(0, w, cx);
        review
    }

    pub fn from_file(
        preview: model::import_file::Preview,
        w: &mut Window,
        cx: &mut Context<Import>,
    ) -> Self {
        let mut file = FileReview {
            notice: preview.notice,
            origins: HashMap::with_capacity(preview.rows.len()),
        };
        let mut excluded = HashSet::new();
        let mut tasks = Vec::with_capacity(preview.rows.len());
        for row in preview.rows {
            let id = row.task.id;
            if !row.checked {
                excluded.insert(id);
            }
            file.origins.insert(
                id,
                Origin {
                    line: row.line,
                    warning: row.warning,
                },
            );
            tasks.push(row.task);
        }
        let mut review = Self::new(tasks, w, cx);
        review.file = Some(file);
        review.excluded = excluded;
        review
    }

    pub fn is_file(&self) -> bool {
        self.file.is_some()
    }

    pub fn file_notice(&self) -> Option<&str> {
        self.file.as_ref().map(|file| file.notice.as_str())
    }

    pub fn origin(&self, id: u64) -> Option<&Origin> {
        self.file.as_ref()?.origins.get(&id)
    }

    /// Jump through original diagnostics in preview order, wrapping once.
    pub fn next_warning(&self) -> Option<(usize, u64)> {
        let file = self.file.as_ref()?;
        let count = file
            .origins
            .values()
            .filter(|o| !o.warning.is_empty())
            .count();
        if count == 0 {
            return None;
        }
        let (before, after) = self.board.tasks.split_at(self.index + 1);
        let row = after
            .iter()
            .chain(before)
            .find(|t| self.origin(t.id).is_some_and(|o| !o.warning.is_empty()))?;
        Some((count, row.id))
    }

    pub fn checked(&self, id: u64) -> bool {
        !self.excluded.contains(&id)
    }

    pub fn selected_count(&self) -> usize {
        self.board.tasks.len() - self.excluded.len()
    }

    pub fn selected_tasks(&self) -> Result<Vec<Task>, String> {
        let selected: HashSet<_> = self
            .board
            .tasks
            .iter()
            .map(|t| t.id)
            .filter(|&id| self.checked(id))
            .collect();
        if selected.is_empty() {
            return Err("每次请创建 1 至 500 项待办。".into());
        }
        let mut tasks = Vec::with_capacity(selected.len());
        for (i, t) in self.board.tasks.iter().enumerate() {
            if !selected.contains(&t.id) {
                continue;
            }
            if t.title.trim().is_empty()
                || t.title.chars().count() > model::TITLE_LIMIT
                || t.title.chars().any(char::is_control)
            {
                return Err(platform_win::tr_format!(
                    "请检查第 {} 项标题，需为 1 至 180 字的单行文字。",
                    "Check title {}. Use a single line of 1 to 180 characters.",
                    "請檢查第 {} 項標題，需為 1 至 180 字的單行文字。",
                    i + 1
                ));
            }
            if t.start.zip(t.due).is_some_and(|(start, due)| start > due) {
                return Err(platform_win::tr_format!(
                    "第 {} 项的可做时间不能晚于截止时间。",
                    "Task {} cannot start after its deadline.",
                    "第 {} 項的可做時間不能晚於截止時間。",
                    i + 1
                ));
            }
            if t.deps.iter().any(|id| !selected.contains(id)) {
                return Err(platform_win::tr_format!(
                    "请勾选第 {} 项依赖的前置任务，或在「添加关系」中解除依赖。",
                    "Select the prerequisites for task {} or remove them in Link tasks.",
                    "請勾選第 {} 項依賴的前置任務，或在「新增關係」中解除依賴。",
                    i + 1
                ));
            }
            tasks.push(t.clone());
        }
        Ok(tasks)
    }

    pub fn current(&self) -> Option<&Task> {
        self.board.tasks.get(self.index)
    }
    pub fn current_mut(&mut self) -> Option<&mut Task> {
        self.board.tasks.get_mut(self.index)
    }

    pub fn set_time(&mut self, start_id: Option<u64>, value: Option<i64>) {
        let Some(t) = self.current_mut() else { return };
        let id = t.id;
        let field = match start_id {
            Some(found) if found == id => &mut t.start,
            None => &mut t.due,
            _ => return,
        };
        if *field != value {
            *field = value;
            if let Some(proof) = &mut self.times {
                proof.remove(id, start_id.is_some());
            }
        }
    }

    pub fn flush(&mut self, cx: &App) -> bool {
        let Some(t) = self.board.tasks.get_mut(self.index) else {
            return false;
        };
        let title = self.title.read(cx).query();
        let notes = self.notes.read(cx).query();
        if title == t.title && notes == t.notes {
            return false;
        }
        t.title = title.to_owned();
        t.notes = notes.to_owned();
        true
    }

    fn load(&mut self, index: usize, w: &mut Window, cx: &mut Context<Import>) {
        self.hit_index = [0; 2];
        self.index = index.min(self.board.tasks.len().saturating_sub(1));
        if let Some(t) = self.current() {
            input::sync_text(&self.title, &t.title, w, cx);
            input::sync_text(&self.notes, &t.notes, w, cx);
            self.scroll
                .scroll_to_item(self.index, ScrollStrategy::Nearest);
        }
    }

    pub fn caption(&self, t: &Task) -> String {
        if t.title.trim().is_empty() {
            tr("未填写标题").to_owned()
        } else {
            t.title.clone()
        }
    }

    pub fn dependencies(&self, t: &Task) -> String {
        let Some(id) = t.deps.first() else {
            return tr("无前置任务").into();
        };
        let first = self
            .board
            .get(*id)
            .map(|row| self.caption(row))
            .unwrap_or_default();
        match t.deps.len() {
            1 => platform_win::tr_format!("等待「{first}」", "After {first}", "等待「{first}」"),
            n => platform_win::tr_format!(
                "等待 {n} 项 · {first}",
                "After {n} tasks · {first}",
                "等待 {n} 項 · {first}"
            ),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum RowEdit {
    Select(u64),
    Check(u64),
    Add,
    Delete(u64),
}

impl Import {
    pub(super) fn edit_task(&mut self, edit: RowEdit, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editing(cx) {
            return;
        }
        let Some(review) = self.analysis.active_mut() else {
            return;
        };
        if review.links.is_some() {
            return;
        }
        review.flush(cx);
        review.notice = None;
        let rows = &mut review.board.tasks;
        let index = match edit {
            RowEdit::Select(id) | RowEdit::Check(id) => {
                let Some(i) = rows.iter().position(|r| r.id == id) else {
                    return;
                };
                if matches!(edit, RowEdit::Check(_)) && !review.excluded.remove(&id) {
                    review.excluded.insert(id);
                }
                i
            }
            RowEdit::Add => {
                if rows.len() >= 500 {
                    return self.failed("每次最多创建 500 项，请分批保存。".into(), cx);
                }
                let used: HashSet<_> = rows.iter().map(|r| r.id).collect();
                let id = (1..).find(|i| !used.contains(i)).unwrap();
                rows.push(Task {
                    id,
                    due: self.due,
                    ..Default::default()
                });
                rows.len() - 1
            }
            RowEdit::Delete(id) => {
                let Some(i) = rows.iter().position(|r| r.id == id) else {
                    return;
                };
                rows.remove(i);
                if let Some(proof) = &mut review.times {
                    proof.remove(id, true);
                    proof.remove(id, false);
                }
                review.excluded.remove(&id);
                if let Some(file) = review.file.as_mut() {
                    file.origins.remove(&id);
                }
                let mut n = 0;
                for row in rows {
                    let count = row.deps.len();
                    row.deps.retain(|&pre| pre != id);
                    n += count - row.deps.len();
                }
                if n > 0 {
                    review.notice = Some(platform_win::tr_format!(
                        "已移除 {n} 条相关依赖",
                        "Removed {n} dependent links",
                        "已移除 {n} 條相關依賴"
                    ));
                }
                review.index.saturating_sub(usize::from(i < review.index))
            }
        };
        review.load(index, w, cx);
        if review.current().is_some() {
            if w.viewport_size().height < px(285.) {
                // A very small widget has room for the selected row and
                // title once the toolbar is scrolled out of the way.
                self.body_scroll.set_offset(gpui::point(px(0.), px(-52.)));
            }
            w.focus(&review.title.focus_handle(cx), cx);
        } else {
            w.focus(&self.close_focus, cx);
        }
        self.list_picker.close();
        self.error = None;
        cx.notify();
    }

    pub(super) fn open_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editing(cx) {
            return;
        }
        let Some(review) = self.analysis.active_mut() else {
            return;
        };
        review.flush(cx);
        let Some(row) = review.current() else {
            return;
        };
        let saved = row.deps.clone();
        let candidates: Vec<_> = (0..review.board.tasks.len())
            .filter(|&i| i != review.index)
            .collect();
        let search = (candidates.len() >= 10).then(|| {
            let search = field("搜索其他任务", "按序号或标题查找", 1, w, cx);
            cx.observe(&search, |this, field, cx| {
                let Some(review) = this.analysis.active_mut() else {
                    return;
                };
                let Some(links) = &mut review.links else {
                    return;
                };
                if links.search.as_ref() != Some(&field) || field.read(cx).composing() {
                    return;
                }
                let query = field.read(cx).query().trim().to_lowercase();
                if query == links.query {
                    return;
                }
                let number = query.parse::<usize>().ok();
                links.candidates.clear();
                links
                    .candidates
                    .extend(review.board.tasks.iter().enumerate().filter_map(|(i, t)| {
                        (i != review.index
                            && (query.is_empty()
                                || number == Some(i + 1)
                                || t.title.to_lowercase().contains(&query)))
                        .then_some(i)
                    }));
                links.query = query;
                links.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            })
            .detach();
            search
        });
        review.links = Some(Links {
            saved,
            search,
            candidates,
            scroll: UniformListScrollHandle::new(),
            query: String::new(),
        });
        self.error = None;
        self.list_picker.close();
        self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.focus(w, cx);
    }

    pub(super) fn toggle_link(&mut self, pre: u64, cx: &mut Context<Self>) {
        let Some(review) = self.analysis.active_mut().filter(|r| r.links.is_some()) else {
            return;
        };
        let Some(t) = review.current() else {
            return;
        };
        let id = t.id;
        let result = if t.deps.contains(&pre) {
            review.board.unlink(id, pre)
        } else {
            review.board.link(id, pre)
        };
        self.error = result.err().map(|e| platform_win::locale::tr_error(&e));
        cx.notify();
    }

    pub(super) fn finish_links(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.analysis.active_mut() else {
            return;
        };
        if let Some(links) = review.links.take()
            && !apply
            && let Some(t) = review.current_mut()
        {
            t.deps = links.saved;
        }
        self.error = None;
        self.focus(w, cx);
    }
}
