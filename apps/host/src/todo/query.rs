use super::{Board, Filter, Sort, Task, View, day, minute_label};
use std::collections::HashMap;

/// A small, immutable row summary. Refresh with the board revision or clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskStatus {
    pub ready: bool,
    pub blocks: usize,
    pub first: Option<u64>,
    pub unlocks: usize,
}

impl TaskStatus {
    pub fn waiting(&self, task: &Task, first: Option<&Task>, at: i64) -> String {
        if !task.active() {
            return String::new();
        }
        let mut reasons = match (self.blocks, first.filter(|t| Some(t.id) == self.first)) {
            (0, _) => String::new(),
            (1, Some(p)) => {
                platform_win::tr_format!("等待「{}」", "Waiting for “{}”", "等待「{}」", p.title)
            }
            (1, None) => platform_win::locale::pick("等待 1 项", "Waiting for 1 task", "等待 1 項")
                .to_owned(),
            (n, _) => {
                platform_win::tr_format!("等待 {} 项", "Waiting for {} tasks", "等待 {} 項", n)
            }
        };
        if let Some(s) = task.start.filter(|&s| s > at) {
            if !reasons.is_empty() {
                reasons.push_str(platform_win::locale::pick("，", ", ", "，"));
            }
            reasons.push_str(&platform_win::tr_format!(
                "{} 起可做",
                "Available from {}",
                "{} 起可做",
                minute_label(s, at)
            ));
        }
        reasons
    }
}

impl Board {
    /// Build the row cache in O(tasks + edges), without copying any user text.
    pub fn statuses(&self, at: i64) -> HashMap<u64, TaskStatus> {
        // First record which tasks are unfinished, independent of their own
        // prerequisites. Only the final pass converts this flag to readiness.
        let mut rows: HashMap<_, _> = self
            .tasks
            .iter()
            .map(|t| {
                (
                    t.id,
                    TaskStatus {
                        ready: t.active(),
                        ..TaskStatus::default()
                    },
                )
            })
            .collect();
        for t in self
            .tasks
            .iter()
            .filter(|t| t.active() && !t.deps.is_empty())
        {
            let mut blocks = 0;
            let mut first = None;
            for &id in &t.deps {
                if rows.get(&id).is_some_and(|r| r.ready) {
                    first.get_or_insert(id);
                    blocks += 1;
                }
            }
            let row = rows.get_mut(&t.id).unwrap();
            row.blocks = blocks;
            row.first = first;
            if blocks == 1
                && t.start.is_none_or(|s| s <= at)
                && let Some(id) = first
            {
                rows.get_mut(&id).unwrap().unlocks += 1;
            }
        }
        for t in &self.tasks {
            let row = rows.get_mut(&t.id).unwrap();
            row.ready &= row.blocks == 0 && t.start.is_none_or(|s| s <= at);
            if !row.ready {
                row.unlocks = 0;
            }
        }
        rows
    }

    pub fn before(&self, id: u64) -> Vec<u64> {
        let Some(t) = self.get(id) else { return vec![] };
        t.deps
            .iter()
            .copied()
            .filter(|&i| self.get(i).is_some_and(|p| p.trash.is_none()))
            .collect()
    }

