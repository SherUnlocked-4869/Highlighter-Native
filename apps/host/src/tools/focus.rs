//! The panel starts passively. A user request may wait briefly for its HWND
//! or an asynchronous restore. Only the host can activate it, at most once.
use super::*;
use platform_win::paste::Destination;
use windows_sys::Win32::Graphics::Gdi::*;

const TIMER: usize = 45;
const LIMIT: Duration = Duration::from_secs(2);
const NOT_READY: &str = "剪贴板窗口未就绪，请重新打开";
const NOT_ACTIVE: &str = "剪贴板已打开，未能切换到前台";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Foreground {
    window: HWND,
    thread: u32,
    pid: u32,
    focus: HWND,
}

impl Foreground {
    fn same_window(self, other: Self) -> bool {
        self.window == other.window && self.pid == other.pid && self.thread == other.thread
    }

    pub(crate) fn current() -> Option<Self> {
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(window, &mut pid);
            if window.is_null() || thread == 0 || pid == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as _,
                ..Default::default()
            };
            let focus = if GetGUIThreadInfo(thread, &mut info) != 0 && info.hwndActive == window {
                info.hwndFocus
            } else {
                null_mut()
            };
            (GetForegroundWindow() == window).then_some(Self {
                window,
                thread,
                pid,
                focus,
            })
        }
    }
}

#[derive(Clone, Copy)]
enum Intent {
    Open,
    Lookup(Target),
    Recognize(HWND, usize),
}

pub(super) struct Request {
    pid: u32,
    intent: Intent,
    origin: Option<Foreground>,
    menu_return: Option<Foreground>,
    until: Instant,
    restoring: Option<HWND>,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Restore(HWND),
    Activate(HWND),
    Cancel,
    Expired,
}

#[derive(Clone, Copy)]
struct Panel {
    window: HWND,
    iconic: bool,
}

pub(crate) fn owns(pid: u32) -> bool {
    STATE.with_borrow(|s| {
        s.tools
            .as_ref()
            .and_then(|tools| tools.clipboard.as_ref())
            .is_some_and(|child| child.id() == pid && !child.exited())
    })
}

fn panel(pid: u32) -> Option<Panel> {
    let mut window = null_mut();
    unsafe {
        loop {
            window = FindWindowExW(null_mut(), window, null_mut(), w!("Highlighter · 剪贴板"));
            if window.is_null() {
                return None;
            }
            let mut actual = 0;
            if GetWindowThreadProcessId(window, &mut actual) != 0
                && actual == pid
                && IsWindowEnabled(window) != 0
            {
                return Some(Panel {
                    window,
                    iconic: IsIconic(window) != 0 || IsWindowVisible(window) == 0,
                });
            }
        }
    }
}

impl Request {
    fn step(
        &mut self,
        now: Instant,
        current: Option<Foreground>,
        candidate: Option<Panel>,
    ) -> Step {
        if now >= self.until {
            return Step::Expired;
        }
        // TrackPopupMenu temporarily makes the hidden tray owner foreground.
        // Accept only its original predecessor, and only once.
        if current.is_none() && self.menu_return.is_some() {
            return Step::Wait;
        }
        let Some(current) = current else {
            return Step::Cancel;
        };
        if let Some(previous) = self.menu_return
            && current.same_window(previous)
        {
            self.origin = Some(previous);
            self.menu_return = None;
        }
        let Some(origin) = self.origin else {
            return Step::Cancel;
        };
        if !current.same_window(origin) {
            return Step::Cancel;
        }
        // Menu teardown may report a transient null focus. Wait for a
        // known control to return, or bind the first available one.
        if !origin.focus.is_null() && current.focus.is_null() {
            return Step::Wait;
        }
        if !origin.focus.is_null() && origin.focus != current.focus {
            return Step::Cancel;
        }
        self.origin = Some(current);
        let Some(panel) = candidate else {
            return Step::Wait;
        };
        if self.restoring.is_some_and(|window| window != panel.window) {
            return Step::Cancel;
        }
        if !panel.iconic {
            Step::Activate(panel.window)
        } else if self.restoring.is_none() {
            self.restoring = Some(panel.window);
            Step::Restore(panel.window)
        } else {
            Step::Wait
        }
    }

    fn retain(&self) {
        // The receipt is real even when it is too late to hide the source.
        if let Intent::Recognize(hwnd, token) = self.intent {
            surface::recognized(hwnd, token, Ok(()), false);
        }
    }

