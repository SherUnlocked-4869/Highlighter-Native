//! The low-level callback only queues pointer edges. No UIA, clipboard,
//! process creation, or synchronous cross-window calls on the input path.
use super::*;
use std::cell::Cell;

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
    static HOST_WINDOW:Cell<HWND>=const {Cell::new(null_mut())};
    static DOWN:Cell<Option<Edge>>=const {Cell::new(None)};
    static LAST:Cell<Option<Edge>>=const {Cell::new(None)};
    static PENDING:Cell<Option<Event>>=const {Cell::new(None)};
}

pub(super) struct Monitor {
    host: HWND,
    hook: HHOOK,
    selection: Option<(Target, Instant, [i32; 4])>,
}

impl Monitor {
    pub(super) fn start(host: HWND) -> Option<Self> {
        let hook =
            unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(null_mut()), 0) };
        if hook.is_null() {
            return None;
        }
        HOST_WINDOW.set(host);
        Some(Self {
            host,
            hook,
            selection: None,
        })
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        HOST_WINDOW.set(null_mut());
        DOWN.set(None);
        LAST.set(None);
        PENDING.set(None);
        unsafe {
            UnhookWindowsHookEx(self.hook);
            KillTimer(self.host, TIMER);
        }
    }
}

fn queue(event: Event) {
    let host = HOST_WINDOW.get();
    if !host.is_null()
        && PENDING.replace(Some(event)).is_none()
        && unsafe { PostMessageW(host, EVENT, 0, 0) } == 0
    {
        PENDING.set(None);
    }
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

pub(crate) fn handle(hwnd: HWND) {
    let Some(event) = PENDING.take() else { return };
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
        let Some(monitor) = &mut tools.automatic else {
            return;
        };
        monitor.selection = None;
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        if tools.toolbar.as_ref().is_some_and(|bar| bar.owns(window)) {
            return;
        }
        tools.relay.answers.cancel(hwnd);
        if let Event::Select(start, end) = event
            && let Some(target) = Target::current()
            && target.window == window as usize
            && !tools
                .clipboard
                .as_ref()
                .is_some_and(|p| p.id() == target.pid)
            && !s.child.as_ref().is_some_and(|p| p.id() == target.pid)
            && !tools.relay.answers.owns(target.pid)
            && unsafe { SetTimer(hwnd, TIMER, 65, Some(finish)) } != 0
        {
            monitor.selection = Some((target, Instant::now(), [start.x, start.y, end.x, end.y]));
            return;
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
        let monitor = state.tools.as_mut()?.automatic.as_mut()?;
        if monitor
            .selection
            .is_some_and(|(_, time, _)| time.elapsed() < Duration::from_millis(50))
        {
            return None;
        }
        unsafe {
            KillTimer(host, TIMER);
        }
        monitor.selection.take()
    });
    if let Some((target, time, points)) = pending
        && time.elapsed() < Duration::from_millis(450)
        && target.accepts(Target::current())
    {
        request_selection(NextToolbar::Replace(target, time + RESELECT_LIMIT, Some(points)));
    }
}