    fn dependents(&self, id: u64) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |t| t.deps.contains(&id))
    }

    pub fn after(&self, id: u64) -> Vec<u64> {
        self.dependents(id)
            .filter(|t| t.trash.is_none())
            .map(|t| t.id)
            .collect()
    }

    /// Include tasks in the recycle bin: restoring them would otherwise
    /// silently lose their prerequisite when it too is moved to the bin.
    pub fn deletion_dependents(&self, id: u64) -> Vec<u64> {
        self.dependents(id).map(|t| t.id).collect()
    }

    pub fn blocked_by(&self, id: u64) -> Vec<u64> {
        let Some(t) = self.get(id) else { return vec![] };
        t.deps
            .iter()
            .copied()
            .filter(|&i| self.get(i).is_some_and(Task::active))
            .collect()
    }

    pub fn ready(&self, id: u64, at: i64) -> bool {
        self.get(id).is_some_and(|t| {
            t.active()
                && t.start.is_none_or(|s| s <= at)
                && t.deps
                    .iter()
                    .all(|&n| self.get(n).is_some_and(|p| !p.active()))
        })
    }

    pub fn overdue(&self, id: u64, at: i64) -> bool {
        self.get(id).is_some_and(|t| overdue(t, at))
    }

    pub fn today(&self, id: u64, at: i64) -> bool {
        self.get(id).is_some_and(|t| today(t, at))
    }

    /// A successor still waiting on a different task or start time stays hidden.
    pub fn unlocks(&self, id: u64, at: i64) -> Vec<u64> {
        if !self.ready(id, at) {
            return vec![];
        }
        self.tasks
            .iter()
            .filter(|t| {
                t.active()
                    && t.start.is_none_or(|s| s <= at)
                    && t.deps.contains(&id)
                    && t.deps
                        .iter()
                        .all(|&i| i == id || self.get(i).is_some_and(|p| !p.active()))
            })
            .map(|t| t.id)
            .collect()
    }

    pub fn waiting(&self, id: u64, at: i64) -> String {
        let Some(t) = self.get(id).filter(|t| t.active()) else {
            return String::new();
        };
        let ids = self.blocked_by(id);
        let summary = TaskStatus {
            blocks: ids.len(),
            first: ids.first().copied(),
            ..TaskStatus::default()
        };
        summary.waiting(t, summary.first.and_then(|i| self.get(i)), at)
    }

    pub fn count(&self, view: View, at: i64) -> usize {
        let index = Lookup::new(self, at);
        self.tasks.iter().filter(|t| index.matches(t, view)).count()
    }

    pub fn counts(&self, at: i64) -> HashMap<View, usize> {
        let index = Lookup::new(self, at);
        let mut n = [0usize; 7];
        for t in &self.tasks {
            if t.trash.is_some() {
                n[6] += 1;
            } else if t.done.is_some() {
                n[5] += 1;
            } else {
                n[0] += usize::from(index.ready(t));
                n[1] += usize::from(today(t, at));
                n[2] += usize::from(t.list == 0);
                n[3] += 1;
            }
        }
        n[4] = n[3] - n[0];
        [
            View::Next,
            View::Today,
            View::Inbox,
            View::All,
            View::Wait,
            View::Done,
            View::Trash,
        ]
        .into_iter()
        .zip(n)
        .collect()
    }

    /// IDs are grouped first, then ordered within each group. Equal keys preserve drag order.
    pub fn ids(&self, view: View, sort: Sort, filter: &Filter, at: i64) -> Vec<u64> {
        self.ordered(view, sort, filter, at)
            .into_iter()
            .map(|(_, _, id)| id)
            .collect()
    }

    pub fn groups(
        &self,
        view: View,
        sort: Sort,
        filter: &Filter,
        at: i64,
    ) -> Vec<(String, Vec<u64>)> {
        let rows = self.ordered(view, sort, filter, at);
        rows.chunk_by(|a, b| a.0 == b.0)
            .map(|group| (group[0].1.to_owned(), group.iter().map(|r| r.2).collect()))
            .collect()
    }

    fn ordered(&self, view: View, sort: Sort, filter: &Filter, at: i64) -> Vec<(usize, &str, u64)> {
        let index = Lookup::new(self, at);
        let query = filter.query.trim().to_lowercase();
        let mut rows = self
            .tasks
            .iter()
            .filter(|t| {
                index.matches(t, view)
                    && filter.list.is_none_or(|l| l == t.list)
                    && (!filter.star || t.star)
                    && (!filter.week || t.due.is_some_and(|d| day(d) < day(at) + 7))
                    && filter.due_range.is_none_or(|range| range.covers(t.due))
                    && filter
                        .created_range
                        .is_none_or(|range| range.covers(t.created))
                    && (filter.tag.is_empty() || t.tags.contains(&filter.tag))
                    && (query.is_empty()
                        || t.title.to_lowercase().contains(&query)
                        || t.notes.to_lowercase().contains(&query)
                        || t.tags.iter().any(|tag| tag.to_lowercase().contains(&query)))
            })
            .map(|t| {
                let secondary = match view {
                    View::Trash => -t.trash.unwrap_or_default(),
                    View::Done => -t.done.unwrap_or_default(),
                    _ if sort == Sort::Manual => 0,
                    _ => t.due.unwrap_or(i64::MAX),
                };
                let (key, label) = index.bucket(t, view, sort);
                (key, label, t.id, secondary)
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| (r.0, r.3));
        rows.into_iter().map(|(g, l, id, _)| (g, l, id)).collect()
    }

    pub fn group(&self, id: u64, view: View, sort: Sort, at: i64) -> String {
        let Some(t) = self.get(id) else {
            return String::new();
        };
        bucket(
            t,
            view,
            sort,
            at,
            || self.ready(id, at),
            || !self.blocked_by(id).is_empty(),
            || {
                self.lists
                    .iter()
                    .enumerate()
                    .find(|(_, l)| l.id == t.list)
                    .map(|(i, l)| (i + 1, l.name.as_str()))
            },
        )
        .1
        .to_owned()
    }

    pub fn due_reminders(&self, at: i64) -> Vec<u64> {
        let mut items = self
            .tasks
            .iter()
            .filter(|t| t.active())
            .filter_map(|t| {
                t.pending_reminders()
                    .min()
                    .filter(|&m| m <= at)
                    .map(|m| (m, t.id))
            })
            .collect::<Vec<_>>();
        items.sort_by_key(|v| v.0);
        items.into_iter().map(|(_, id)| id).collect()
    }

    pub fn next_reminder(&self) -> Option<i64> {
        self.tasks
            .iter()
            .filter(|t| t.active())
            .flat_map(Task::pending_reminders)
            .min()
    }
}

