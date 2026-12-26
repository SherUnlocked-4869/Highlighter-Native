//! The multiline editor is authoritative. Rows index its UTF-8 text and keep
//! their check state when the user corrects, joins or reorders the source.
use highlighter_host::todo::ImportMode;
use std::ops::Range;

#[derive(Clone)]
struct Line {
    span: Range<usize>,
    keep: bool,
}

#[derive(Default)]
pub(super) struct Draft {
    raw: String,
    lines: Vec<Line>,
    visible: Vec<usize>,
    selected: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Check,
    Up,
    Down,
    JoinPrevious,
}

impl Draft {
    pub fn new(raw: String) -> Self {
        let mut offset = 0;
        let mut visible = Vec::new();
        let lines = raw
            .split('\n')
            .enumerate()
            .map(|(i, text)| {
                if !text.trim().is_empty() {
                    visible.push(i);
                }
                let span = offset..offset + text.len();
                offset = span.end + 1;
                Line { span, keep: true }
            })
            .collect();
        Self {
            raw,
            selected: visible.len(),
            lines,
            visible,
        }
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }
    pub fn len(&self) -> usize {
        self.visible.len()
    }
    pub fn selected(&self) -> usize {
        self.selected
    }
    pub fn count(&self, mode: ImportMode) -> usize {
        if mode == ImportMode::One {
            self.selected.min(1)
        } else {
            self.selected
        }
    }
    pub fn row(&self, i: usize) -> Option<(&str, bool, Range<usize>)> {
        let line = &self.lines[*self.visible.get(i)?];
        Some((&self.raw[line.span.clone()], line.keep, line.span.clone()))
    }

    pub fn select_all(&mut self, keep: bool) {
        for line in &mut self.lines {
            line.keep = keep;
        }
        self.recount();
    }

    fn recount(&mut self) {
        self.selected = self.visible.iter().filter(|&&i| self.lines[i].keep).count();
    }

    /// In a manual replacement, an unchecked line may have been edited or
    /// split. Require explicit re-selection rather than reintroducing it.
    pub fn sync(&mut self, raw: &str) -> bool {
        if self.raw == raw {
            return false;
        }
        let mut next = Self::new(raw.to_owned());
        if self.selected != self.len() {
            let same = |a: &Line, b: &Line| self.raw[a.span.clone()] == raw[b.span.clone()];
            let mut start = 0;
            let mut end = self.lines.len();
            let mut new_end = next.lines.len();
            while start < end.min(new_end) && same(&self.lines[start], &next.lines[start]) {
                next.lines[start].keep = self.lines[start].keep;
                start += 1;
            }
            while end > start
                && new_end > start
                && same(&self.lines[end - 1], &next.lines[new_end - 1])
            {
                end -= 1;
                new_end -= 1;
                next.lines[new_end].keep = self.lines[end].keep;
            }
            if self.lines[start..end].iter().any(|line| !line.keep) {
                for line in &mut next.lines[start..new_end] {
                    line.keep = false;
                }
            }
            next.recount();
        }
        *self = next;
        true
    }

