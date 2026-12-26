//! The original single reminder remains readable on v1 boards. Additional
//! reminders use the same local civil minutes and the same (task, minute)
//! receipt identity. Relative schedules are evaluated against the deadline.
use super::{Task, clock::DAYS, day};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_REMINDERS: usize = 10;
pub const MAX_ADVANCE: u32 = 365 * 1440;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AlarmTime {
    Fixed(i64),
    BeforeDue(u32),
}

impl AlarmTime {
    pub fn scheduled(self, due: Option<i64>) -> Option<i64> {
        match self {
            Self::Fixed(m) => Some(m),
            Self::BeforeDue(n) => due.and_then(|d| d.checked_sub(i64::from(n))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alarm {
    pub when: AlarmTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snoozed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notified: Option<i64>,
}

impl Alarm {
    pub fn new(when: AlarmTime) -> Self {
        Self {
            when,
            snoozed: None,
            notified: None,
        }
    }
    pub fn effective(&self, due: Option<i64>) -> Option<i64> {
        self.when.scheduled(due).map(|m| self.snoozed.unwrap_or(m))
    }
    pub fn delivered(&self) -> Option<i64> {
        self.notified
    }
    pub fn postponed(&self) -> bool {
        self.snoozed.is_some()
    }
}

impl Task {
    pub fn alarm_count(&self) -> usize {
        self.alarms.len() + usize::from(self.remind.is_some())
    }

    /// All active schedules, including those delivered in a preceding run.
    /// An advance rule with no due date is paused, never converted to a
    /// fixed date. Its offset becomes effective again when a date is set.
    pub fn reminders(&self) -> impl Iterator<Item = (i64, bool)> + '_ {
        self.remind
            .into_iter()
            .map(|m| (m, self.notified == Some(m)))
            .chain(
                self.alarms
                    .iter()
                    .filter_map(|a| a.effective(self.due).map(|m| (m, a.notified == Some(m)))),
            )
    }

    pub fn pending_reminders(&self) -> impl Iterator<Item = i64> + '_ {
        self.reminders()
            .filter_map(|(m, delivered)| (!delivered).then_some(m))
    }

    pub(super) fn first_schedule(&self) -> Option<i64> {
        self.scheduled_reminder()
            .into_iter()
            .chain(
                self.alarms
                    .iter()
                    .filter_map(|a| a.when.scheduled(self.due)),
            )
            .min()
    }

    pub(super) fn validate_alarms(&self) -> Result<(), String> {
        if self.alarms.is_empty() {
            return Ok(());
        }
        if self.alarm_count() > MAX_REMINDERS {
            return Err("每项任务最多设置 10 个提醒。".into());
        }
        let mut seen = HashSet::new();
        if let Some(m) = self.scheduled_reminder() {
            seen.insert(AlarmTime::Fixed(m));
        }
        for a in &self.alarms {
            if !seen.insert(a.when) {
                return Err("该提醒时间已存在。".into());
            }
            if matches!(a.when,AlarmTime::BeforeDue(n) if n>MAX_ADVANCE) {
                return Err("提前时间不能超过 365 天。".into());
            }
            let scheduled = a.when.scheduled(self.due);
            if scheduled.is_some_and(|m| !DAYS.contains(&day(m)))
                || a.snoozed.is_some_and(|m| {
                    !DAYS.contains(&day(m)) || scheduled.is_none_or(|v| m < v.saturating_add(10))
                })
                || a.notified.is_some_and(|m| a.effective(self.due) != Some(m))
            {
                return Err("提醒时间无效或超出可用日期范围。".into());
            }
        }
        Ok(())
    }

    /// A notification summarizes all elapsed times for one task. Snooze the
    /// elapsed group together, keeping later reminders and recurrence intact.
    pub fn snooze(&mut self, at: i64) {
        if !self.active() {
            return;
        }
        let next = at.saturating_add(10);
        if let Some(m) = self.remind.filter(|&m| m <= at) {
            self.snoozed_from.get_or_insert(m);
            self.remind = Some(next);
            self.notified = None;
        }
        for a in &mut self.alarms {
            if a.effective(self.due).is_some_and(|m| m <= at) {
                a.snoozed = Some(next);
                a.notified = None;
            }
        }
    }

    pub(super) fn receipts(&self) -> impl Iterator<Item = i64> + '_ {
        self.reminders()
            .filter_map(|(m, delivered)| delivered.then_some(m))
            .chain(self.snoozed_from)
            .chain(
                self.alarms
                    .iter()
                    .filter(|a| a.snoozed.is_some())
                    .filter_map(|a| a.when.scheduled(self.due)),
            )
    }

    /// Preserve a matching snapshot claim on undo, or merge an OS receipt
    /// into today's schedule. Never acknowledge a later unrelated minute.
    pub(super) fn acknowledge(&mut self, received: &HashSet<(u64, i64)>) {
        if let Some(m) = self.remind.filter(|&m| received.contains(&(self.id, m))) {
            self.notified = Some(m);
        }
        for a in &mut self.alarms {
            if let Some(m) = a
                .effective(self.due)
                .filter(|&m| received.contains(&(self.id, m)))
            {
                a.notified = Some(m);
            }
        }
    }

    pub(super) fn align_receipts(&mut self, current: &Task) {
        self.notified = current.receipt_for(self.remind);
        if self.alarms.is_empty() && current.alarms.is_empty() {
            return;
        }
        let got = |m: &i64| current.receipts().any(|v| v == *m);
        self.notified = self.remind.filter(got);
        for a in &mut self.alarms {
            if self.due != current.due && matches!(a.when, AlarmTime::BeforeDue(_)) {
                a.snoozed = None;
            }
            a.notified = a.effective(self.due).filter(got);
        }
    }

    pub(super) fn reschedule_deadline(&mut self, due: Option<i64>) {
        if due == self.due {
            return;
        }
        if !self.alarms.is_empty() {
            let claims = self.receipts().collect::<Vec<_>>();
            for a in &mut self.alarms {
                if let AlarmTime::BeforeDue(_) = a.when {
                    a.snoozed = None;
                    a.notified = a.effective(due).filter(|m| claims.contains(m));
                }
            }
        }
        self.due = due;
    }

    pub(super) fn reset_alarms(&mut self, delta: i64) {
        self.remind = self.scheduled_reminder().map(|m| m.saturating_add(delta));
        self.snoozed_from = None;
        self.notified = None;
        for a in &mut self.alarms {
            if let AlarmTime::Fixed(m) = &mut a.when {
                *m = m.saturating_add(delta);
            }
            a.snoozed = None;
            a.notified = None;
        }
    }

    pub(super) fn same_except_receipts(&self, other: &Self) -> bool {
        if self.notified == other.notified
            && self
                .alarms
                .iter()
                .zip(&other.alarms)
                .all(|(a, b)| a.notified == b.notified)
        {
            return self == other;
        }
        let mut comparable = self.clone();
        comparable.notified = other.notified;
        for (a, b) in comparable.alarms.iter_mut().zip(&other.alarms) {
            a.notified = b.notified;
        }
        comparable == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::{Board, Bulk, Repeat, repeat};
    fn task() -> Task {
        Task {
            id: 1,
            title: "deadlines".into(),
            due: Some(900),
            remind: Some(800),
            repeat: Some(Repeat::Daily),
            alarms: vec![
                Alarm::new(AlarmTime::BeforeDue(200)),
                Alarm::new(AlarmTime::Fixed(850)),
                Alarm::new(AlarmTime::BeforeDue(0)),
            ],
            ..Default::default()
        }
    }
    fn board() -> Board {
        Board {
            tasks: vec![task()],
            high_water: 1,
            ..Default::default()
        }
    }

    #[test]
    fn advance_is_dynamic_and_canceling_a_deadline_only_pauses_offsets() {
        let mut b = board();
        let mut t = task();
        t.due = Some(1000);
        b.replace(t).unwrap();
        assert_eq!(b.next_reminder(), Some(800));
        assert_eq!(b.due_reminders(810), [1]);
        b.tasks[0].acknowledge(&HashSet::from([(1, 800)]));
        assert_eq!(b.next_reminder(), Some(850));
        b.batch(&[1], Bulk::Due(None), 0).unwrap();
        assert_eq!(
            b.tasks[0].reminders().collect::<Vec<_>>(),
            [(800, true), (850, false)]
        );
        b.batch(&[1], Bulk::Due(Some(920)), 0).unwrap();
        assert_eq!(b.next_reminder(), Some(720));
        assert_eq!(b.tasks[0].alarm_count(), 4);
    }
    #[test]
    fn snooze_groups_elapsed_times_and_repeat_uses_the_original_clock() {
        let mut t = task();
        t.snooze(801);
        assert_eq!(
            t.pending_reminders().collect::<Vec<_>>(),
            [811, 811, 850, 900]
        );
        t.snooze(812);
        let next = repeat::successor(&t, 900, 2, false).unwrap();
        assert_eq!(
            next.pending_reminders().collect::<Vec<_>>(),
            [2240, 2140, 2290, 2340]
        );
        assert!(
            next.alarms
                .iter()
                .all(|a| !a.postponed() && a.delivered().is_none())
        );
        let mut b = board();
        b.replace(t).unwrap();
        let mut updated = b.tasks[0].clone();
        updated.due = Some(1100);
        b.replace(updated).unwrap();
        assert_eq!(
            b.tasks[0].pending_reminders().collect::<Vec<_>>(),
            [822, 900, 850, 1100]
        );
    }

    #[test]
    fn receipts_merge_across_undo_and_stale_edits_without_silencing_new_times() {
        let mut b = board();
        let before = b.clone();
        b.tasks[0].acknowledge(&HashSet::from([(1, 700), (1, 850)]));
        assert!(b.same_content(&before));
        let mut edit = task();
        edit.title = "changed".into();
        b.replace(edit).unwrap();
        assert_eq!(b.next_reminder(), Some(800));
        b.undo_from(&before);
        assert_eq!(b.next_reminder(), Some(800));
        let mut edit = task();
        edit.due = Some(901);
        b.replace(edit).unwrap();
        assert_eq!(b.next_reminder(), Some(701));
        assert_eq!(b.tasks[0].alarms[1].delivered(), Some(850));
        let mut original = board();
        original.tasks[0].snooze(810);
        original.undo_from(&before);
        assert_eq!(original.next_reminder(), Some(850));
    }

    #[test]
    fn reject_duplicate_or_invalid_rules_and_restore_a_failed_batch() {
        let mut b = board();
        let mut t = task();
        t.alarms.push(Alarm::new(AlarmTime::Fixed(800)));
        assert!(b.replace(t).is_err());
        let mut t = task();
        t.alarms
            .push(Alarm::new(AlarmTime::BeforeDue(MAX_ADVANCE + 1)));
        assert!(b.replace(t).is_err());
        let mut t = task();
        t.alarms
            .extend((1..=MAX_REMINDERS as i64).map(|m| Alarm::new(AlarmTime::Fixed(m))));
        assert!(b.replace(t).is_err());
        b.tasks[0].snooze(710);
        let before = b.clone();
        assert!(b.batch(&[1], Bulk::Due(Some(-25567 * 1440)), 1).is_err());
        assert_eq!(b, before);
        assert_eq!(
            serde_json::from_str::<Board>(&serde_json::to_string(&b).unwrap()).unwrap(),
            b
        );
        let legacy = serde_json::to_string(&Task::default()).unwrap();
        assert!(!legacy.contains("alarms"));
        assert!(
            serde_json::from_str::<Task>(&legacy)
                .unwrap()
                .alarms
                .is_empty()
        );
    }
}
