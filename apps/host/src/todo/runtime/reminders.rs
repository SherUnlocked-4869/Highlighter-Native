//! The tray owns one deadline, not a per-second scan or one thread per task.
//! A change or resume only requests a fresh read. Posted messages can never
//! supply a title, force delivery of a future reminder or mark a task done.
use super::*;
use crate::home;
use crate::todo::store::Publication;
use plan::{Plan, Receipt};
use std::{
    cell::Cell,
    collections::HashSet,
    sync::mpsc::{self, TryRecvError},
    thread::JoinHandle,
    time::{Duration, Instant},
};

mod notice;
mod plan;
pub(crate) use notice::{TEMP_EVENT, TEMP_TIMER, expire, temporary};

pub(crate) const CHECKED: u32 = WM_APP + 159;
pub(crate) const TIMER: usize = 0x5444;
pub(crate) const MENU: usize = 206;
const COALESCE: Duration = Duration::from_millis(100);

struct Job {
    result: mpsc::Receiver<Result<Plan, ()>>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
struct Owner {
    started: bool,
    deadline: Option<Instant>,
    job: Option<Job>,
    changed: bool,
    // Keep receipts in memory until the protected store acknowledges them.
    // A busy writer cannot cause the notification to be submitted twice.
    sent: Vec<Receipt>,
    publication: Option<Publication>,
    latest: Vec<Receipt>,
    shown: Option<Instant>,
    outstanding: Vec<Receipt>,
    failures: usize,
}

thread_local! {
    static OWNER: RefCell<Owner> = RefCell::new(Owner::default());
    static RECEIPT_WRITE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(not(test))]
pub(super) fn acknowledging() -> bool {
    RECEIPT_WRITE.get()
}

fn enabled() -> bool {
    STATE.with(|s| {
        s.try_borrow().is_ok_and(|s| {
            !s.game_mode && s.setup_guard.is_none() && s.change.is_none() && s.tools.is_some()
        })
    })
}

impl Owner {
    fn cancel(&mut self, hwnd: HWND) {
        if self.deadline.take().is_some() {
            unsafe { KillTimer(hwnd, TIMER) };
        }
    }

    fn arm(&mut self, hwnd: HWND, wait: Duration) {
        let at = Instant::now() + wait;
        if self.deadline.is_some_and(|t| t <= at) {
            return;
        }
        let delay = wait.as_millis().clamp(1, i32::MAX as u128) as u32;
        if unsafe { SetTimer(hwnd, TIMER, delay, None) } != 0 {
            self.deadline = Some(at);
        } else {
            self.failures = self.failures.saturating_add(1);
        }
    }

    fn backoff(&mut self) -> Duration {
        // A large backup can keep the data-operation lock for much longer
        // than the first retries. Never lose the pending receipt or stop
        // scheduling future tasks for the rest of the tray's lifetime.
        let delay = match self.failures {
            0 => 3,
            1 => 30,
            2 => 300,
            _ => 900,
        };
        self.failures = self.failures.saturating_add(1);
        Duration::from_secs(delay)
    }

    fn retry(&mut self, hwnd: HWND) {
        let wait = self.backoff();
        self.arm(hwnd, wait);
    }

    fn begin(&mut self, hwnd: HWND) {
        if !self.started || self.job.is_some() {
            return;
        }
        self.cancel(hwnd);
        let sent = self.sent.clone();
        if sent.is_empty() && !enabled() {
            return;
        }
        self.changed = false;
        let (sender, result) = mpsc::sync_channel(1);
        let owner = hwnd as usize;
        let thread = std::thread::Builder::new()
            .name("todo-reminders".into())
            .spawn(move || {
                RECEIPT_WRITE.set(!sent.is_empty());
                let plan = plan::read(&sent);
                if sender.send(plan).is_ok() {
                    unsafe { PostMessageW(owner as HWND, CHECKED, 0, 0) };
                }
            });
        match thread {
            Ok(thread) => {
                self.job = Some(Job { result, thread });
                // A lost posted message or a worker failure must not disable
                // the scheduler for the remaining lifetime of the tray.
                self.arm(hwnd, Duration::from_secs(60));
            }
            Err(_) => self.retry(hwnd),
        }
    }

    fn result(&mut self, hwnd: HWND) -> Option<Plan> {
        let outcome = match self.job.as_ref()?.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(()),
        };
        self.job = None;
        self.cancel(hwnd);
        let Ok(plan) = outcome else {
            self.retry(hwnd);
            return None;
        };
        self.sent.clear();
        self.publication = None;
        if !enabled() {
            return None;
        }
        if self.changed {
            // A newer edit may have removed the reminder or hidden its title.
            self.arm(hwnd, COALESCE);
            return None;
        }
        Some(plan)
    }

    fn replace(&mut self, mut plan: Plan) -> Option<Plan> {
        self.outstanding = std::mem::take(&mut plan.all);
        if !self.latest.is_empty() {
            let outstanding = self.outstanding.iter().copied().collect::<HashSet<_>>();
            self.latest.retain(|item| outstanding.contains(item));
        }
        // A newly delivered, backdated alarm can precede an older receipt.
        // Validate the full (id, minute) set above before counting tasks.
        let mut seen = HashSet::new();
        self.outstanding.retain(|&(id, _)| seen.insert(id));
        (!plan.due.is_empty()).then_some(plan)
    }

