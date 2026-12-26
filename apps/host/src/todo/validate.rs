//! Enforce the same invariants on user edits, file load and restore.
use super::clock::DAYS;
use super::{Board, Repeat, Task, day};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) const MAX_TASKS: usize = 50_000;
pub(super) const LIMIT: usize = 500;
pub(super) const TEXT: usize = 32_768;
pub(super) const TITLE: usize = 180;

pub(super) fn single(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control) && text.chars().count() <= limit
}
pub(super) fn named(text: &str) -> bool {
    single(text, 48)
}

impl Task {
    pub(super) fn valid_fields(&self) -> Result<(), String> {
        if !single(&self.title, TITLE) {
            return Err("标题不能为空，最多 180 字且不能换行。".into());
        }
        if self.notes.chars().count() > 65_536 || self.notes.contains('\0') {
            return Err("备注超过 65,536 字或包含无效字符。".into());
        }
        if self.source.chars().count() > 64
            || self.source.chars().any(char::is_control)
            || self.original.chars().count() > TEXT
            || self.original.contains('\0')
            || self.reference.as_ref().is_some_and(|r| {
                !single(&r.kind, 32)
                    || r.target.trim().is_empty()
                    || r.target.encode_utf16().count() > TEXT
                    || r.target.contains('\0')
            })
        {
            return Err("待办来源文字或引用无效，请检查长度。".into());
        }
        if self.plan.is_some_and(|p| !DAYS.contains(&p))
            || [
                self.created,
                self.start,
                self.due,
                self.done,
                self.trash,
                self.remind,
                self.snoozed_from,
                self.notified,
            ]
            .into_iter()
            .flatten()
            .any(|t| !DAYS.contains(&day(t)))
        {
            return Err("待办日期须在 1900 至 9999 年之间。".into());
        }
        self.validate_alarms()?;
        if self.start.zip(self.due).is_some_and(|(s, d)| s > d) {
            return Err("可做时间不能晚于截止时间。".into());
        }
        if self.snoozed_from.is_some_and(|initial| {
            self.remind
                .is_none_or(|effective| effective < initial.saturating_add(10))
                || self
                    .notified
                    .is_some_and(|delivered| self.remind != Some(delivered))
        }) {
            return Err("稍后提醒时间无效，请重新设置提醒。".into());
        }
        if matches!(self.repeat, Some(Repeat::After(0)))
            || self.skipped && self.done.is_none()
            || self.month_day.is_some_and(|d| !(1..=31).contains(&d))
        {
            return Err("重复任务设置无效。".into());
        }
        if self.tags.len() > 64 || self.tags.iter().any(|tag| !single(tag, 64)) {
            return Err("每项任务最多 64 个标签，每个标签最多 64 字。".into());
        }
        if self.steps.len() > LIMIT || self.steps.iter().any(|s| !single(&s.title, 500)) {
            return Err("每项任务最多 500 个步骤，每步填写 1 至 500 字。".into());
        }
        if self.deps.len() > LIMIT {
            return Err("前置任务不能超过 500 项。".into());
        }
        Ok(())
    }
}

/// Validate in linear time without recursion, including an arbitrarily long chain.
pub(super) fn check_graph(tasks: &[Task], lists: &HashSet<u64>) -> Result<(), String> {
    let mut nodes = HashMap::with_capacity(tasks.len());
    for (i, t) in tasks.iter().enumerate() {
        if t.id == 0 || nodes.insert(t.id, i).is_some() {
            return Err("待办编号缺失或重复。".into());
        }
        if t.list != 0 && !lists.contains(&t.list) {
            return Err("所属清单已不存在。".into());
        }
        t.valid_fields()?;
    }
    let mut queue = VecDeque::new();
    let mut edges = vec![Vec::new(); tasks.len()];
    let mut counts = Vec::with_capacity(tasks.len());
    for (i, t) in tasks.iter().enumerate() {
        let mut seen = HashSet::new();
        for pre in &t.deps {
            let &pos = nodes.get(pre).ok_or("前置任务已不存在。")?;
            if !seen.insert(*pre) || tasks[pos].trash.is_some() {
                return Err("不能重复关联前置任务或选择回收站里的任务。".into());
            }
            edges[pos].push(i);
        }
        counts.push(t.deps.len());
        if t.deps.is_empty() {
            queue.push_back(i);
        }
    }
    let mut left = tasks.len();
    while let Some(i) = queue.pop_front() {
        left -= 1;
        for &j in &edges[i] {
            counts[j] -= 1;
            if counts[j] == 0 {
                queue.push_back(j);
            }
        }
    }
    if left != 0 {
        return Err("这些任务会互相等待，请解除循环关系。".into());
    }
    Ok(())
}

impl Board {
    pub fn validate(&self) -> Result<(), String> {
        if self.tasks.len() > MAX_TASKS
            || self.lists.len() > 1024
            || self.templates.len() > 500
            || self.filters.len() > 500
        {
            return Err("任务、清单、模板或筛选过多，请先整理再保存。".into());
        }
        let mut lists = HashSet::new();
        let mut names = HashSet::new();
        for l in &self.lists {
            if l.id == 0
                || l.created.is_some_and(|at| !DAYS.contains(&day(at)))
                || !named(&l.name)
                || !names.insert(l.name.trim())
                || !lists.insert(l.id)
            {
                return Err("清单名称或编号无效、重复。".into());
            }
        }
        self.check_smart_lists()?;
        check_graph(&self.tasks, &lists)?;
        super::series::check(&self.tasks)?;
        let mut templates = HashSet::new();
        for t in &self.templates {
            if t.id == 0
                || !templates.insert(t.id)
                || !single(&t.name, 64)
                || t.tasks.is_empty()
                || t.tasks.len() > LIMIT
                || t.tasks.iter().any(|task| task.previous.is_some())
            {
                return Err("模板名称或任务数量无效。".into());
            }
            check_graph(&t.tasks, &lists)?;
        }
        if self.filters.iter().any(|f| {
            !single(&f.name, 64)
                || f.tag.chars().count() > 64
                || f.query.chars().count() > 1024
                || f.due_range.is_some_and(|r| !r.valid())
                || f.created_range.is_some_and(|r| !r.valid())
                || f.list.is_some_and(|id| id != 0 && !lists.contains(&id))
        }) {
            return Err("已保存的筛选条件无效或指向已移除的清单。".into());
        }
        Ok(())
    }
}
