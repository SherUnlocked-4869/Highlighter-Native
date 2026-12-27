//! Recurrence links are independent of task prerequisites. An occurrence
//! can be reopened after its successor was edited or already completed.
use super::{Board, Repeat, Task};
use std::collections::{HashMap, HashSet};

const INVALID: &str = "重复任务设置无效。";

/// One predecessor and at most one successor per occurrence. Every component
/// must start at a root, so an unvisited component is a cycle. Do not assume
/// display order or numeric ID order matches the series.
fn successors(tasks: &[Task]) -> Result<HashMap<u64, usize>, String> {
    let mut next = HashMap::new();
    let mut ids = HashSet::with_capacity(tasks.len());
    for (position, t) in tasks.iter().enumerate() {
        if t.id == 0 || !ids.insert(t.id) {
            return Err(INVALID.into());
        }
        if let Some(parent) = t.previous
            && (parent == t.id || next.insert(parent, position).is_some())
        {
            return Err(INVALID.into());
        }
    }
    if next.keys().any(|parent| !ids.contains(parent)) {
        return Err(INVALID.into());
    }
    let mut visited = 0;
    for root in tasks.iter().filter(|t| t.previous.is_none()) {
        let mut id = root.id;
        visited += 1;
        while let Some(&position) = next.get(&id) {
            visited += 1;
            id = tasks[position].id;
        }
    }
    if visited != tasks.len() {
        return Err(INVALID.into());
    }
    Ok(next)
}

pub(super) fn check(tasks: &[Task]) -> Result<(), String> {
    if tasks.iter().any(|t| t.previous.is_some()) {
        successors(tasks)?;
    }
    Ok(())
}

impl Task {
    pub(super) fn assign_repeat(&mut self, rule: Option<Repeat>) {
        // Preserve a preferred 31st through a short month. A changed rule
        // derives a fresh anchor from the occurrence's own date.
        if self.repeat != rule || rule != Some(Repeat::Monthly) {
            self.month_day = None;
        }
        self.repeat = rule;
    }
}