fn overdue(t: &Task, at: i64) -> bool {
    t.active() && t.due.is_some_and(|d| d < at)
}

fn today(t: &Task, at: i64) -> bool {
    t.active() && (t.due.is_some_and(|d| day(d) <= day(at)) || t.plan.is_some_and(|p| p <= day(at)))
}

pub(super) struct Lookup<'a> {
    at: i64,
    tasks: HashMap<u64, &'a Task>,
    lists: HashMap<u64, (usize, &'a str)>,
}

impl<'a> Lookup<'a> {
    pub(super) fn new(b: &'a Board, at: i64) -> Self {
        Self {
            at,
            tasks: b.tasks.iter().map(|t| (t.id, t)).collect(),
            lists: b
                .lists
                .iter()
                .enumerate()
                .map(|(i, l)| (l.id, (i + 1, l.name.as_str())))
                .collect(),
        }
    }
    pub(super) fn task(&self, id: u64) -> Option<&'a Task> {
        self.tasks.get(&id).copied()
    }

    fn blocked(&self, t: &Task) -> bool {
        t.deps
            .iter()
            .any(|id| self.tasks.get(id).is_none_or(|p| p.active()))
    }
    pub(super) fn ready(&self, t: &Task) -> bool {
        t.active() && t.start.is_none_or(|s| s <= self.at) && !self.blocked(t)
    }
    fn matches(&self, t: &Task, view: View) -> bool {
        match view {
            View::Trash => t.trash.is_some(),
            View::Done => t.trash.is_none() && t.done.is_some(),
            View::Next => self.ready(t),
            View::Today => today(t, self.at),
            View::Inbox => t.active() && t.list == 0,
            View::All => t.active(),
            View::Wait => t.active() && !self.ready(t),
        }
    }
    fn bucket(&self, t: &Task, view: View, sort: Sort) -> (usize, &'a str) {
        bucket(
            t,
            view,
            sort,
            self.at,
            || self.ready(t),
            || self.blocked(t),
            || self.lists.get(&t.list).copied(),
        )
    }
}

