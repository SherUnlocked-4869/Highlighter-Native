//! A temporary board lets the editor use the same dependency rules as
//! persisted tasks. Only the selected row allocates text fields.
use super::*;
use platform_win::locale::tr;

pub(super) struct Review {
    pub board: Board,
    pub index: usize,
    pub title: Input,
    pub notes: Input,
    pub scroll: UniformListScrollHandle,
    pub links: Option<Vec<u64>>,
    pub notice: Option<String>,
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
        };
        review.load(0, w, cx);
        review
    }

    pub fn current(&self) -> Option<&Task> {
        self.board.tasks.get(self.index)
    }
    pub fn current_mut(&mut self) -> Option<&mut Task> {
        self.board.tasks.get_mut(self.index)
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
            RowEdit::Select(id) => {
                let Some(i) = rows.iter().position(|r| r.id == id) else {
                    return;
                };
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
        self.list_open = false;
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
        review.links = review.current().map(|r| r.deps.clone());
        self.error = None;
        self.list_open = false;
        self.body_scroll.set_offset(gpui::point(px(0.), px(0.)));
        w.focus(&self.close_focus, cx);
        cx.notify();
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
        if let Some(saved) = review.links.take()
            && !apply
            && let Some(t) = review.current_mut()
        {
            t.deps = saved;
        }
        self.error = None;
        self.focus(w, cx);
    }
}
