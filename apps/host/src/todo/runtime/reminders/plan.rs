//! A scan sees one complete board. Keep its file identity, active IDs and
//! times, and at most one explicitly visible title for shell delivery.
use crate::{
    todo::{self, Board, Task},
    usage::time,
};
use platform_win::locale::pick;
use std::{collections::HashSet, time::Duration};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::TzSpecificLocalTimeToSystemTime};

pub(super) type Receipt = (u64, i64);

pub(super) struct Plan {
    pub all: Vec<Receipt>,
    pub due: Vec<Receipt>,
    pub next: Option<i64>,
    pub publication: Option<todo::store::Publication>,
    title: Option<String>,
    waiting: bool,
    task_count: usize,
}

impl Plan {
    pub(super) fn inspect(board: &Board, now: i64) -> Self {
        let mut all = Vec::new();
        let mut due = Vec::new();
        let mut first: Option<&Task> = None;
        let mut next: Option<i64> = None;
        let mut task_count = 0;
        for task in board.tasks.iter().filter(|task| task.active()) {
            let mut latest = None;
            let start = due.len();
            for (time, delivered) in task.reminders() {
                if time <= now {
                    latest = Some(latest.map_or(time, |v: i64| v.max(time)));
                    if !delivered && !due[start..].contains(&(task.id, time)) {
                        due.push((task.id, time));
                    }
                } else if !delivered {
                    next = Some(next.map_or(time, |n| n.min(time)));
                }
            }
            if let Some(m) = latest {
                all.push((task.id, m));
            }
            if due.len() > start {
                first.get_or_insert(task);
                task_count += 1;
            }
        }
        all.sort_by_key(|&(_, time)| std::cmp::Reverse(time));
        due.sort_by_key(|&(_, time)| time);
        let one = first.filter(|_| task_count == 1);
        let title = one.filter(|_| !board.hide_title).map(|task| {
            // Reserve room for the action or waiting hint in szInfo.
            let mut chars = task.title.chars();
            let mut title = chars.by_ref().take(72).collect::<String>();
            if chars.next().is_some() {
                title.push('…');
            }
            title
        });
        let waiting = one.is_some_and(|task| !board.ready(task.id, now));
        Self {
            all,
            due,
            next,
            publication: None,
            title,
            waiting,
            task_count,
        }
    }

    pub fn text(&self) -> String {
        let count = self.task_count;
        if count > 1 {
            return platform_win::tr_format!(
                "{count} 项待办到了提醒时间，点击查看",
                "{count} task reminders. Click to review.",
                "有 {count} 項待辦到了提醒時間，點選查看"
            );
        }
        let hint = if self.waiting {
            pick(
                "仍在等待，点击查看原因",
                "Waiting. Click to see why.",
                "仍在等待，點選查看原因",
            )
        } else {
            pick(
                "点击查看、完成或稍后提醒",
                "Click to view, complete or snooze.",
                "點選查看、完成或稍後提醒",
            )
        };
        match &self.title {
            Some(title) => format!("{title}\n{hint}"),
            None => hint.to_owned(),
        }
    }
}

/// The shell already accepted these reminders. A concurrent completion or
/// move to trash must keep its receipt in case the user restores the task.
/// Never recreate a removed task or acknowledge a changed schedule.
pub(super) fn acknowledge(board: &mut Board, sent: &[Receipt]) {
    let times = sent.iter().copied().collect::<HashSet<_>>();
    for task in &mut board.tasks {
        task.acknowledge(&times);
    }
}

pub(super) fn read(sent: &[Receipt]) -> Result<Plan, ()> {
    if !sent.is_empty() {
        let updated = todo::update(|board| {
            acknowledge(board, sent);
            Ok(Plan::inspect(board, todo::now()))
        })
        .map_err(|_| ())?;
        if updated.due.is_empty() {
            return Ok(updated);
        }
        // A second batch fell due during the receipt write. It belongs to
        // the newly committed file, never the version that was just replaced.
    }
    let (board, publication) = todo::store::reminder_snapshot().map_err(|_| ())?;
    let mut plan = Plan::inspect(&board, todo::now());
    plan.publication = publication;
    Ok(plan)
}

/// Windows accepts timers of at most USER_TIMER_MAXIMUM milliseconds.
/// Bound wall-clock waits by the corresponding system-time deadline, so a
/// spring time change does not delay a valid local reminder by one hour.
pub(super) fn delay(minute: i64) -> Duration {
    let epoch = time::now_epoch();
    let (y, m, d, h, min, s) = time::zoned_parts(epoch, time::TimeZone::Local);
    let now = time::days_from_civil(y, m, d).unwrap_or_default() * 1440
        + i64::from(h) * 60
        + i64::from(min);
    let (y, m, d) = time::civil_from_days(minute.div_euclid(1440));
    let local = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (minute.rem_euclid(1440) / 60) as u16,
        wMinute: minute.rem_euclid(60) as u16,
        ..Default::default()
    };
    let mut utc = SYSTEMTIME::default();
    let gap = (unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, &mut utc) } != 0)
        .then(|| time::days_from_civil(utc.wYear.into(), utc.wMonth.into(), utc.wDay.into()))
        .flatten()
        .map(|day| {
            day * 86_400 + i64::from(utc.wHour) * 3600 + i64::from(utc.wMinute) * 60 - epoch
        });
    bounded_delay(minute - now, s, gap)
}

