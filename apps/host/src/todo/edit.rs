//! Mutations for individual tasks, named lists, dependency links and manual order.
use super::validate::{self, LIMIT, MAX_TASKS};
use super::{Board, List, Task};
use std::collections::{HashMap, VecDeque};

pub(super) const MISSING: &str = "这项任务已不存在或已移到回收站。";
const NO_LIST: &str = "所属清单已不存在。";

impl Board {
    pub(super) fn live(&self, id: u64) -> Result<&Task, String> {
        self.get(id)
            .filter(|t| t.trash.is_none())
            .ok_or_else(|| MISSING.into())
    }
    pub(super) fn live_mut(&mut self, id: u64) -> Result<&mut Task, String> {
        self.get_mut(id)
            .filter(|t| t.trash.is_none())
            .ok_or_else(|| MISSING.into())
    }
    pub(super) fn next_id(&self) -> Result<u64, String> {
        self.tasks
            .iter()
            .map(|t| t.id)
            .chain(self.lists.iter().map(|l| l.id))
            .chain(self.templates.iter().map(|t| t.id))
            .chain(self.smart_lists.iter().map(|s| s.id))
            .fold(self.high_water, u64::max)
            .checked_add(1)
            .ok_or_else(|| "待办编号已满。".into())
    }
    pub(super) fn check_task(&self, t: &Task) -> Result<(), String> {
        t.valid_fields()?;
        if t.list != 0 && !self.lists.iter().any(|l| l.id == t.list) {
            return Err(NO_LIST.into());
        }
        Ok(())
    }
    pub(super) fn check_capacity(&self, count: usize) -> Result<(), String> {
        if count == 0 || count > LIMIT || self.tasks.len() + count > MAX_TASKS {
            return Err("一次最多创建 500 项，任务总数不超过 50,000 项。".into());
        }
        Ok(())
    }
    pub(super) fn append_tasks(&mut self, mut tasks: Vec<Task>) -> Result<Vec<u64>, String> {
        self.check_capacity(tasks.len())?;
        let ids: Vec<_> = tasks.iter().map(|t| t.id).collect();
        let old = self.tasks.len();
        self.tasks.append(&mut tasks);
        if let Err(err) = self.validate() {
            self.tasks.truncate(old);
            return Err(err);
        }
        self.tasks.rotate_right(ids.len());
        self.high_water = self.high_water.max(*ids.iter().max().unwrap());
        Ok(ids)
    }

    pub fn add(&mut self, mut task: Task) -> Result<u64, String> {
        task.id = self.next_id()?;
        task.created = Some(super::now());
        task.done = None;
        task.trash = None;
        task.reset_alarms(0);
        task.previous = None;
        task.skipped = false;
        let id = task.id;
        self.append_tasks(vec![task])?;
        Ok(id)
    }

    /// Editing text or schedule must not overwrite completion, recurrence lineage
    /// or reminder claims that changed while the editor was open.
    pub fn replace(&mut self, mut task: Task) -> Result<(), String> {
        let id = task.id;
        let current = self.live(id)?;
        if current.done != task.done || current.trash != task.trash {
            return Err("请使用完成、重新打开或回收站操作更改任务状态。".into());
        }
        task.created = current.created;
        task.previous = current.previous;
        task.skipped = current.skipped;
        task.align_receipts(current);
        self.check_task(&task)?;
        task.month_day = if task.repeat == current.repeat
            && super::repeat::anchor(&task) == super::repeat::anchor(current)
        {
            current.month_day
        } else {
            None
        };
        if task.deps != current.deps {
            for &pre in &task.deps {
                self.check_link(id, pre)?;
            }
            let mut seen = std::collections::HashSet::new();
            if !task.deps.iter().all(|d| seen.insert(*d)) {
                return Err("前置任务不能重复。".into());
            }
        }
        *self.live_mut(id)? = task;
        Ok(())
    }

    /// Return the shortest loop that would result from adding task → prerequisite.
    pub fn cycle(&self, id: u64, pre: u64) -> Option<Vec<u64>> {
        let active: HashMap<_, _> = self
            .tasks
            .iter()
            .filter(|t| t.trash.is_none())
            .map(|t| (t.id, t))
            .collect();
        let mut queue = VecDeque::from([pre]);
        let mut parent = HashMap::from([(pre, 0)]);
        while let Some(n) = queue.pop_front() {
            if n == id {
                let mut chain = Vec::new();
                let mut cur = n;
                while cur != 0 {
                    chain.push(cur);
                    cur = parent[&cur];
                }
                chain.push(id);
                chain.reverse();
                return Some(chain);
            }
            if let Some(task) = active.get(&n) {
                for &next in &task.deps {
                    if let std::collections::hash_map::Entry::Vacant(e) = parent.entry(next) {
                        e.insert(n);
                        queue.push_back(next);
                    }
                }
            }
        }
        None
    }

