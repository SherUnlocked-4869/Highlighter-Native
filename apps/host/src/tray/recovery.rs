//! Shell registration is independent of the user's persistent tray setting.
//! Only the owner window drives this finite sequence. Never poll Explorer.
use super::*;

pub(crate) const RECOVER_TIMER: usize = 22;
const DELAYS_MS: [u32; 4] = [250, 1_000, 2_500, 5_000];

#[derive(Default)]
pub(crate) struct Registration {
    installed: bool,
    busy: bool,
    due: Option<Instant>,
    attempts: usize,
}

#[derive(Clone, Copy)]
enum Reason {
    Startup,
    Shell,
    Timer,
    Manual,
    Tip,
}

impl Registration {
    pub(crate) fn status(&self, enabled: bool) -> usize {
        if !enabled || self.installed {
            0
        } else if self.due.is_some() {
            home::TRAY_UNAVAILABLE | home::TRAY_PENDING
        } else {
            home::TRAY_UNAVAILABLE
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.busy
    }

    fn begin(&mut self, enabled: bool, reason: Reason, now: Instant) -> bool {
        if !enabled || self.busy {
            return false;
        }
        match reason {
            Reason::Timer if self.due.is_none_or(|deadline| now < deadline) => return false,
            Reason::Timer => {}
            Reason::Shell if self.due.is_some() => return false,
            Reason::Tip if !self.installed => return false,
            Reason::Manual if self.installed => return false,
            _ => self.attempts = 0,
        }
        self.due = None;
        self.busy = true;
        true
    }

    fn finish(&mut self, installed: bool, now: Instant) -> Option<u32> {
        self.busy = false;
        self.installed = installed;
        if installed {
            self.attempts = 0;
            return None;
        }
        let delay = *DELAYS_MS.get(self.attempts)?;
        self.attempts += 1;
        self.due = Some(now + Duration::from_millis(delay.into()));
        Some(delay)
    }
}

fn ensure(reason: Reason, modify: impl FnOnce() -> bool, add: impl FnOnce() -> bool) -> bool {
    // Duplicate TaskbarCreated notifications can arrive with a healthy icon.
    // NIM_MODIFY also refreshes the full tooltip and callback without adding a copy.
    // These callbacks perform shell operations. The order matters even
    // though the boolean expression alone would be commutative.
    match reason {
        Reason::Startup => add() || modify(),
        Reason::Shell | Reason::Timer | Reason::Manual | Reason::Tip => modify() || add(),
    }
}

fn attempt(hwnd: HWND, reason: Reason) -> bool {
    let work = STATE.with_borrow_mut(|s| {
        let before = s.registration.status(s.show_tray);
        s.registration
            .begin(s.show_tray, reason, Instant::now())
            .then_some((s.icon, before))
    });
    let Some((icon, before)) = work else {
        return STATE.with_borrow(|s| s.show_tray && s.registration.installed);
    };
    // Shell may process incoming calls while we wait. No STATE borrow here.
    unsafe { KillTimer(hwnd, RECOVER_TIMER) };
    let installed = ensure(
        reason,
        || unsafe { Shell_NotifyIconW(NIM_MODIFY, &icon) != 0 },
        || install(&icon),
    );
    let delay = STATE.with_borrow_mut(|s| s.registration.finish(installed, Instant::now()));
    if let Some(ms) = delay
        && unsafe { SetTimer(hwnd, RECOVER_TIMER, ms, None) } == 0
    {
        STATE.with_borrow_mut(|s| s.registration.due = None);
    }
    if before != STATE.with_borrow(|s| s.registration.status(s.show_tray)) {
        home::notify_tray();
    }
    installed
}

pub(crate) fn start(hwnd: HWND) -> bool {
    attempt(hwnd, Reason::Startup)
}

pub(crate) fn recover(hwnd: HWND) {
    attempt(hwnd, Reason::Shell);
}

pub(crate) fn tip_changed(hwnd: HWND) {
    attempt(hwnd, Reason::Tip);
}

pub(crate) fn tick(hwnd: HWND) {
    attempt(hwnd, Reason::Timer);
}

pub(crate) fn retry(hwnd: HWND) {
    attempt(hwnd, Reason::Manual);
}

pub(crate) fn changed(hwnd: HWND, enabled: bool) {
    cancel(hwnd);
    unsafe { KillTimer(hwnd, RECOVER_TIMER) };
    let icon = STATE.with_borrow_mut(|s| {
        s.show_tray = enabled;
        s.registration = Registration::default();
        s.icon
    });
    if enabled {
        start(hwnd);
    } else {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_deadlines_coalesce_shell_messages_and_stop_on_success() {
        let mut r = Registration::default();
        let mut now = Instant::now();
        assert!(r.begin(true, Reason::Startup, now));
        assert!(!r.begin(true, Reason::Shell, now));
        for ms in [250, 1_000] {
            assert_eq!(r.finish(false, now), Some(ms));
            assert_ne!(r.status(true) & home::TRAY_PENDING, 0);
            assert!(!r.begin(true, Reason::Shell, now));
            assert!(!r.begin(true, Reason::Tip, now));
            assert!(!r.begin(true, Reason::Timer, now));
            now += Duration::from_millis(ms.into());
            assert!(r.begin(true, Reason::Timer, now));
        }
        assert_eq!(r.finish(true, now), None);
        assert_eq!(r.status(true), 0);
        assert!(!r.begin(true, Reason::Manual, now));
        assert!(!r.begin(true, Reason::Timer, now));
        assert!(r.begin(true, Reason::Shell, now));
        assert!(ensure(Reason::Shell, || true, || panic!("duplicate icon")));
        assert!(ensure(Reason::Shell, || false, || true));
        assert!(ensure(Reason::Startup, || true, || false));
    }

    #[test]
    fn exhausted_recovery_is_user_retryable_and_disable_invalidates_late_timer() {
        let mut r = Registration::default();
        let mut now = Instant::now();
        assert!(r.begin(true, Reason::Shell, now));
        for ms in DELAYS_MS {
            assert_eq!(r.finish(false, now), Some(ms));
            now += Duration::from_millis(ms.into());
            assert!(r.begin(true, Reason::Timer, now));
        }
        assert_eq!(r.finish(false, now), None);
        assert_eq!(r.status(true), home::TRAY_UNAVAILABLE);
        assert!(!r.begin(true, Reason::Timer, now));
        assert!(r.begin(true, Reason::Manual, now));
        assert_eq!(r.finish(false, now), Some(250));
        r = Registration::default();
        assert_eq!(r.status(false), 0);
        for reason in [Reason::Shell, Reason::Manual, Reason::Timer, Reason::Tip] {
            assert!(!r.begin(false, reason, now));
        }
        assert!(!r.begin(true, Reason::Timer, now + Duration::from_secs(20)));
    }
}
