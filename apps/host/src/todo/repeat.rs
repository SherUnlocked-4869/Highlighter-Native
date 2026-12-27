//! A repeated occurrence is an independent task. Finishing it can create at
//! most one successor. Reopening never overwrites an already edited successor.
use super::clock::{DAY, DAYS};
use super::{Board, Repeat, RepeatPreview, Task, day};
use crate::usage::time::{add_months_first, civil_from_days, days_from_civil, days_in_month};

const RANGE: &str = "下一次重复超出可用日期范围，请先结束重复。";

fn next_due(rule: Repeat, anchor: i64, at: i64, preferred: &mut Option<u8>) -> Result<i64, String> {
    if !DAYS.contains(&day(at)) || !DAYS.contains(&day(anchor)) {
        return Err(RANGE.into());
    }
    let next = match rule {
        Repeat::After(0) => return Err("重复间隔至少为一天。".into()),
        Repeat::After(n) => at + i64::from(n) * DAY,
        Repeat::Daily | Repeat::Weekly | Repeat::Weekdays => {
            let step = if rule == Repeat::Weekly { 7 * DAY } else { DAY };
            // Never flood the list with missed instances after a long absence.
            let mut candidate = anchor + step * ((at - anchor).div_euclid(step) + 1).max(1);
            if rule == Repeat::Weekdays {
                while (day(candidate) + 3).rem_euclid(7) >= 5 {
                    candidate += DAY;
                }
            }
            candidate
        }
        Repeat::Monthly => {
            let (year, month, d) = civil_from_days(day(anchor));
            let preferred = u32::from(*preferred.get_or_insert(d as u8));
            let (y, m, _) = civil_from_days(day(at));
            let mut delta = ((y - year) * 12 + m as i32 - month as i32).max(1);
            loop {
                let (ny, nm) = add_months_first(year, month, delta);
                let date =
                    days_from_civil(ny, nm, preferred.min(days_in_month(ny, nm))).ok_or(RANGE)?;
                let candidate = date * DAY + anchor.rem_euclid(DAY);
                if candidate > at {
                    break candidate;
                }
                delta += 1;
            }
        }
    };
    if !DAYS.contains(&day(next)) {
        return Err(RANGE.into());
    }
    Ok(next)
}

pub(super) fn anchor(t: &Task) -> Option<i64> {
    t.due
        .or(t.start)
        .or_else(|| t.first_schedule())
        .or_else(|| t.plan.map(|p| p * DAY))
}

pub(super) fn successor(t: &Task, at: i64, new_id: u64, skip: bool) -> Result<Task, String> {
    let rule = t.repeat.ok_or("这项任务没有设置重复。")?;
    next_task(t, rule, at, new_id, skip)
}

fn next_task(t: &Task, rule: Repeat, at: i64, new_id: u64, skip: bool) -> Result<Task, String> {
    let anchor = anchor(t).unwrap_or(day(at) * DAY);
    let mut next = t.clone();
    next.assign_repeat(Some(rule));
    // Skipping a future occurrence must never bring it forward. Completing
    // early may still start an explicit "N days after completion" interval.
    let base = if skip { at.max(anchor) } else { at };
    let occurrence = next_due(rule, anchor, base, &mut next.month_day)?;
    let delta = occurrence - anchor;
    next.id = new_id;
    next.created = Some(at);
    next.previous = Some(t.id);
    next.done = None;
    next.skipped = false;
    // A recurrence without a deadline becomes available at its next
    // occurrence. It must never acquire an overdue flag from a reminder.
    next.plan = (t.due.is_none() && t.plan.is_some()).then(|| day(occurrence));
    next.due = t.due.map(|_| occurrence);
    next.start = Some(match (t.start, t.due) {
        (Some(start), _) => start + delta,
        (None, Some(_)) => day(occurrence) * DAY,
        (None, None) => occurrence,
    });
    next.reset_alarms(delta);
    for s in &mut next.steps {
        s.done = false;
    }
    next.valid_fields()?;
    Ok(next)
}

impl Board {
    fn finishable(&self, id: u64, at: i64, skip: bool) -> Result<&Task, String> {
        let t = self.live(id)?;
        if !t.active() {
            return Err("任务已经完成。".into());
        }
        if skip && t.repeat.is_none() {
            return Err("只能跳过重复任务。".into());
        }
        if !skip && !self.ready(id, at) {
            return Err(self.waiting(id, at));
        }
        Ok(t)
    }

    /// Preview only the direct successor. An already generated child keeps
    /// its real dates and reminders even when the proposed rule is "stop".
    pub fn preview_repeat(
        &self,
        id: u64,
        rule: Option<Repeat>,
        at: i64,
    ) -> Result<Option<RepeatPreview>, String> {
        let t = self.finishable(id, at, false)?;
        if matches!(rule, Some(Repeat::After(0))) {
            return Err("重复间隔至少为一天。".into());
        }
        if let Some(child) = self.tasks.iter().find(|n| n.previous == Some(id)) {
            return Ok(Some(RepeatPreview {
                task: child.clone(),
                existing: true,
            }));
        }
        let Some(rule) = rule else {
            return Ok(None);
        };
        self.check_capacity(1)?;
        let task = next_task(t, rule, at, self.next_id()?, false)?;
        Ok(Some(RepeatPreview {
            task,
            existing: false,
        }))
    }

    fn finish(&mut self, id: u64, at: i64, skip: bool) -> Result<Vec<u64>, String> {
        let t = self.finishable(id, at, skip)?;
        let unlocked = self.unlocks(id, at);
        let create = t.repeat.is_some() && !self.tasks.iter().any(|n| n.previous == Some(id));
        if create {
            let next = successor(t, at, self.next_id()?, skip)?;
            self.append_tasks(vec![next])?;
        }
        let done = self.live_mut(id)?;
        done.done = Some(at);
        done.skipped = skip;
        Ok(unlocked)
    }
    pub fn complete(&mut self, id: u64, at: i64) -> Result<Vec<u64>, String> {
        self.finish(id, at, false)
    }
    pub fn skip(&mut self, id: u64, at: i64) -> Result<(), String> {
        self.finish(id, at, true).map(|_| ())
    }
    pub fn reopen(&mut self, id: u64) -> Result<(), String> {
        let t = self.live(id)?;
        let at = t.done.ok_or("这项任务尚未完成。")?;
        // Undo a generated instance only when untouched and not a prerequisite.
        if let Some(child) = self.tasks.iter().find(|n| n.previous == Some(id))
            && child.active()
            && successor(t, at, child.id, t.skipped).is_ok_and(|expected| expected == *child)
            && !self
                .tasks
                .iter()
                .any(|n| n.deps.contains(&child.id) || n.previous == Some(child.id))
        {
            let remove = child.id;
            self.tasks.retain(|x| x.id != remove);
        }
        let t = self.live_mut(id)?;
        t.done = None;
        t.skipped = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