    fn check_link(&self, id: u64, pre: u64) -> Result<(), String> {
        self.live(pre)?;
        if id == pre {
            return Err("任务不能依赖自己。".into());
        }
        if let Some(path) = self.cycle(id, pre) {
            let names = path
                .iter()
                .take(6)
                .filter_map(|&i| self.get(i))
                .map(|t| t.title.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            return Err(format!(
                "这些任务会互相等待，不能添加。{names}{}",
                if path.len() > 6 { " → …" } else { "" }
            ));
        }
        Ok(())
    }
    pub fn link(&mut self, id: u64, pre: u64) -> Result<(), String> {
        let t = self.live(id)?;
        if t.deps.contains(&pre) {
            return Err("已有关联。".into());
        }
        if t.deps.len() >= LIMIT {
            return Err("最多选择 500 项前置任务。".into());
        }
        self.check_link(id, pre)?;
        self.live_mut(id)?.deps.push(pre);
        Ok(())
    }
    pub fn unlink(&mut self, id: u64, pre: u64) -> Result<(), String> {
        let t = self.live_mut(id)?;
        if !t.deps.contains(&pre) {
            return Err("这项关系已被解除。".into());
        }
        t.deps.retain(|p| *p != pre);
        Ok(())
    }

    pub fn trash(&mut self, id: u64, at: i64, confirmed: bool) -> Result<(), String> {
        self.live(id)?;
        if !confirmed && !self.deletion_dependents(id).is_empty() {
            return Err("此项仍有后续任务，请确认是否解除关系。".into());
        }
        for t in &mut self.tasks {
            t.deps.retain(|p| *p != id);
        }
        self.live_mut(id)?.trash = Some(at);
        Ok(())
    }
    pub fn restore(&mut self, id: u64) -> Result<(), String> {
        let t = self
            .get_mut(id)
            .filter(|t| t.trash.is_some())
            .ok_or("这项任务不在回收站中。")?;
        t.trash = None;
        Ok(())
    }
    pub fn erase(&mut self, id: u64) -> Result<(), String> {
        let pos = self
            .tasks
            .iter()
            .position(|t| t.id == id && t.trash.is_some())
            .ok_or("只能彻底删除回收站中的任务。")?;
        // Keep surviving occurrences in one series. Otherwise reopening an
        // earlier occurrence could generate a second copy of the series.
        let previous = self.tasks.remove(pos).previous;
        for t in &mut self.tasks {
            if t.previous == Some(id) {
                t.previous = previous;
            }
            t.deps.retain(|p| *p != id);
        }
        Ok(())
    }
    pub fn reorder(&mut self, id: u64, target: u64, after: bool) -> Result<(), String> {
        let active_pos = |key| {
            self.tasks
                .iter()
                .position(|t| t.id == key && t.active())
                .ok_or(MISSING)
        };
        let src = active_pos(id)?;
        let dst = active_pos(target)?;
        if src != dst {
            let item = self.tasks.remove(src);
            self.tasks
                .insert(dst - usize::from(src < dst) + usize::from(after), item);
        }
        Ok(())
    }

    fn check_list(&self, name: &str, skip: u64) -> Result<(), String> {
        // Older libraries may contain a user-created list called “未分类”.
        // Keep it editable and distinct by ID, without reserving the old label.
        let reserved =
            matches!(name, "未分类" | "未分類") || name.eq_ignore_ascii_case("Uncategorized");
        let unchanged = self.lists.iter().any(|l| l.id == skip && l.name == name);
        if !validate::named(name)
            || (reserved && !unchanged)
            || self
                .lists
                .iter()
                .any(|l| l.id != skip && l.name.trim() == name)
        {
            return Err("请填写 1 至 48 字的清单名称，不能重复或使用「未分类」。".into());
        }
        Ok(())
    }
    pub fn add_list(&mut self, name: &str, color: u8) -> Result<u64, String> {
        let name = name.trim();
        self.check_list(name, 0)?;
        if self.lists.len() >= 1024 {
            return Err("清单数量已达上限。".into());
        }
        let id = self.next_id()?;
        self.lists.push(List {
            id,
            created: Some(super::now()),
            name: name.to_owned(),
            color,
        });
        self.high_water = id;
        Ok(id)
    }
    pub fn rename_list(&mut self, id: u64, name: &str, color: u8) -> Result<(), String> {
        let name = name.trim();
        self.check_list(name, id)?;
        let list = self.lists.iter_mut().find(|l| l.id == id).ok_or(NO_LIST)?;
        list.name = name.to_owned();
        list.color = color;
        Ok(())
    }
    pub fn remove_list(&mut self, id: u64) -> Result<(), String> {
        if id == 0 || !self.lists.iter().any(|l| l.id == id) {
            return Err(NO_LIST.into());
        }
        self.lists.retain(|l| l.id != id);
        for t in self
            .tasks
            .iter_mut()
            .chain(self.templates.iter_mut().flat_map(|t| &mut t.tasks))
        {
            if t.list == id {
                t.list = 0;
            }
        }
        // A saved filter limited to a removed list must never silently expand to all tasks.
        for s in &mut self.smart_lists {
            if s.list == Some(id) {
                s.list = Some(0);
            }
        }
        for f in &mut self.filters {
            if f.list == Some(id) {
                f.list = Some(0);
            }
        }
        Ok(())
    }
}