    /// A move swaps two non-empty lines including their checkbox. A merge
    /// must never pull unchecked text into a selected task.
    pub fn edit(&mut self, i: usize, op: Edit) -> Result<usize, &'static str> {
        let Some(&index) = self.visible.get(i) else {
            return Err("内容已改变，请重新选择行。");
        };
        let dest = match op {
            Edit::Check => {
                self.lines[index].keep ^= true;
                self.recount();
                return Ok(i);
            }
            Edit::Up | Edit::JoinPrevious => i.checked_sub(1).ok_or("已经是第一行。")?,
            Edit::Down if i + 1 < self.len() => i + 1,
            Edit::Down => return Err("已经是最后一行。"),
        };
        let other = self.visible[dest];
        let mut order = self.lines.clone();
        let mut merged = None;
        if matches!(op, Edit::JoinPrevious) {
            if order[other].keep != order[index].keep {
                return Err("请先将两行同时勾选或取消勾选。");
            }
            let first = self.raw[order[other].span.clone()].trim_end();
            let second = self.raw[order[index].span.clone()].trim_start();
            merged = Some(format!("{first} {second}"));
            order.drain(other + 1..=index);
        } else {
            order.swap(index, other);
        }
        let mut raw = String::with_capacity(self.raw.len());
        for (n, line) in order.iter().enumerate() {
            if n != 0 {
                raw.push('\n');
            }
            let content = &self.raw[line.span.clone()];
            raw.push_str(if n == other {
                merged.as_deref().unwrap_or(content)
            } else {
                content
            });
        }
        let mut next = Self::new(raw);
        for (line, old) in next.lines.iter_mut().zip(order) {
            line.keep = old.keep;
        }
        next.recount();
        *self = next;
        Ok(dest)
    }

    pub fn confirmed(&self, mode: ImportMode) -> Result<String, String> {
        if self.selected == 0 {
            return Err("请填写内容并勾选要保存的文字。".into());
        }
        if self.count(mode) > 500 {
            return Err("每次最多创建 500 项，请分批保存。".into());
        }
        let text = self
            .lines
            .iter()
            .filter_map(|line| {
                let part = &self.raw[line.span.clone()];
                if !line.keep {
                    return None;
                }
                if mode == ImportMode::One {
                    Some(part)
                } else {
                    Some(part.trim()).filter(|s| !s.is_empty())
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim();
        if text.chars().count() > 32_768 || text.contains('\0') {
            return Err("文字超过 32,768 字或含无效字符，请编辑后再试。".into());
        }
        Ok(text.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Edit::*;
    use ImportMode::*;

    #[test]
    fn split_ignores_blank_lines_but_single_preserves_paragraphs() {
        let mut d = Draft::new("  首行\n\n  补充说明\n  隐私行\n\n末尾  \n".into());
        d.edit(2, Check).unwrap();
        assert_eq!(d.count(One), 1);
        assert_eq!(d.count(Split), 3);
        assert_eq!(d.confirmed(One).unwrap(), "首行\n\n  补充说明\n\n末尾");
        assert_eq!(d.confirmed(Chain).unwrap(), "首行\n补充说明\n末尾");
        d.select_all(false);
        assert_eq!(d.count(One), 0);
        assert!(d.confirmed(One).is_err());
    }

    #[test]
    fn edits_cannot_silently_restore_excluded_ocr_or_move_it_into_another_task() {
        let mut d = Draft::new("📝核对\n敏感内容\n确认".into());
        d.edit(1, Check).unwrap();
        d.sync("📝核对\n敏感\n内容\n确认");
        assert_eq!(d.selected(), 2);
        assert_eq!(d.confirmed(One).unwrap(), "📝核对\n确认");
        assert!(d.edit(1, JoinPrevious).is_err());
        d.edit(2, JoinPrevious).unwrap();
        d.edit(1, Down).unwrap();
        d.edit(1, Up).unwrap();
        d.sync("复核\n📝核对\n敏感 内容");
        assert_eq!(d.confirmed(Chain).unwrap(), "复核\n📝核对");
        assert_eq!(d.row(1).unwrap().2, "复核\n".len().."复核\n📝核对".len());
        assert!(d.edit(0, Up).is_err());
        assert!(d.edit(2, Down).is_err());
        assert!(d.edit(3, Down).is_err());
    }

    #[test]
    fn duplicate_lines_retain_checkbox_when_moving_and_merging() {
        let mut d = Draft::new("一次\n\n再次\n一次".into());
        d.edit(2, Check).unwrap();
        d.edit(2, Up).unwrap();
        assert_eq!(d.confirmed(Split).unwrap(), "一次\n再次");
        d.edit(1, Down).unwrap();
        d.edit(1, JoinPrevious).unwrap();
        assert_eq!(d.confirmed(One).unwrap(), "一次 再次");
        assert_eq!(d.selected(), 1);
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn use_counts_for_the_confirmed_selection_only() {
        let mut d = Draft::new("a\n".repeat(501));
        assert!(d.confirmed(Chain).is_err());
        assert!(d.confirmed(One).is_ok());
        d.edit(500, Check).unwrap();
        assert_eq!(d.confirmed(Split).unwrap().lines().count(), 500);
        d.sync(&"🦀".repeat(32_769));
        d.select_all(true);
        assert!(d.confirmed(One).is_err());
    }

    #[test]
    fn edited_rows_are_the_entire_chain_and_undo_is_atomic() {
        use highlighter_host::todo::{Board, Task};
        let mut d = Draft::new("第一步\n移除这行\n修证\n回归\n验证".into());
        d.edit(1, Check).unwrap();
        d.sync("第一步\n移除这行\n修正\n回归\n验证");
        d.edit(4, JoinPrevious).unwrap();
        let accepted = d.confirmed(Chain).unwrap();
        let mut board = Board::default();
        let snapshot = board.clone();
        let ids = board
            .import(
                &accepted,
                Chain,
                Task {
                    source: "截图识字".into(),
                    ..Task::default()
                },
            )
            .unwrap();
        assert_eq!(d.count(Chain), ids.len());
        assert_eq!(
            board
                .tasks
                .iter()
                .map(|t| t.title.as_str())
                .collect::<Vec<_>>(),
            ["第一步", "修正", "回归 验证"]
        );
        assert!(
            board
                .tasks
                .iter()
                .all(|t| t.notes.is_empty() && t.original.is_empty() && t.reference.is_none())
        );
        assert!(board.ready(ids[0], 100));
        assert!(!board.ready(ids[1], 100));
        board.complete(ids[0], 100).unwrap();
        assert!(board.ready(ids[1], 100));
        assert!(!board.ready(ids[2], 100));
        board.undo_from(&snapshot);
        assert!(board.tasks.is_empty());
        let others = board.import(&accepted, Split, Task::default()).unwrap();
        assert!(others.iter().all(|id| board.ready(*id, 100)));
    }
}
