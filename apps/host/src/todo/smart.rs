//! Live views over unfinished tasks. Rules never copy tasks or change ownership.
//! Build a compact membership mask once per board/clock change. Filtering,
//! opening a list and reading its count are then independent of rule cost.
use super::{Board, Task, TaskStatus, day, validate::single};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const LIMIT: usize = u32::BITS as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Criterion {
    Starred,
    Ready,
    Waiting,
    HasReminder,
    Recurring,
    HasDependencies,
    PlannedToday,
    PastPlan,
    Unplanned,
    DueToday,
    DueSoon,
    Overdue,
    NoDeadline,
    HasSteps,
    HasSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub kind: Criterion,
    pub exclude: bool,
}

impl Rule {
    fn matches(&self, t: &Task, ready: bool, at: i64) -> bool {
        let today = day(at);
        let hit = match self.kind {
            Criterion::Starred => t.star,
            Criterion::Ready => ready,
            Criterion::Waiting => !ready,
            Criterion::HasReminder => t.reminders().next().is_some(),
            Criterion::Recurring => t.repeat.is_some(),
            Criterion::HasDependencies => !t.deps.is_empty(),
            Criterion::PlannedToday => t.plan == Some(today),
            Criterion::PastPlan => t.plan.is_some_and(|d| d < today),
            Criterion::Unplanned => t.plan.is_none(),
            Criterion::DueToday => t.due.map(day) == Some(today),
            Criterion::DueSoon => t.due.is_some_and(|d| d >= at && day(d) < today + 7),
            Criterion::Overdue => t.due.is_some_and(|d| d < at),
            Criterion::NoDeadline => t.due.is_none(),
            Criterion::HasSteps => !t.steps.is_empty(),
            Criterion::HasSource => !t.source.is_empty() || t.reference.is_some(),
        };
        hit != self.exclude
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmartList {
    pub id: u64,
    pub name: String,
    pub any: bool,
    pub rules: Vec<Rule>,
    pub list: Option<u64>,
    pub tag: String,
    pub query: String,
}

impl SmartList {
    fn check(&self, b: &Board) -> Result<(), String> {
        if !single(&self.name, 48) {
            return Err("智能清单名称需为 1 到 48 个字符。".into());
        }
        if self.rules.is_empty()
            && self.list.is_none()
            && self.tag.is_empty()
            && self.query.is_empty()
        {
            return Err("请至少设置一个智能清单条件。".into());
        }
        if self
            .list
            .is_some_and(|id| id != 0 && !b.lists.iter().any(|l| l.id == id))
        {
            return Err("所属清单已不存在。".into());
        }
        let mut kinds = HashSet::new();
        if self.rules.iter().any(|r| !kinds.insert(r.kind))
            || (!self.tag.is_empty() && !single(&self.tag, 64))
            || (!self.query.is_empty() && !single(&self.query, 180))
        {
            return Err("智能清单条件重复或无效，请检查标签和关键词。".into());
        }
        Ok(())
    }

    // Return early once one clause decides the result. Text is folded at
    // most once per task even if several lists have keyword conditions.
    fn matches(
        &self,
        t: &Task,
        ready: bool,
        at: i64,
        query: &str,
        text: &mut Option<String>,
    ) -> bool {
        if self
            .rules
            .iter()
            .any(|r| r.matches(t, ready, at) == self.any)
            || self.list.is_some_and(|id| (id == t.list) == self.any)
            || (!self.tag.is_empty() && (t.tags.contains(&self.tag) == self.any))
        {
            return self.any;
        }
        if !query.is_empty() {
            let corpus = text.get_or_insert_with(|| {
                let mut s = t.title.to_lowercase();
                for value in std::iter::once(&t.notes).chain(&t.tags) {
                    s.push('\n');
                    s.push_str(&value.to_lowercase());
                }
                s
            });
            return corpus.contains(query);
        }
        !self.any
    }

    // A checked task had to be ready to finish. Evaluate time rules at
    // completion using the current task fields, without adding finished
    // rows to the live membership masks or counting a skip as a completion.
    pub(super) fn completion_matcher(&self) -> impl Fn(&Task, i64) -> bool {
        let query = self.query.to_lowercase();
        move |t, done| self.matches(t, true, done, &query, &mut None)
    }
}

#[derive(Default)]
pub struct SmartIndex {
    hits: Vec<u32>,
    by_id: HashMap<u64, (u32, usize)>,
}
impl SmartIndex {
    pub fn contains(&self, id: u64, task_index: usize) -> bool {
        self.by_id.get(&id).is_some_and(|(mask, _)| {
            self.hits
                .get(task_index)
                .is_some_and(|bits| bits & mask != 0)
        })
    }
    pub fn count(&self, id: u64) -> usize {
        self.by_id.get(&id).map_or(0, |entry| entry.1)
    }
}

impl Board {
    pub fn smart_index(&self, at: i64, status: &HashMap<u64, TaskStatus>) -> SmartIndex {
        if self.smart_lists.is_empty() {
            return SmartIndex::default();
        }
        let mut hits = vec![0; self.tasks.len()];
        let mut lists = self
            .smart_lists
            .iter()
            .take(LIMIT)
            .enumerate()
            .map(|(i, s)| (s, s.query.to_lowercase(), 1u32 << i, 0usize))
            .collect::<Vec<_>>();
        for (t, bits) in self.tasks.iter().zip(&mut hits) {
            if !t.active() {
                continue;
            }
            let state = status.get(&t.id).copied().unwrap_or_default();
            let mut text = None;
            for (s, q, mask, count) in &mut lists {
                if s.matches(t, state.ready, at, q, &mut text) {
                    *bits |= *mask;
                    *count += 1;
                }
            }
        }
        SmartIndex {
            hits,
            by_id: lists
                .into_iter()
                .map(|(s, _, bit, n)| (s.id, (bit, n)))
                .collect(),
        }
    }

    pub(super) fn check_smart_lists(&self) -> Result<(), String> {
        if self.smart_lists.len() > LIMIT {
            return Err("最多可创建 32 个智能清单。".into());
        }
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for s in &self.smart_lists {
            s.check(self)?;
            if s.id == 0 || !ids.insert(s.id) || !names.insert(s.name.trim().to_lowercase()) {
                return Err("智能清单名称或编号无效、重复。".into());
            }
        }
        Ok(())
    }
    pub fn save_smart(&mut self, mut s: SmartList) -> Result<u64, String> {
        s.name = s.name.trim().into();
        s.query = s.query.trim().into();
        s.tag = s.tag.trim().trim_start_matches('#').trim().into();
        s.check(self)?;
        if self
            .smart_lists
            .iter()
            .any(|l| l.id != s.id && l.name.trim().to_lowercase() == s.name.to_lowercase())
        {
            return Err("这个名称已经用过了".into());
        }
        if s.id == 0 {
            if self.smart_lists.len() >= LIMIT {
                return Err("最多可创建 32 个智能清单。".into());
            }
            s.id = self.next_id()?;
            self.high_water = s.id;
            self.smart_lists.push(s);
            Ok(self.high_water)
        } else {
            let id = s.id;
            *self
                .smart_lists
                .iter_mut()
                .find(|v| v.id == id)
                .ok_or("智能清单已不存在。")? = s;
            Ok(id)
        }
    }
    pub fn remove_smart(&mut self, id: u64) -> Result<(), String> {
        let i = self
            .smart_lists
            .iter()
            .position(|s| s.id == id)
            .ok_or("智能清单已不存在。")?;
        self.smart_lists.remove(i);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: Criterion) -> Rule {
        Rule {
            kind,
            exclude: false,
        }
    }
    fn index(b: &Board, at: i64) -> SmartIndex {
        b.smart_index(at, &b.statuses(at))
    }
    #[test]
    fn smart_membership_tracks_clock_prerequisites_and_text() {
        let mut b = Board::default();
        let l = b.add_list("work", 0).unwrap();
        let root = b
            .add(Task {
                title: "prepare".into(),
                ..Task::default()
            })
            .unwrap();
        let id = b
            .add(Task {
                title: "review".into(),
                tags: vec!["QA".into()],
                notes: "Phase Two".into(),
                deps: vec![root],
                list: l,
                star: true,
                due: Some(2050),
                plan: Some(1),
                ..Task::default()
            })
            .unwrap();
        let a = b
            .save_smart(SmartList {
                name: "work this morning".into(),
                rules: vec![
                    rule(Criterion::PlannedToday),
                    rule(Criterion::Ready),
                    Rule {
                        kind: Criterion::Overdue,
                        exclude: true,
                    },
                ],
                tag: "#QA".into(),
                query: "pHASe".into(),
                list: Some(l),
                ..Default::default()
            })
            .unwrap();
        let alt = b
            .save_smart(SmartList {
                name: "either".into(),
                any: true,
                rules: vec![rule(Criterion::Starred), rule(Criterion::Waiting)],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(index(&b, 1800).count(a), 0);
        assert_eq!(index(&b, 1800).count(alt), 1);
        b.get_mut(root).unwrap().done = Some(1777);
        assert_eq!(index(&b, 1200).count(a), 0);
        assert!(index(&b, 2050).contains(a, 0));
        assert_eq!(index(&b, 2051).count(a), 0);
        assert_eq!(index(&b, 2880).count(a), 0);
        b.remove_list(l).unwrap();
        assert_eq!(b.smart_lists[0].list, Some(0));
        assert_eq!(index(&b, 1800).count(a), 1);
        b.get_mut(id).unwrap().star = false;
        assert_eq!(index(&b, 1800).count(alt), 0);
        b.get_mut(id).unwrap().notes.clear();
        assert_eq!(index(&b, 1800).count(a), 0);
        b.get_mut(id).unwrap().star = true;
        b.get_mut(id).unwrap().trash = Some(1790);
        assert_eq!(index(&b, 1800).count(alt), 0);
    }
    #[test]
    fn smart_lists_round_trip_without_changing_old_boards_or_stealing_ids() {
        let old = serde_json::to_string(&Board::default()).unwrap();
        assert!(!old.contains("smart_lists"));
        let mut b: Board = serde_json::from_str(&old).unwrap();
        let before = b.clone();
        let mut s = SmartList {
            name: "action".into(),
            ..Default::default()
        };
        assert!(b.save_smart(s.clone()).is_err());
        s.rules.push(rule(Criterion::Ready));
        let id = b.save_smart(s.clone()).unwrap();
        assert!(b.save_smart(s.clone()).is_err());
        assert!(!b.same_content(&before));
        s.id = id;
        s.name = "changed".into();
        b.save_smart(s.clone()).unwrap();
        assert_eq!(
            serde_json::from_str::<Board>(&serde_json::to_string(&b).unwrap()).unwrap(),
            b
        );
        let saved = b.clone();
        b.remove_smart(id).unwrap();
        b.undo_from(&saved);
        assert!(b.same_content(&saved));
        b.undo_from(&before);
        let next = b.save_smart(SmartList { id: 0, ..s }).unwrap();
        assert!(next > id);
        b.smart_lists[0].rules.push(rule(Criterion::Ready));
        assert!(b.validate().is_err());
    }
    #[test]
    fn each_list_uses_one_distinct_bit_and_overflow_does_not_mutate_the_board() {
        let mut b = Board::default();
        let task = b
            .add(Task {
                title: "test".into(),
                star: true,
                ..Task::default()
            })
            .unwrap();
        for i in 0..LIMIT {
            let id = b
                .save_smart(SmartList {
                    name: format!("view {i}"),
                    rules: vec![Rule {
                        kind: Criterion::Starred,
                        exclude: i % 2 == 0,
                    }],
                    ..Default::default()
                })
                .unwrap();
            assert!(id > task);
        }
        let old = b.clone();
        let lookup = index(&b, 200);
        for (i, s) in b.smart_lists.iter().enumerate() {
            assert_eq!(lookup.contains(s.id, 0), i % 2 != 0);
        }
        assert!(
            b.save_smart(SmartList {
                name: "overflow".into(),
                query: "test".into(),
                ..Default::default()
            })
            .is_err()
        );
        assert_eq!(b, old);
    }
}