    fn delivered(&mut self, due: Vec<Receipt>, now: Instant) {
        // The shell identifies the tray icon, not the individual balloon.
        // Two close deliveries can overlap. Keep both reachable from either
        // callback, with the most recent, still-valid targets at the front.
        let mut latest = due.clone();
        if self
            .shown
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(60))
        {
            let incoming = due.iter().copied().collect::<HashSet<_>>();
            latest.extend(
                self.latest
                    .iter()
                    .copied()
                    .filter(|item| !incoming.contains(item)),
            );
        }
        self.shown = Some(now);
        self.latest = latest;
        self.sent = due;
        self.failures = 0;
    }

    fn targets(&mut self, clicked: bool) -> Vec<u64> {
        // A shell callback belongs to the latest unclaimed delivery. The
        // explicit tray entry can still reopen outstanding reminders later.
        if self.shown.take().is_none() && clicked {
            return Vec::new();
        }
        let items = if clicked {
            &self.latest
        } else {
            &self.outstanding
        };
        let mut seen = HashSet::new();
        items
            .iter()
            .map(|&(id, _)| id)
            .filter(|id| seen.insert(*id))
            .collect()
    }

    fn finish(mut self) -> Option<Closing> {
        if let Some(job) = self.job.take() {
            let _ = job.thread.join();
            if matches!(job.result.try_recv(), Ok(Ok(_))) {
                return None;
            }
        }
        if self.sent.is_empty() {
            return None;
        }
        Some(Closing {
            publication: self.publication?,
            sent: self.sent,
        })
    }
}

pub(crate) fn start(hwnd: HWND) {
    OWNER.with_borrow_mut(|s| s.started = true);
    refresh(hwnd);
}

pub(crate) fn refresh(hwnd: HWND) {
    OWNER.with_borrow_mut(|s| {
        if !s.started {
            return;
        }
        if s.job.is_some() {
            s.changed = true;
        } else if enabled() || !s.sent.is_empty() {
            s.arm(hwnd, COALESCE);
        } else {
            s.cancel(hwnd);
        }
    });
}

pub(crate) fn tick(hwnd: HWND) {
    let check = OWNER.with_borrow_mut(|s| {
        let Some(at) = s.deadline else { return false };
        s.cancel(hwnd);
        if let Some(wait) = at.checked_duration_since(Instant::now()) {
            s.arm(hwnd, wait);
            return false;
        }
        if s.job.is_some() {
            s.arm(hwnd, Duration::from_secs(60));
            true
        } else {
            s.begin(hwnd);
            false
        }
    });
    if check {
        checked(hwnd);
    }
}

pub(crate) fn checked(hwnd: HWND) {
    let plan = OWNER.with_borrow_mut(|s| {
        let plan = s.result(hwnd)?;
        let next = plan.next;
        let pending = s.replace(plan);
        if pending.is_none() {
            s.failures = 0;
            if let Some(time) = next {
                s.arm(hwnd, plan::delay(time));
            }
        }
        pending
    });
    let Some(plan) = plan else { return };
    let sent = notice::show(hwnd, &plan.text());
    OWNER.with_borrow_mut(|s| {
        if sent {
            s.publication = plan.publication;
            s.delivered(plan.due, Instant::now());
            s.begin(hwnd);
        } else {
            s.retry(hwnd);
        }
    });
}

pub(crate) struct Closing {
    publication: Publication,
    sent: Vec<Receipt>,
}

impl Closing {
    pub(crate) fn flush(self, setup_guard: Option<&std::os::windows::io::OwnedHandle>) {
        // Best effort on the exact original file only. A locked, replaced
        // or incompatible library must stay untouched, even on shutdown.
        let _ = self
            .publication
            .finish(setup_guard, |board| plan::acknowledge(board, &self.sent));
    }
}

pub(crate) fn stop(hwnd: HWND) -> Option<Closing> {
    let mut owner = OWNER.take();
    owner.cancel(hwnd);
    notice::remove(hwnd);
    owner.finish()
}

pub(crate) fn append(menu: HMENU) -> bool {
    let (count, error) = OWNER.with_borrow(|s| (s.outstanding.len(), s.failures != 0));
    let label = if count > 0 {
        platform_win::tr_format!(
            "查看待办提醒（{count}）",
            "Review task reminders ({count})",
            "查看待辦提醒（{count}）"
        )
    } else if error {
        platform_win::locale::pick("重试待办提醒", "Retry task reminders", "重試待辦提醒")
            .to_owned()
    } else {
        return true;
    };
    unsafe { AppendMenuW(menu, MF_STRING, MENU, platform_win::wide(&label).as_ptr()) != 0 }
}

