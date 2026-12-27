use super::{Board, Filter, Sort, Task, View, day, minute_label};
use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::HashMap;

impl Filter {
    // List ownership, search and ranges apply equally above and below the
    // completed heading. Fold the keyword once, outside the per-task loop.
    fn predicate(&self, at: i64) -> impl Fn(&Task) -> bool {
        let query = self.query.trim().to_lowercase();
        // Unified ideographs are unchanged by case conversion. Search the
        // original text for an all-Han query, even in mixed-language notes.
        let literal = query
            .chars()
            .all(|c| matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'));
        let empty = query.is_empty();
        let contains = move |text: &str| {
            if literal {
                text.contains(&query)
            } else {
                text.to_lowercase().contains(&query)
            }
        };
        move |t| {
            self.list.is_none_or(|l| l == t.list)
                && (!self.star || t.star)
                && (!self.week || t.due.is_some_and(|d| day(d) < day(at) + 7))
                && self.due_range.is_none_or(|range| range.covers(t.due))
                && self
                    .created_range
                    .is_none_or(|range| range.covers(t.created))
                && (self.tag.is_empty() || t.tags.contains(&self.tag))
                && (empty
                    || contains(&t.title)
                    || contains(&t.notes)
                    || t.tags.iter().any(|tag| contains(tag)))
        }
    }
}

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
                if rows.get(&id).is_none_or(|r| r.ready) {
                    first.get_or_insert(id);
                    blocks += 1;
                }
            }
            let row = rows.get_mut(&t.id).unwrap();
            row.blocks = blocks;
            row.first = first;
            if blocks == 1
                && t.start.is_none_or(|s| s <= at)
                && let Some(parent) = first.and_then(|id| rows.get_mut(&id))
            {
                parent.unlocks += 1;
            }
        }
        for t in &self.tasks {
            // Only an active task with unmet dependencies or a future start
            // can change readiness. Inactive rows never receive unlocks.
            let started = t.start.is_none_or(|s| s <= at);
            if !t.active() || (t.deps.is_empty() && started) {
                continue;
            }
            let row = rows.get_mut(&t.id).unwrap();
            row.ready = row.blocks == 0 && started;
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

    /// Reuse the row summaries computed for this exact board and minute.
    pub fn with_status<'a>(&'a self, at: i64, rows: &'a HashMap<u64, TaskStatus>) -> Lookup<'a> {
        Lookup {
            status: Some(rows),
            ..Lookup::new(self, at)
        }
    }

    pub fn counts(&self, at: i64) -> HashMap<View, usize> {
        Lookup::new(self, at).counts()
    }

    /// IDs are grouped first, then ordered within each group. Equal keys preserve drag order.
    pub fn ids(&self, view: View, sort: Sort, filter: &Filter, at: i64) -> Vec<u64> {
        Lookup::new(self, at)
            .ordered(view, sort, filter)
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
        Lookup::new(self, at).groups(view, sort, filter)
    }

    /// Supplemental rows only. Keep the primary query, its counts, the
    /// calendar and batch commands independent of the completion history.
    pub fn list_completions(
        &self,
        view: View,
        filter: &Filter,
        smart: Option<u64>,
        at: i64,
    ) -> Vec<u64> {
        if matches!(view, View::Wait | View::Done | View::Trash) {
            return Vec::new();
        }
        let smart = match smart {
            Some(id) => {
                let Some(list) = self.smart_lists.iter().find(|l| l.id == id) else {
                    return Vec::new();
                };
                Some(list.completion_matcher())
            }
            None => None,
        };
        let today_only = matches!(view, View::Next | View::Today) || smart.is_some();
        let matches = filter.predicate(at);
        let mut finished = self
            .tasks
            .iter()
            .filter_map(|t| {
                let done = t.done?;
                (t.trash.is_none()
                    && !t.skipped
                    && (view != View::Inbox || t.list == 0)
                    && (!today_only || day(done) == day(at))
                    && matches(t)
                    && smart.as_ref().is_none_or(|accept| accept(t, done)))
                .then_some((done, t.id))
            })
            .collect::<Vec<_>>();
        finished.sort_by_key(|&(done, _)| Reverse(done));
        finished.into_iter().map(|(_, id)| id).collect()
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

/// Per-query access to a snapshot. Unfiltered lists need neither a second
/// task map nor list names. Build each fallback only when first requested.
pub struct Lookup<'a> {
    board: &'a Board,
    at: i64,
    status: Option<&'a HashMap<u64, TaskStatus>>,
    tasks: OnceCell<HashMap<u64, &'a Task>>,
    lists: OnceCell<HashMap<u64, (usize, &'a str)>>,
}

impl<'a> Lookup<'a> {
    pub(super) fn new(board: &'a Board, at: i64) -> Self {
        Self {
            board,
            at,
            status: None,
            tasks: OnceCell::new(),
            lists: OnceCell::new(),
        }
    }

    pub fn counts(&self) -> HashMap<View, usize> {
        let mut n = [0usize; 7];
        for t in &self.board.tasks {
            if t.trash.is_some() {
                n[6] += 1;
            } else if t.done.is_some() {
                n[5] += 1;
            } else {
                n[0] += usize::from(self.ready(t));
                n[1] += usize::from(today(t, self.at));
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

    pub fn groups(&self, view: View, sort: Sort, filter: &Filter) -> Vec<(String, Vec<u64>)> {
        let rows = self.ordered(view, sort, filter);
        rows.chunk_by(|a, b| a.0 == b.0)
            .map(|group| (group[0].1.to_owned(), group.iter().map(|r| r.2).collect()))
            .collect()
    }

    fn ordered(&self, view: View, sort: Sort, filter: &Filter) -> Vec<(usize, &str, u64)> {
        let matches = filter.predicate(self.at);
        let mut rows = self
            .board
            .tasks
            .iter()
            .filter(|t| self.matches(t, view) && matches(t))
            .map(|t| {
                let secondary = match view {
                    View::Trash => -t.trash.unwrap_or_default(),
                    View::Done => -t.done.unwrap_or_default(),
                    _ if sort == Sort::Manual => 0,
                    _ => t.due.unwrap_or(i64::MAX),
                };
                let (key, label) = self.bucket(t, view, sort);
                (key, label, t.id, secondary)
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| (r.0, r.3));
        rows.into_iter().map(|(g, l, id, _)| (g, l, id)).collect()
    }

    pub(super) fn task(&self, id: u64) -> Option<&'a Task> {
        self.tasks
            .get_or_init(|| self.board.tasks.iter().map(|t| (t.id, t)).collect())
            .get(&id)
            .copied()
    }

    fn blocked(&self, t: &Task) -> bool {
        if t.deps.is_empty() {
            return false;
        }
        if let Some(row) = self.status.and_then(|rows| rows.get(&t.id)) {
            return row.blocks != 0;
        }
        t.deps
            .iter()
            .any(|&id| self.task(id).is_none_or(Task::active))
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
            || {
                self.lists
                    .get_or_init(|| {
                        self.board
                            .lists
                            .iter()
                            .enumerate()
                            .map(|(i, l)| (l.id, (i + 1, l.name.as_str())))
                            .collect()
                    })
                    .get(&t.list)
                    .copied()
            },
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
    use crate::todo::{Criterion, DateRange, Rule, SmartList};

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
    fn list_history_is_newest_first_scoped_and_separate_from_open_tasks() {
        let mut b = rows();
        let list = b.add_list("项目", 2).unwrap();
        for id in [1, 2, 5, 6, 7] {
            b.get_mut(id).unwrap().list = list;
        }
        b.get_mut(5).unwrap().done = Some(3);
        b.get_mut(5).unwrap().skipped = true;
        b.get_mut(7).unwrap().done = Some(4);
        b.complete(1, 10).unwrap();
        b.complete(2, 11).unwrap();
        b.complete(8, 1440).unwrap();
        let all = Filter::default();
        let own = Filter {
            list: Some(list),
            ..Default::default()
        };
        assert_eq!(b.list_completions(View::All, &own, None, 1440), [2, 1, 6]);
        assert_eq!(b.list_completions(View::Inbox, &all, None, 1440), [8]);
        assert_eq!(
            b.list_completions(View::All, &all, None, 1440),
            [8, 2, 1, 6]
        );
        for v in [View::Next, View::Today] {
            assert_eq!(b.list_completions(v, &all, None, 1439), [2, 1, 6]);
            assert_eq!(b.list_completions(v, &all, None, 1440), [8]);
            assert!(b.list_completions(v, &own, None, 1440).is_empty());
        }
        for v in [View::Wait, View::Done, View::Trash] {
            assert!(b.list_completions(v, &all, None, 1440).is_empty());
        }
        // The global archive still contains skipped occurrences.
        assert_eq!(b.ids(View::Done, Sort::Due, &all, 1440), [8, 2, 1, 6, 5]);
        assert_eq!(b.counts(1440)[&View::All], 2);
        b.reopen(1).unwrap();
        assert_eq!(b.list_completions(View::All, &own, None, 1440), [2, 6]);
        assert_eq!(b.ids(View::All, Sort::Manual, &own, 1440), [1]);
        b.remove_list(list).unwrap();
        assert_eq!(b.list_completions(View::Inbox, &all, None, 1440), [8, 2, 6]);
    }

    #[test]
    fn completion_group_obeys_the_same_combined_filters_as_the_open_list() {
        let mut b = rows();
        let t = b.get_mut(1).unwrap();
        t.notes = "Review notes".into();
        t.tags.push("QA".into());
        t.created = Some(-10);
        t.star = true;
        let filter = Filter {
            list: Some(0),
            star: true,
            week: true,
            query: "  REVIEW ".into(),
            tag: "QA".into(),
            due_range: Some(DateRange::between(0, 7)),
            created_range: Some(DateRange::between(-1, -1)),
            ..Default::default()
        };
        assert_eq!(b.ids(View::All, Sort::Due, &filter, 25), [1]);
        b.complete(1, 25).unwrap();
        assert_eq!(b.list_completions(View::All, &filter, None, 25), [1]);
        let original = b.get(1).unwrap().clone();
        let mismatches: [fn(&mut Task); 7] = [
            |t| t.list = 99,
            |t| t.star = false,
            |t| t.notes.clear(),
            |t| t.tags.clear(),
            |t| t.created = None,
            |t| t.due = Some(-1),
            |t| t.due = Some(7 * 1440),
        ];
        for change in mismatches {
            change(b.get_mut(1).unwrap());
            assert!(b.list_completions(View::All, &filter, None, 25).is_empty());
            *b.get_mut(1).unwrap() = original.clone();
        }
    }

    #[test]
    fn smart_history_only_matches_todays_completions_without_changing_live_membership() {
        let mut b = rows();
        let smart = b
            .save_smart(SmartList {
                name: "可做且未过期".into(),
                rules: vec![
                    Rule {
                        kind: Criterion::Ready,
                        exclude: false,
                    },
                    Rule {
                        kind: Criterion::Overdue,
                        exclude: true,
                    },
                ],
                query: "任务 1".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(b.smart_index(9, &b.statuses(9)).count(smart), 1);
        b.complete(1, 9).unwrap();
        assert_eq!(b.smart_index(15, &b.statuses(15)).count(smart), 0);
        let history =
            |b: &Board, at| b.list_completions(View::All, &Filter::default(), Some(smart), at);
        assert_eq!(history(&b, 15), [1]);
        assert!(history(&b, 1440).is_empty());
        b.smart_lists[0].rules[0].kind = Criterion::Waiting;
        assert!(history(&b, 15).is_empty());
        b.remove_smart(smart).unwrap();
        assert!(history(&b, 15).is_empty());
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
    fn independent_parents_keep_unlocks_only_after_their_start_and_while_active() {
        let mut board = Board::default();
        board.tasks.push(Task { id: 2, deps: vec![1], ..Default::default() });
        board.tasks.push(Task { id: 1, start: Some(10), ..Default::default() });
        let early = board.statuses(9);
        assert!(!early[&1].ready && early[&1].unlocks == 0 && !early[&2].ready);
        let due = board.statuses(10);
        assert!(due[&1].ready && due[&1].unlocks == 1 && !due[&2].ready);
        board.tasks[1].done = Some(11);
        let done = board.statuses(11);
        assert_eq!(done[&1], TaskStatus::default());
        assert!(done[&2].ready);
        board.tasks[1].done = None;
        board.tasks[1].trash = Some(12);
        let trash = board.statuses(12);
        assert_eq!(trash[&1], TaskStatus::default());
        assert!(trash[&2].ready);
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
    fn indexed_groups_match_fresh_queries_after_reorder_minute_and_restore() {
        let mut b = rows();
        b.tasks[2].deps.clear();
        b.tasks[4].deps = vec![900]; // dangling link must not unlock a task
        let list = b.add_list("项目", 1).unwrap();
        b.tasks[0].list = list;
        for at in [11, 12, 1440, 11] {
            b.tasks.rotate_left(1);
            let cached = b.statuses(at);
            let query = b.with_status(at, &cached);
            assert_eq!(query.counts(), b.counts(at));
            for (view, _) in b.counts(at) {
                for sort in [Sort::Manual, Sort::Due, Sort::Star, Sort::List] {
                    let filter = Filter::default();
                    assert_eq!(
                        query.groups(view, sort, &filter),
                        b.groups(view, sort, &filter, at)
                    );
                }
            }
            assert!(query.tasks.get().is_none());
        }
        let query = Lookup::new(&b, 11);
        query.groups(View::All, Sort::Due, &Filter::default());
        assert!(query.tasks.get().is_none() && query.lists.get().is_none());
    }

    #[test]
    fn keyword_matches_lowercase_semantics_in_active_and_finished_tasks() {
        let mut b = rows();
        for t in &mut b.tasks {
            t.title = "项目A 项目Ｂ İSTANBUL".into();
            t.notes = "确认文档 eXamPle ΟΣ".into();
            t.tags = vec!["标签İ 字段".into()];
        }
        for input in [
            "文档",
            " 项目 ",
            "Example",
            "项目a",
            "标签",
            "i\u{307}st",
            "ΟΣ",
            "不存在",
            "",
        ] {
            let filter = Filter {
                query: input.into(),
                ..Default::default()
            };
            let q = input.trim().to_lowercase();
            let t = &b.tasks[0];
            let yes = [&t.title, &t.notes, &t.tags[0]]
                .iter()
                .any(|s| s.to_lowercase().contains(&q));
            assert_eq!(
                !b.groups(View::All, Sort::Due, &filter, 11).is_empty(),
                yes,
                "{input}"
            );
            assert_eq!(
                !b.list_completions(View::All, &filter, None, 11).is_empty(),
                yes,
                "{input}"
            );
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