impl Board {
    /// Change the rule from this occurrence forward. Retain already generated
    /// tasks, their dates and delivery receipts. Traverse completed and trashed
    /// occurrences without rewriting them or their history.
    pub fn set_repeat(&mut self, id: u64, rule: Option<Repeat>) -> Result<(), String> {
        if !self.live(id)?.active() {
            return Err("只能整理未完成的任务".into());
        }
        if matches!(rule, Some(Repeat::After(0))) {
            return Err(INVALID.into());
        }
        // Validate the whole chain before mutating any occurrence.
        let next = successors(&self.tasks)?;
        let mut position = self.tasks.iter().position(|t| t.id == id);
        while let Some(index) = position {
            let task = &mut self.tasks[index];
            if task.active() {
                task.assign_repeat(rule);
            }
            position = next.get(&task.id).copied();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::parse_time;

    fn occurrence(id: u64, previous: Option<u64>) -> Task {
        Task {
            id,
            previous,
            title: format!("Occurrence {id}"),
            repeat: Some(Repeat::Monthly),
            month_day: Some(31),
            ..Task::default()
        }
    }

    #[test]
    fn stopping_from_a_reopened_task_keeps_edited_successor_but_ends_generation() {
        let mut b = Board::default();
        let first = b
            .add(Task {
                title: "Launch".into(),
                due: Some(200),
                remind: Some(180),
                repeat: Some(Repeat::Daily),
                ..Task::default()
            })
            .unwrap();
        b.complete(first, 190).unwrap();
        let second = b.tasks[0].id;
        let mut edited = b.tasks[0].clone();
        edited.title = "Launch again".into();
        edited.notes = "Preserve my edits".into();
        b.replace(edited).unwrap();
        b.tasks[0].notified = b.tasks[0].remind;
        b.reopen(first).unwrap();
        let mut expected = b.clone();
        for t in &mut expected.tasks {
            t.repeat = None;
        }
        b.set_repeat(first, None).unwrap();
        assert_eq!(b, expected);
        b.complete(first, 190).unwrap();
        b.complete(second, 1640).unwrap();
        assert_eq!(b.tasks.len(), 2);
        b.validate().unwrap();
    }

    #[test]
    fn only_active_occurrences_from_the_selected_point_forward_are_changed() {
        let mut b = Board {
            tasks: vec![
                occurrence(4, Some(3)),
                occurrence(2, Some(1)),
                occurrence(5, Some(4)),
                occurrence(3, Some(2)),
                occurrence(1, None),
                occurrence(6, None),
                occurrence(7, Some(5)),
            ],
            ..Board::default()
        };
        b.get_mut(3).unwrap().done = Some(10);
        b.get_mut(4).unwrap().trash = Some(12);
        let mut expected = b.clone();
        for id in [2, 5, 7] {
            let t = expected.get_mut(id).unwrap();
            t.repeat = Some(Repeat::After(3));
            t.month_day = None;
        }
        b.set_repeat(2, Some(Repeat::After(3))).unwrap();
        assert_eq!(b, expected);
        b.validate().unwrap();
        for id in [0, 3, 4, 8] {
            assert!(b.set_repeat(id, None).is_err());
        }
        assert!(b.set_repeat(1, Some(Repeat::After(0))).is_err());
        assert_eq!(b, expected);
    }

    #[test]
    fn same_monthly_rule_keeps_preferred_day_while_switching_resets_it() {
        let time = |s| parse_time(s, true).unwrap().unwrap();
        let jan = time("2028-01-31 11:00");
        let mut b = Board::default();
        let first = b
            .add(Task {
                title: "Review".into(),
                due: Some(jan),
                repeat: Some(Repeat::Monthly),
                ..Task::default()
            })
            .unwrap();
        b.complete(first, jan).unwrap();
        let feb = b.tasks[0].id;
        b.tasks[0].star = true;
        b.reopen(first).unwrap();
        b.set_repeat(first, Some(Repeat::Monthly)).unwrap();
        assert_eq!(b.get(feb).unwrap().month_day, Some(31));
        b.complete(feb, time("2028-02-29 11:00")).unwrap();
        let march = b.tasks[0].id;
        assert_eq!(b.tasks[0].due, Some(time("2028-03-31 11:00")));
        b.set_repeat(first, Some(Repeat::Weekly)).unwrap();
        assert_eq!(b.get(feb).unwrap().month_day, Some(31));
        assert_eq!(b.get(march).unwrap().month_day, None);
        assert_eq!(b.get(march).unwrap().repeat, Some(Repeat::Weekly));
    }

    #[test]
    fn invalid_lineage_fails_validation_and_never_partially_updates() {
        for links in [
            [Some(1), None, None],
            [Some(0), None, None],
            [Some(99), None, None],
            [None, Some(1), Some(1)],
            [Some(2), Some(1), None],
            [None, Some(3), Some(2)],
        ] {
            let mut b = Board {
                tasks: links
                    .into_iter()
                    .enumerate()
                    .map(|(i, parent)| occurrence(i as u64 + 1, parent))
                    .collect(),
                ..Board::default()
            };
            let before = b.clone();
            assert!(b.validate().is_err());
            assert!(b.set_repeat(1, None).is_err());
            assert_eq!(b, before);
        }
    }

    #[test]
    fn long_reordered_series_does_not_recurse() {
        let mut b = Board {
            tasks: (1..=4096)
                .rev()
                .map(|id| occurrence(id, (id > 1).then_some(id - 1)))
                .collect(),
            ..Board::default()
        };
        b.set_repeat(2, None).unwrap();
        assert_eq!(b.tasks.last().unwrap().repeat, Some(Repeat::Monthly));
        assert!(b.tasks.iter().take(4095).all(|t| t.repeat.is_none()));
        b.validate().unwrap();
    }
}