    // Keep a manually placed panel where it is on this display. A request
    // from a different display should not leave it behind on the old one.
    fn follow(&self, window: HWND) {
        unsafe {
            let monitor = match self.intent {
                Intent::Open => {
                    let mut point = POINT::default();
                    if GetCursorPos(&mut point) == 0 {
                        return;
                    }
                    MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST)
                }
                Intent::Lookup(target) => {
                    MonitorFromWindow(target.focus as HWND, MONITOR_DEFAULTTONEAREST)
                }
                Intent::Recognize(source, _) => MonitorFromWindow(source, MONITOR_DEFAULTTONEAREST),
            };
            if monitor.is_null()
                || MonitorFromWindow(window, MONITOR_DEFAULTTONULL) == monitor
                || IsZoomed(window) != 0
            {
                return;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            let mut r = RECT::default();
            if GetMonitorInfoW(monitor, &mut info) == 0 || GetWindowRect(window, &mut r) == 0 {
                return;
            }
            let work = info.rcWork;
            let x = work.left + ((work.right - work.left - (r.right - r.left)) / 2).max(0);
            let y = work.top + ((work.bottom - work.top - (r.bottom - r.top)) / 3).max(0);
            SetWindowPos(
                window,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
            );
        }
    }

    fn activate(&self, window: HWND) {
        let ready =
            || panel(self.pid).is_some_and(|p| p.window == window && !p.iconic) && owns(self.pid);
        if !ready() || Instant::now() >= self.until || Foreground::current() != self.origin {
            self.retain();
            return;
        }
        self.follow(window);
        if let Some(origin) = self.menu_return.or(self.origin)
            && !matches!(self.intent, Intent::Recognize(..))
            && origin.pid != self.pid
        {
            Destination {
                window: origin.window as usize,
                focus: origin.focus as usize,
                pid: origin.pid,
                thread: origin.thread,
            }
            .set(window);
        } else {
            Destination::clear(window);
        }
        let hidden = if let Intent::Recognize(hwnd, token) = self.intent {
            if !surface::recognized(hwnd, token, Ok(()), true) {
                return;
            }
            // The successful hide itself changes the foreground. Check the
            // destination again, then switch immediately or restore the editor.
            Some(hwnd)
        } else {
            None
        };
        let activated = (hidden.is_none() || (ready() && Instant::now() < self.until))
            && unsafe { GetForegroundWindow() == window || SetForegroundWindow(window) != 0 };
        if !activated {
            Destination::clear(window);
            if let Some(hwnd) = hidden {
                surface::restore_after_failed_reveal(hwnd);
            }
            surface_notice(NOT_ACTIVE);
        }
    }

    fn advance(mut self, host: HWND) {
        if !owns(self.pid) {
            self.retain();
            surface_notice(NOT_READY);
            return;
        }
        if let Intent::Lookup(target) = self.intent
            && !target.accepts(Target::current())
        {
            return;
        }
        let candidate = panel(self.pid);
        match self.step(Instant::now(), Foreground::current(), candidate) {
            Step::Cancel => return self.retain(),
            Step::Expired => {
                self.retain();
                surface_notice(NOT_READY);
                return;
            }
            Step::Activate(window) => return self.activate(window),
            Step::Restore(window) => {
                // SW_RESTORE can activate asynchronously long after a switch.
                // Restore without activation and wait for IsIconic to clear.
                if !owns(self.pid) || unsafe { ShowWindowAsync(window, SW_SHOWNOACTIVATE) } == 0 {
                    self.retain();
                    surface_notice(NOT_READY);
                    return;
                }
            }
            Step::Wait => {}
        }
        if unsafe { SetTimer(host, TIMER, 50, Some(tick)) } == 0 {
            self.retain();
            surface_notice(NOT_READY);
            return;
        }
        STATE.with_borrow_mut(|s| {
            if let Some(tools) = &mut s.tools {
                tools.focus = Some(self);
            }
        });
    }

    fn start(self, host: HWND) {
        let prior = STATE.with_borrow_mut(|s| {
            let tools = s.tools.as_mut()?;
            if tools.focus.is_some() && !matches!(self.intent, Intent::Open) {
                return None;
            }
            Some(tools.focus.take())
        });
        let Some(old) = prior else {
            return self.retain();
        };
        if let Some(old) = old {
            unsafe {
                KillTimer(host, TIMER);
            }
            old.retain();
        }
        self.advance(host);
    }
}

