//! A saved preference survives temporary failures, game mode and session changes.
//! There is no periodic health check. Retry only on startup failure or a real
//! Windows lifecycle event.
use super::*;

pub(crate) const RETRY: usize = 53;
const GAME: u8 = 1;
const LOCKED: u8 = 2;
const SUSPENDED: u8 = 4;

#[link(name = "Wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hwnd: HWND, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: HWND) -> i32;
}

#[derive(Default)]
pub(in crate::tools) struct Automatic {
    pub(in crate::tools) enabled: bool,
    pub(super) monitor: Option<Monitor>,
    blocked: u8,
    registered: bool,
    retries: u8,
    delayed: bool,
}

impl Automatic {
    pub(in crate::tools) fn awaiting_gesture(&self) -> bool {
        self.monitor.as_ref().is_some_and(|m| {
            m.selection.is_some()
                || m.inbox
                    .pending
                    .try_lock()
                    .map_or(true, |slot| slot.is_some())
        })
    }

    pub(in crate::tools) fn active(&self) -> bool {
        self.monitor
            .as_ref()
            .is_some_and(|m| !m.inbox.failed.load(Ordering::Acquire))
    }

    pub(in crate::tools) fn unavailable(&self) -> bool {
        self.enabled && self.blocked == 0 && !self.delayed && !self.active()
    }

    pub(in crate::tools) fn configure(&mut self, hwnd: HWND, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.blocked &= GAME;
            if self.registered {
                unsafe {
                    WTSUnRegisterSessionNotification(hwnd);
                }
                self.registered = false;
            }
        }
        self.restart(hwnd, false);
    }

    pub(in crate::tools) fn pause(&mut self, hwnd: HWND, paused: bool) {
        if paused {
            self.blocked |= GAME;
        } else {
            self.blocked &= !GAME;
        }
        self.restart(hwnd, false);
    }

    fn restart(&mut self, hwnd: HWND, settle: bool) {
        self.cancel_delay(hwnd);
        self.monitor.take();
        self.retries = 0;
        if self.enabled && self.blocked == 0 && !(settle && self.delay(hwnd, 1200)) {
            self.start(hwnd);
        }
    }

    fn cancel_delay(&mut self, hwnd: HWND) {
        if std::mem::take(&mut self.delayed) {
            unsafe {
                KillTimer(hwnd, RETRY);
            }
        }
    }

    fn delay(&mut self, hwnd: HWND, ms: u32) -> bool {
        self.delayed = unsafe { SetTimer(hwnd, RETRY, ms, None) != 0 };
        self.delayed
    }

    fn retry(&mut self, hwnd: HWND) {
        if !self.delayed && self.retries < 2 && self.delay(hwnd, 2500) {
            self.retries += 1;
        }
    }

    fn start(&mut self, hwnd: HWND) {
        // Session notifications may not be available yet at Windows sign-in.
        // A registration retry must leave an operational mouse hook alone.
        if !self.registered {
            self.registered = unsafe { WTSRegisterSessionNotification(hwnd, 0) != 0 };
        }
        if !self.active() {
            self.monitor = Monitor::start(hwnd);
        }
        if self.monitor.is_none() || !self.registered {
            self.retry(hwnd);
        }
    }

    pub(super) fn inbox(&mut self, hwnd: HWND) -> Option<Arc<Inbox>> {
        let monitor = self.monitor.as_ref()?;
        if monitor.inbox.failed.load(Ordering::Acquire) {
            self.monitor.take();
            self.retry(hwnd);
            return None;
        }
        Some(monitor.inbox.clone())
    }
}

pub(crate) fn system(hwnd: HWND, msg: u32, wp: usize) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return;
        };
        let Some(tools) = state.tools.as_mut() else {
            return;
        };
        if msg == WM_WTSSESSION_CHANGE && matches!(wp, 5 | 6) {
            tools.pauses = Default::default();
        }
        let auto = &mut tools.automatic;
        if !auto.enabled {
            return;
        }
        match (msg, wp as u32) {
            (WM_TIMER, _) => {
                if auto.delayed {
                    auto.cancel_delay(hwnd);
                    if auto.blocked == 0 {
                        auto.start(hwnd);
                    }
                }
                return;
            }
            (WM_WTSSESSION_CHANGE, 6 | 7) => auto.blocked |= LOCKED,
            (WM_WTSSESSION_CHANGE, 5 | 8) => auto.blocked &= !LOCKED,
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => auto.blocked |= SUSPENDED,
            (
                WM_POWERBROADCAST,
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND,
            ) => auto.blocked &= !SUSPENDED,
            _ if msg >= 0xc000 => {} // Registered TaskbarCreated message.
            _ => return,
        }
        auto.restart(hwnd, true);
        tools.dismiss(hwnd);
    });
}
