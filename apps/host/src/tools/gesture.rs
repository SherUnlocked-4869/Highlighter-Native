//! Install the hook on its own message pump. The host can be busy capturing a
//! desktop, encoding a PNG or waiting for a child. None of that should delay
//! the low-level callback or make Windows silently remove the hook.
use super::*;
use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Mutex, atomic::AtomicBool},
};
mod lifecycle;
pub(super) use lifecycle::Automatic;
pub(crate) use lifecycle::{RETRY, system};

pub(crate) const EVENT: u32 = WM_APP + 51;
const TIMER: usize = 51;

#[derive(Clone, Copy)]
struct Edge {
    point: POINT,
    time: u32,
}
#[derive(Clone, Copy)]
enum Event {
    Down(POINT),
    Select(POINT, POINT),
}

thread_local! {
    static DOWN: Cell<Option<Edge>> = const { Cell::new(None) };
    static LAST: Cell<Option<Edge>> = const { Cell::new(None) };
    static WORKER: RefCell<Option<Arc<Inbox>>> = const { RefCell::new(None) };
}

// One slot per hook generation. Posted messages only wake the host and
// cannot supply coordinates or revive a previous generation's selection.
struct Inbox {
    host: usize,
    stop: OwnedHandle,
    pending: Mutex<Option<(Event, Instant)>>,
    failed: AtomicBool,
}

struct Monitor {
    inbox: Arc<Inbox>,
    selection: Option<PendingSelection>,
}

struct PendingSelection {
    target: Target,
    time: Instant,
    drag: Drag,
    web: bool,
}

// The low-level hook can run before the source processes button-up. Web
// controls have bounded discovery in the reader, so start observing focus
// earlier unless the source still holds mouse capture. A stale timer from
// a prior gesture must not start a reader immediately on the next release.
fn settling(age: Duration, web: bool, capture: impl FnOnce() -> bool) -> bool {
    if !web {
        return age < Duration::from_millis(50);
    }
    age < Duration::from_millis(12) || (age < Duration::from_millis(65) && capture())
}

fn has_capture(thread: u32) -> bool {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as _,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread, &mut info) == 0 || !info.hwndCapture.is_null() }
}

impl Monitor {
    fn start(host: HWND) -> Option<Self> {
        let stop = unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) };
        if stop.is_null() {
            return None;
        }
        let inbox = Arc::new(Inbox {
            host: host as usize,
            stop: unsafe { OwnedHandle::from_raw_handle(stop) },
            pending: Mutex::new(None),
            failed: AtomicBool::new(false),
        });
        let worker = inbox.clone();
        std::thread::Builder::new()
            .name("selection-input".into())
            .spawn(move || run(worker))
            .ok()?;
        Some(Self {
            inbox,
            selection: None,
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.inbox.host as HWND, TIMER);
            SetEvent(self.inbox.stop.as_raw_handle());
        }
    }
}

fn run(inbox: Arc<Inbox>) {
    let stop = inbox.stop.as_raw_handle();
    unsafe {
        if WaitForSingleObject(stop, 0) == WAIT_OBJECT_0 {
            return;
        }
        WORKER.set(Some(inbox.clone()));
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(null_mut()), 0);
        if !hook.is_null() {
            let mut message = MSG::default();
            'pump: while MsgWaitForMultipleObjectsEx(
                1,
                &stop,
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            ) == WAIT_OBJECT_0 + 1
            {
                // PeekMessage also dispatches the hook's nonqueued messages.
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_QUIT {
                        break 'pump;
                    }
                    DispatchMessageW(&message);
                }
            }
            UnhookWindowsHookEx(hook);
        }
        WORKER.take();
        if WaitForSingleObject(stop, 0) != WAIT_OBJECT_0 {
            inbox.failed.store(true, Ordering::Release);
            PostMessageW(inbox.host as HWND, EVENT, 0, 0);
        }
    }
}

fn queue(event: Event) {
    WORKER.with_borrow(|slot| {
        let Some(inbox) = slot else { return };
        // Never wait for the host on the system input path.
        let Ok(mut pending) = inbox.pending.try_lock() else {
            return;
        };
        *pending = Some((event, Instant::now()));
        drop(pending);
        unsafe {
            PostMessageW(inbox.host as HWND, EVENT, 0, 0);
        }
    });
}

