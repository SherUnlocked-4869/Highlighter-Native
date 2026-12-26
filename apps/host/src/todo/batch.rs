//! Batch commands use the same readiness and recurrence rules as a single
//! edit. Check the whole selection against one snapshot before touching it.
use super::{Board, Task, day, query::Lookup, repeat, validate::MAX_TASKS};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bulk {
    Move(u64),
    Due(Option<i64>),
    Finish,
    Plan,
}

// A compact rollback record for the only fields a batch command can change.
// Titles, notes, source text and references never need to be cloned here.
struct Prior {
    index: usize,
    list: u64,
    due: Option<i64>,
    plan: Option<i64>,
    done: Option<i64>,
    month_day: Option<u8>,
    alarms: Option<Vec<super::Alarm>>,
}

impl Prior {
    fn apply(index: usize, t: &mut Task, action: Bulk, at: i64) -> Self {
        let before = Self {
            index,
            list: t.list,
            due: t.due,
            plan: t.plan,
            done: t.done,
            month_day: t.month_day,
            alarms: (matches!(action, Bulk::Due(_)) && !t.alarms.is_empty())
                .then(|| t.alarms.clone()),
        };
        let anchor = repeat::anchor(t);
        match action {
            Bulk::Move(list) => t.list = list,
            Bulk::Due(due) => t.reschedule_deadline(due),
            Bulk::Plan => t.plan = Some(day(at)),
            Bulk::Finish => t.done = Some(at),
        }
        if repeat::anchor(t) != anchor {
            t.month_day = None;
        }
        before
    }

    fn restore(self, tasks: &mut [Task]) {
        let t = &mut tasks[self.index];
        t.list = self.list;
        t.due = self.due;
        t.plan = self.plan;
        t.done = self.done;
        t.month_day = self.month_day;
        if let Some(alarms) = self.alarms {
            t.alarms = alarms;
        }
    }
}

impl Board {
    fn prepare_batch(
        &self,
        ids: &[u64],
        action: Bulk,
        at: i64,
    ) -> Result<(HashSet<u64>, Vec<Task>), String> {
        if ids.is_empty() {
            return Err("请先选择任务".into());
        }
        if matches!(action, Bulk::Plan | Bulk::Finish) && !super::clock::DAYS.contains(&day(at)) {
            return Err("待办日期须在 1900 至 9999 年之间。".into());
        }
        let lookup = Lookup::new(self, at);
        let mut selected = HashSet::with_capacity(ids.len().min(self.tasks.len()));
        let mut recurring = Vec::new();
        let mut parents = HashSet::<u64>::new();
        if action == Bulk::Finish {
            parents.extend(self.tasks.iter().filter_map(|t| t.previous));
        }
        for &id in ids {
            if !selected.insert(id) {
                return Err("不能重复选择同一任务。".into());
            }
            let t = lookup.task(id).ok_or("任务已发生变化，请刷新后重试")?;
            if !t.active() {
                return Err("只能整理未完成的任务".into());
            }
            if action == Bulk::Finish {
                if !lookup.ready(t) {
                    return Err(format!("「{}」仍在等待，未完成任何任务", t.title));
                }
                if t.repeat.is_some() && !parents.contains(&id) {
                    recurring.push(t);
                }
            }
        }
        if recurring.len() > MAX_TASKS.saturating_sub(self.tasks.len()) {
            return Err("任务、清单、模板或筛选过多，请先整理再保存。".into());
        }
        let mut generated = Vec::with_capacity(recurring.len());
        if !recurring.is_empty() {
            let first = self.next_id()?;
            for (i, t) in recurring.into_iter().enumerate() {
                let id = first.checked_add(i as u64).ok_or("待办编号已满。")?;
                generated.push(repeat::successor(t, at, id, false)?);
            }
        }
        Ok((selected, generated))
    }

    /// Apply an entire selection atomically in O(tasks + dependencies). A task
    /// blocked at preview cannot be completed by selecting its prerequisites.
    pub fn batch(&mut self, ids: &[u64], action: Bulk, at: i64) -> Result<String, String> {
        let (selected, generated) = self.prepare_batch(ids, action, at)?;
        let old_len = self.tasks.len();
        let mut before = Vec::with_capacity(ids.len());
        for (i, task) in self.tasks.iter_mut().enumerate() {
            if selected.contains(&task.id) {
                before.push(Prior::apply(i, task, action, at));
            }
        }

        // Finishing one occurrence prepends its successor. Reverse the new
        // block and rotate once to match repeated single-task commands.
        let count = generated.len();
        self.tasks.extend(generated.into_iter().rev());
        if let Err(error) = self.validate() {
            self.tasks.truncate(old_len);
            for row in before {
                row.restore(&mut self.tasks);
            }
            return Err(error);
        }
        if count != 0 {
            self.tasks.rotate_right(count);
            self.high_water = self.tasks[0].id;
        }
        let verb = match action {
            Bulk::Due(_) => "改期",
            Bulk::Move(_) => "移动",
            Bulk::Plan => "加入今天",
            Bulk::Finish => "完成",
        };
        Ok(format!("已{verb} {} 项", ids.len()))
    }
}

#[cfg(test)]
mod tests;