fn bounded_delay(minutes: i64, second: u16, gap: Option<i64>) -> Duration {
    let local = minutes.saturating_mul(60).saturating_sub(second.into());
    let seconds = gap.filter(|&v| v > 0).map_or(local, |s| s.min(local));
    Duration::from_millis(seconds.saturating_mul(1000).clamp(1, i32::MAX.into()) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, at: i64) -> Task {
        Task {
            id,
            title: format!("私密任务{id}"),
            remind: Some(at),
            ..Default::default()
        }
    }

    #[test]
    fn one_notification_per_task_claims_every_elapsed_minute_only_once() {
        use crate::todo::{Alarm, AlarmTime};
        let mut b = Board::default();
        let mut t = item(1, 100);
        t.due = Some(120);
        t.alarms = vec![
            Alarm::new(AlarmTime::BeforeDue(20)),
            Alarm::new(AlarmTime::BeforeDue(30)),
            Alarm::new(AlarmTime::Fixed(150)),
        ];
        b.tasks.push(t);
        let plan = Plan::inspect(&b, 120);
        assert_eq!(plan.all, [(1, 100)]);
        assert_eq!(plan.due, [(1, 90), (1, 100)]);
        assert_eq!(plan.next, Some(150));
        assert_eq!(plan.task_count, 1);
        assert!(plan.text().contains("私密任务1"));
        acknowledge(&mut b, &plan.due);
        assert!(Plan::inspect(&b, 121).due.is_empty());
        assert_eq!(Plan::inspect(&b, 150).due, [(1, 150)]);
        let mut changed = b.tasks[0].clone();
        changed.due = Some(135);
        b.replace(changed).unwrap();
        acknowledge(&mut b, &plan.due);
        assert_eq!(Plan::inspect(&b, 120).due, [(1, 105), (1, 115)]);
    }

    #[test]
    fn catch_up_sends_one_summary_and_keeps_only_the_nearest_future_wake() {
        let mut b = Board {
            tasks: vec![
                item(1, 100),
                item(2, 110),
                item(3, 80),
                item(4, 90),
                item(5, 106),
                item(6, 95),
            ],
            ..Default::default()
        };
        b.tasks[3].done = Some(99);
        b.tasks[5].trash = Some(99);
        let plan = Plan::inspect(&b, 100);
        assert_eq!(plan.due, [(3, 80), (1, 100)]);
        assert_eq!(plan.next, Some(106));
        assert!(!plan.text().contains("私密任务"));
        assert!(plan.text().contains('2'));
        acknowledge(&mut b, &plan.due);
        let restarted = Plan::inspect(&b, 105);
        assert!(restarted.due.is_empty());
        assert_eq!(restarted.all, [(1, 100), (3, 80)]);
        assert_eq!(restarted.next, Some(106));
    }

    #[test]
    fn waiting_notice_never_discloses_a_predecessor_and_respects_hidden_titles() {
        let mut b = Board::default();
        b.tasks.push(item(1, 100));
        b.tasks.push(item(2, 200));
        b.tasks[0].deps.push(2);
        let visible = Plan::inspect(&b, 100);
        assert!(visible.waiting);
        assert!(visible.text().contains("私密任务1"));
        assert!(!visible.text().contains("私密任务2"));
        b.hide_title = true;
        let private = Plan::inspect(&b, 100);
        assert!(private.waiting && private.title.is_none());
        assert!(!private.text().contains("私密"));
    }

    #[test]
    fn delayed_receipts_survive_restore_without_silencing_a_new_schedule() {
        let mut b = Board {
            tasks: (1..=6).map(|id| item(id, 100)).collect(),
            ..Default::default()
        };
        let delivered = Plan::inspect(&b, 100).due;
        b.tasks[0].remind = Some(110);
        b.tasks[1].done = Some(101);
        b.tasks[2].trash = Some(102);
        b.tasks[3].remind = None;
        b.tasks.pop();
        acknowledge(&mut b, &delivered);
        assert_eq!(b.tasks.len(), 5);
        assert_eq!(b.tasks[0].notified, None);
        assert_eq!(b.tasks[1].done, Some(101));
        assert_eq!(b.tasks[1].notified, Some(100));
        assert_eq!(b.tasks[2].trash, Some(102));
        assert_eq!(b.tasks[2].notified, Some(100));
        assert_eq!(b.tasks[3].notified, None);
        assert_eq!(b.tasks[4].notified, Some(100));
        b.tasks[1].done = None;
        b.tasks[2].trash = None;
        assert_eq!(Plan::inspect(&b, 110).due, [(1, 110)]);
    }

    #[test]
    fn nearest_minute_alignment_survives_wake_and_clock_discontinuities() {
        assert_eq!(bounded_delay(1, 59, None), Duration::from_secs(1));
        assert_eq!(bounded_delay(5, 15, None), Duration::from_secs(285));
        assert_eq!(bounded_delay(-2, 0, Some(10)), Duration::from_millis(1));
        assert_eq!(bounded_delay(90, 0, Some(1800)), Duration::from_secs(1800));
        assert_eq!(bounded_delay(30, 0, Some(5400)), Duration::from_secs(1800));
        assert_eq!(
            bounded_delay(i64::MAX, 0, None).as_millis(),
            i32::MAX as u128
        );
    }
}