unsafe extern "system" fn mouse(code: i32, wp: usize, lp: isize) -> isize {
    unsafe {
        if code == HC_ACTION as i32
            && matches!(
                wp as u32,
                WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_RBUTTONDOWN
                    | WM_MBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
            )
        {
            let data = &*(lp as *const MSLLHOOKSTRUCT);
            if data.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) == 0 {
                let edge = Edge {
                    point: data.pt,
                    time: data.time,
                };
                match wp as u32 {
                    WM_LBUTTONDOWN => {
                        DOWN.set(Some(edge));
                        queue(Event::Down(edge.point));
                    }
                    WM_LBUTTONUP => {
                        if let Some(start) = DOWN.take() {
                            let near = |prev: Edge, x, y| {
                                start.point.x.abs_diff(prev.point.x)
                                    <= GetSystemMetrics(x).max(1) as u32
                                    && start.point.y.abs_diff(prev.point.y)
                                        <= GetSystemMetrics(y).max(1) as u32
                            };
                            let drag = !near(edge, SM_CXDRAG, SM_CYDRAG);
                            let multi = LAST.get().is_some_and(|prev| {
                                start.time.wrapping_sub(prev.time) <= GetDoubleClickTime()
                                    && near(prev, SM_CXDOUBLECLK, SM_CYDOUBLECLK)
                            });
                            LAST.set((!drag).then_some(start));
                            if drag || multi {
                                queue(Event::Select(start.point, edge.point));
                            }
                        }
                    }
                    _ => {
                        DOWN.set(None);
                        LAST.set(None);
                        queue(Event::Down(edge.point));
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}

impl Automatic {
    pub(super) fn cancel_process(&mut self, hwnd: HWND, pid: u32) {
        if let Some(monitor) = &mut self.monitor
            && monitor.selection.take_if(|s| s.target.pid == pid).is_some()
        {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
        }
    }
}

pub(crate) fn handle(hwnd: HWND) {
    let inbox = STATE.with(|state| {
        state
            .try_borrow_mut()
            .ok()?
            .tools
            .as_mut()?
            .automatic
            .inbox(hwnd)
    });
    let Some(inbox) = inbox else { return };
    let Some((event, time)) = inbox.pending.lock().ok().and_then(|mut slot| slot.take()) else {
        return;
    };
    let (Event::Down(point) | Event::Select(_, point)) = event;
    let window = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    STATE.with(|state| {
        let Ok(mut s) = state.try_borrow_mut() else {
            return;
        };
        let s = &mut *s;
        if s.game_mode {
            return;
        }
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        let Some(monitor) = &mut tools.automatic.monitor else {
            return;
        };
        if !Arc::ptr_eq(&inbox, &monitor.inbox) {
            return;
        }
        monitor.selection = None;
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        if tools.toolbar.as_ref().is_some_and(|bar| bar.owns(window)) {
            return;
        }
        tools.relay.answers.cancel(hwnd);
        if let Event::Select(start, end) = event
            && time.elapsed() < Duration::from_millis(450)
            && let Some(target) = Target::current()
            && target.window == window as usize
            && !tools.pauses.blocked(target.pid)
            && !tools
                .clipboard
                .as_ref()
                .is_some_and(|p| p.id() == target.pid)
            && !s.child.as_ref().is_some_and(|p| p.id() == target.pid)
            && !tools.relay.answers.owns(target.pid)
            && let Some(permit) = tools.selection_rules.permit(target)
        {
            let web = selection::chromium_renderer(unsafe { WindowFromPoint(start) } as usize);
            if unsafe { SetTimer(hwnd, TIMER, if web { 16 } else { 65 }, Some(finish)) } != 0 {
                monitor.selection = Some(PendingSelection {
                    target,
                    time,
                    drag: Drag {
                        points: [start.x, start.y, end.x, end.y],
                        permit,
                    },
                    web,
                });
                return;
            }
        }
        if let Some(bar) = &mut tools.toolbar {
            bar.next = NextToolbar::Dismiss;
            bar.dismiss_if_ready();
        }
    });
}

unsafe extern "system" fn finish(host: HWND, _: u32, id: usize, _: u32) {
    if id != TIMER {
        return;
    }
    let pending = STATE.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        let monitor = state.tools.as_mut()?.automatic.monitor.as_mut()?;
        if monitor
            .selection
            .as_ref()
            .is_some_and(|s| settling(s.time.elapsed(), s.web, || has_capture(s.target.thread)))
        {
            return None;
        }
        unsafe {
            KillTimer(host, TIMER);
        }
        let selected = monitor.selection.take();
        if monitor.inbox.failed.load(Ordering::Acquire)
            || monitor.inbox.pending.lock().ok()?.is_some()
        {
            return None;
        }
        selected
    });
    if let Some(PendingSelection {
        target,
        time,
        drag,
        ..
    }) = pending
        && time.elapsed() < Duration::from_millis(450)
        && target.accepts(Target::current())
    {
        request_selection(NextToolbar::Replace(
            target,
            time + RESELECT_LIMIT,
            Some(drag),
        ));
    }
}

#[test]
fn web_gestures_wait_for_release_without_delaying_every_page() {
    let ms = Duration::from_millis;
    assert!(settling(ms(8), true, || false));
    assert!(!settling(ms(16), true, || false));
    assert!(settling(ms(16), true, || true));
    assert!(!settling(ms(65), true, || panic!(
        "the reader checks the final capture state"
    )));
    assert!(settling(ms(40), false, || panic!("non-web")));
    assert!(!settling(ms(50), false, || panic!("non-web")));
}