pub(crate) fn open(hwnd: HWND, clicked: bool) {
    let (items, retry) = OWNER.with_borrow_mut(|s| (s.targets(clicked), s.failures != 0));
    if !items.is_empty() {
        exchange::open(hwnd, home::OPEN_TODO, items);
    }
    if retry {
        refresh(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_keeps_only_receipts_whose_write_was_not_confirmed() {
        let pending = || Owner {
            sent: vec![(4, 25)],
            publication: Some(Publication::default()),
            ..Default::default()
        };
        assert!(Owner::default().finish().is_none());
        assert_eq!(pending().finish().unwrap().sent, [(4, 25)]);
        for status in [None, Some(false), Some(true)] {
            let mut owner = pending();
            let (tx, result) = mpsc::sync_channel(1);
            let thread = std::thread::spawn(move || {
                if let Some(success) = status {
                    let result = success
                        .then(|| Plan::inspect(&Default::default(), 0))
                        .ok_or(());
                    let _ = tx.send(result);
                }
            });
            owner.job = Some(Job { result, thread });
            assert_eq!(owner.finish().is_none(), status == Some(true));
        }
    }

    #[test]
    fn long_data_locks_do_not_end_retry_or_discard_pending_receipts() {
        let mut owner = Owner::default();
        owner.delivered(vec![(7, 5)], Instant::now());
        for delay in [3, 30, 300, 900, 900, 900] {
            assert_eq!(owner.backoff(), Duration::from_secs(delay));
            assert_eq!(owner.sent, [(7, 5)]);
        }
        owner.failures = usize::MAX;
        assert_eq!(owner.backoff(), Duration::from_secs(900));
        owner.delivered(vec![(8, 6)], Instant::now());
        assert_eq!(owner.backoff(), Duration::from_secs(3));
    }

    #[test]
    fn overlapping_notifications_remain_addressable_and_expire_as_a_group() {
        let mut owner = Owner::default();
        let now = Instant::now();
        owner.delivered(vec![(10, 8)], now);
        owner.delivered(vec![(11, 9), (12, 9)], now + Duration::from_secs(15));
        assert_eq!(owner.latest, [(11, 9), (12, 9), (10, 8)]);
        assert_eq!(owner.sent, [(11, 9), (12, 9)]);
        owner.delivered(vec![(14, 12)], now + Duration::from_secs(90));
        assert_eq!(owner.latest, [(14, 12)]);
    }

    #[test]
    fn overlapping_alert_minutes_open_each_task_once() {
        let mut owner = Owner::default();
        let t = Instant::now();
        owner.delivered(vec![(4, 12), (4, 21)], t);
        owner.delivered(vec![(4, 25), (2, 24)], t);
        assert_eq!(owner.targets(true), [4, 2]);
    }

    #[test]
    fn shell_clicks_are_single_use_but_manual_review_stays_available() {
        let mut owner = Owner {
            outstanding: vec![(7, 2), (8, 1)],
            ..Default::default()
        };
        assert!(owner.targets(true).is_empty());
        owner.delivered(vec![(7, 2)], Instant::now());
        assert_eq!(owner.targets(true), [7]);
        assert!(owner.targets(true).is_empty());
        assert_eq!(owner.targets(false), [7, 8]);
        assert_eq!(owner.targets(false), [7, 8]);
    }

    #[test]
    fn a_backdated_alert_remains_clickable_until_its_own_schedule_is_removed() {
        use crate::todo::{Alarm, AlarmTime, Board, Task};
        let mut board = Board {
            tasks: vec![Task {
                id: 7,
                title: "sample".into(),
                remind: Some(90),
                notified: Some(90),
                alarms: vec![Alarm::new(AlarmTime::Fixed(80))],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut owner = Owner::default();
        let sent = owner.replace(Plan::inspect(&board, 100)).unwrap().due;
        assert_eq!(sent, [(7, 80)]);
        owner.delivered(sent.clone(), Instant::now());
        plan::acknowledge(&mut board, &sent);
        assert!(owner.replace(Plan::inspect(&board, 100)).is_none());
        assert_eq!(owner.outstanding, [(7, 90)]);
        assert_eq!(owner.targets(true), [7]);
        owner.delivered(sent, Instant::now());
        board.tasks[0].alarms.clear();
        assert!(owner.replace(Plan::inspect(&board, 100)).is_none());
        assert!(owner.targets(true).is_empty());
        assert_eq!(owner.targets(false), [7]);
    }

    #[test]
    fn completed_or_moved_schedules_are_not_targets_of_an_old_notification() {
        let mut owner = Owner::default();
        owner.delivered(vec![(2, 1), (3, 2), (4, 2)], Instant::now());
        let board = crate::todo::Board {
            tasks: vec![
                crate::todo::Task {
                    id: 2,
                    remind: Some(1),
                    notified: Some(1),
                    ..Default::default()
                },
                crate::todo::Task {
                    id: 3,
                    remind: Some(9),
                    ..Default::default()
                },
                crate::todo::Task {
                    id: 4,
                    remind: Some(2),
                    done: Some(3),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(owner.replace(Plan::inspect(&board, 4)).is_none());
        assert_eq!(owner.latest, [(2, 1)]);
        assert_eq!(owner.outstanding, [(2, 1)]);
    }
}