fn bucket<'a>(
    t: &Task,
    view: View,
    sort: Sort,
    at: i64,
    ready: impl FnOnce() -> bool,
    blocked: impl FnOnce() -> bool,
    list: impl FnOnce() -> Option<(usize, &'a str)>,
) -> (usize, &'a str) {
    match view {
        View::Done => return (0, "已完成"),
        View::Trash => return (0, "回收站"),
        View::Wait => {
            return if blocked() {
                (0, "等待前置")
            } else {
                (1, "未到可做时间")
            };
        }
        View::Today if !ready() => return (usize::MAX, "仍在等待"),
        View::Inbox => return (0, "未分类"),
        _ => {}
    }
    match sort {
        Sort::Manual => return (0, "手动排序"),
        Sort::List => return list().unwrap_or((0, "未分类")),
        Sort::Star => {
            return if t.star {
                (0, "已标星")
            } else {
                (1, "其他任务")
            };
        }
        Sort::Due => {}
    }
    let d = t.due.map(day);
    let today = day(at);
    if overdue(t, at) {
        (0, "已逾期")
    } else if d == Some(today) {
        (1, "今天到期")
    } else if view == View::Today && t.plan.is_some_and(|p| p < today) {
        (3, "待重新安排")
    } else if view == View::Today {
        (2, "今天计划")
    } else if d == Some(today + 1) {
        (2, "明天到期")
    } else if d.is_some_and(|d| d < today + 7) {
        (3, "未来几天")
    } else if d.is_some() {
        (4, "更晚")
    } else {
        (5, "无截止日期")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Board {
        let mut tasks: Vec<_> = (1..=8)
            .map(|id| Task {
                id,
                title: format!("任务 {id}"),
                ..Task::default()
            })
            .collect();
        tasks[0].due = Some(10);
        tasks[1].deps.push(1);
        tasks[1].due = Some(11);
        tasks[2].start = Some(12);
        tasks[2].deps.push(1);
        tasks[3].deps.extend([1, 3]);
        tasks[4].plan = Some(-1);
        tasks[5].done = Some(5);
        tasks[6].trash = Some(5);
        tasks[7].due = Some(7 * 1440);
        Board {
            tasks,
            ..Board::default()
        }
    }

    #[test]
    fn views_do_not_hide_blocked_deadlines_or_count_one_item_twice() {
        let b = rows();
        let counts = b.counts(11);
        for (v, n) in counts {
            assert_eq!(b.count(v, 11), n);
            assert_eq!(b.ids(v, Sort::Due, &Filter::default(), 11).len(), n);
        }
        assert_eq!(
            b.groups(View::Today, Sort::Due, &Filter::default(), 11),
            vec![
                ("已逾期".into(), vec![1]),
                ("待重新安排".into(), vec![5]),
                ("仍在等待".into(), vec![2])
            ]
        );
        assert_eq!(b.group(2, View::Today, Sort::Due, 11), "仍在等待");
        assert!(!b.overdue(2, 11));
        assert!(b.overdue(2, 12));
        assert_eq!(
            b.ids(
                View::Next,
                Sort::Due,
                &Filter {
                    week: true,
                    ..Filter::default()
                },
                11
            ),
            vec![1]
        );
        assert_eq!(b.unlocks(1, 11), vec![2]);
        assert_eq!(b.unlocks(1, 12), vec![2, 3]);
        assert_eq!(b.blocked_by(4), vec![1, 3]);
        assert!(b.waiting(4, 11).contains('2'));
    }

    #[test]
    fn last_minute_availability_stays_visible_until_the_task_can_start() {
        let mut b = rows();
        b.get_mut(3).unwrap().start = Some(1439);
        assert!(b.waiting(3, 1438).contains("23:59"));
        assert!(!b.waiting(3, 1439).contains("23:59"));
        assert_eq!(b.blocked_by(3), vec![1]);
    }

    #[test]
    fn cached_rows_agree_with_individual_queries_across_time_and_reordering() {
        let mut b = Board::default();
        for id in 1..=145u64 {
            let mut deps = vec![id - 1, id / 2, id / 3];
            deps.retain(|&p| p != 0 && p % 13 != 0 && id % 5 != 0);
            deps.dedup();
            b.tasks.push(Task {
                id,
                title: format!("Task {id}"),
                done: (id % 7 == 0).then_some(5),
                trash: (id % 13 == 0).then_some(10),
                start: (id % 3 == 0).then_some(12),
                deps,
                ..Task::default()
            });
        }
        b.validate().unwrap();
        for at in [11, 12, 1440] {
            b.tasks.rotate_left(39);
            let rows = b.statuses(at);
            assert_eq!(rows.len(), b.tasks.len());
            for t in &b.tasks {
                let row = rows[&t.id];
                let waiting = row.waiting(t, row.first.and_then(|id| b.get(id)), at);
                assert_eq!(waiting, b.waiting(t.id, at));
                assert_eq!(row.ready, b.ready(t.id, at));
                assert_eq!(row.unlocks, b.unlocks(t.id, at).len());
                if t.active() {
                    let ids = b.blocked_by(t.id);
                    assert_eq!(row.blocks, ids.len());
                    assert_eq!(row.first, ids.first().copied());
                } else {
                    assert_eq!(row, TaskStatus::default());
                }
            }
        }
    }

    #[test]
    fn reminder_queue_includes_waiting_tasks_and_deduplicates_a_claim() {
        let mut b = rows();
        for t in &mut b.tasks {
            t.remind = Some(t.id as i64);
        }
        b.tasks[0].notified = Some(1);
        assert_eq!(b.next_reminder(), Some(2));
        assert_eq!(b.due_reminders(3), vec![2, 3]);
        assert_eq!(b.due_reminders(8), vec![2, 3, 4, 5, 8]);
    }
}