unsafe extern "system" fn tick(host: HWND, _: u32, id: usize, _: u32) {
    if id != TIMER {
        return;
    }
    // A nested message loop can dispatch us during a host operation. In
    // that case leave the timer armed and check the same deadline next tick.
    let request = STATE.with(|state| {
        let mut s = state.try_borrow_mut().ok()?;
        if s.icon.hWnd != host {
            return None;
        }
        s.tools.as_mut()?.focus.take()
    });
    if let Some(request) = request {
        unsafe {
            KillTimer(host, TIMER);
        }
        request.advance(host);
    }
}

pub(super) fn stop(tools: &mut Tools, host: HWND) {
    if tools.focus.take().is_some() {
        unsafe {
            KillTimer(host, TIMER);
        }
    }
}

pub(super) fn cancel_lookup(tools: &mut Tools, host: HWND) {
    if tools
        .focus
        .as_ref()
        .is_some_and(|r| matches!(r.intent, Intent::Lookup(_)))
    {
        stop(tools, host);
    }
}

pub(super) fn open(
    host: HWND,
    pid: u32,
    origin: Option<Foreground>,
    previous: Option<Foreground>,
    requested: Instant,
) {
    if origin.is_some_and(|from| {
        from.pid == pid && panel(pid).is_some_and(|p| p.window == from.window && !p.iconic)
    }) {
        if let Some(from) = origin {
            Destination::clear(from.window);
            unsafe {
                ShowWindowAsync(from.window, SW_HIDE);
            }
        }
        return;
    }
    Request {
        pid,
        intent: Intent::Open,
        origin,
        menu_return: previous.filter(|_| origin.is_none_or(|f| f.window == host)),
        until: requested + LIMIT,
        restoring: None,
    }
    .start(host);
}

pub(super) fn lookup(host: HWND, pid: u32, target: Target, until: Instant) {
    Request {
        pid,
        intent: Intent::Lookup(target),
        origin: Some(Foreground {
            window: target.window as HWND,
            thread: target.thread,
            pid: target.pid,
            focus: target.focus as HWND,
        }),
        menu_return: None,
        until: until.min(Instant::now() + LIMIT),
        restoring: None,
    }
    .start(host);
}

pub(super) fn recognize(host: HWND, pid: u32, hwnd: HWND, token: usize, until: Instant) {
    Request {
        pid,
        intent: Intent::Recognize(hwnd, token),
        origin: Foreground::current().filter(|f| f.window == hwnd && f.pid == std::process::id()),
        menu_return: None,
        until: until.min(Instant::now() + LIMIT),
        restoring: None,
    }
    .start(host);
}

#[test]
fn focused_a_defer_activation_until_restore_and_cancel_stale_origins() {
    let start = Instant::now();
    let mut handles = [0u8; 3];
    let host = Foreground {
        window: (&raw mut handles[0]).cast(),
        thread: 1,
        pid: 7,
        focus: null_mut(),
    };
    let previous = Foreground {
        window: (&raw mut handles[1]).cast(),
        thread: 2,
        pid: 8,
        focus: host.window,
    };
    let window = (&raw mut handles[2]).cast();
    let minimized = Some(Panel {
        window,
        iconic: true,
    });
    let ready = Some(Panel {
        window,
        iconic: false,
    });
    let request = || Request {
        pid: 9,
        intent: Intent::Open,
        origin: Some(host),
        menu_return: Some(previous),
        until: start + LIMIT,
        restoring: None,
    };
    let mut pending = request();
    assert_eq!(pending.step(start, Some(host), None), Step::Wait);
    assert_eq!(pending.step(start, None, ready), Step::Wait);
    assert_eq!(
        pending.step(
            start,
            Some(Foreground {
                focus: null_mut(),
                ..previous
            }),
            ready
        ),
        Step::Wait
    );
    assert_eq!(
        pending.step(start, Some(previous), minimized),
        Step::Restore(window)
    );
    assert_eq!(pending.step(start, Some(previous), minimized), Step::Wait);
    assert_eq!(
        pending.step(start, Some(previous), ready),
        Step::Activate(window)
    );
    assert_eq!(pending.step(start, Some(host), ready), Step::Cancel);
    assert_eq!(
        pending.step(
            start,
            Some(Foreground {
                focus: window,
                ..previous
            }),
            ready
        ),
        Step::Cancel
    );
    assert_eq!(
        request().step(
            start,
            Some(Foreground {
                pid: 10,
                ..previous
            }),
            ready
        ),
        Step::Cancel
    );
    assert_eq!(
        request().step(start + LIMIT, Some(host), ready),
        Step::Expired
    );
}
