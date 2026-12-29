//! Keep the live binding beside a normal pin. Its cropped DIB remains the
//! exact last displayed image, without the overlay or a second desktop grab.
use super::*;
mod controls;
mod frames;
mod source;
pub(super) use controls::{command, menu, paint};
pub(super) use frames::snapshot;
pub(super) use source::prepare;
use source::{Source, Watch};

const SOURCE: u32 = WM_APP + 91;
const FRAME: u32 = WM_APP + 92;
const RETRY: usize = 105;
const FLUID: u32 = 30;

#[link(name = "Wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hwnd: HWND, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: HWND) -> i32;
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Live,
    Hidden,
    Crop,
    Closed,
    Protected,
    Retry,
    Locked,
    Paused,
    Unavailable,
    Static,
}
struct Live {
    theme: platform_win::appearance::ToolbarTheme,
    id: u64,
    source: Source,
    watch: Watch,
    title: String,
    state: State,
    worker: Option<frames::Worker>,
    rate: u32,
    retries: u32,
    paused: bool,
    hidden: bool,
    locked: bool,
    sleeping: bool,
    ready: bool,
    last_time: Option<SYSTEMTIME>,
    hover: bool,
    pressed: Option<usize>,
}
impl Live {
    fn blocked(&self) -> bool {
        self.locked || self.sleeping || matches!(self.state, State::Locked | State::Protected)
    }
    fn stop(&mut self, hwnd: HWND, state: State) {
        self.worker = None;
        self.state = state;
        if state == State::Protected {
            self.ready = false;
            self.last_time = None;
            update(hwnd, |c| unsafe {
                PatBlt(c.dc, 0, 0, c.selection.w, c.selection.h, BLACKNESS);
            });
        }
        unsafe {
            KillTimer(hwnd, RETRY);
            if state == State::Retry {
                if self.retries < 3 && SetTimer(hwnd, RETRY, 1000 << self.retries, None) != 0 {
                    self.retries += 1;
                } else {
                    self.state = State::Unavailable;
                }
            }
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}
thread_local! {
    static SESSIONS:RefCell<HashMap<HWND,Live>>=RefCell::new(HashMap::new());
}
pub(super) fn pointer_zoom(hwnd: HWND) -> bool {
    SESSIONS.with_borrow(|all| {
        all.get(&hwnd)
            .is_some_and(|live| live.state != State::Static)
    })
}
fn edit<T>(hwnd: HWND, f: impl FnOnce(&mut Live) -> T) -> Option<T> {
    SESSIONS.with_borrow_mut(|all| all.get_mut(&hwnd).map(f))
}
fn room(hwnd: HWND) -> bool {
    SESSIONS.with_borrow(|all| {
        all.iter()
            .filter(|(h, v)| {
                **h != hwnd
                    && !matches!(
                        v.state,
                        State::Static | State::Closed | State::Unavailable | State::Protected
                    )
            })
            .count()
            < 2
    })
}
fn notice(hwnd: HWND, message: &'static str) {
    update(hwnd, |c| c.editor.status = Some(message));
    unsafe {
        SetTimer(hwnd, FEEDBACK, 2800, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}
pub(super) fn start(hwnd: HWND, id: u64, source: Source) {
    let live = Live {
        theme: platform_win::appearance::ToolbarTheme::load(),
        id,
        source,
        watch: Watch::new(source),
        title: source.title(),
        state: State::Waiting,
        worker: None,
        rate: FLUID,
        retries: 0,
        paused: false,
        hidden: false,
        locked: false,
        sleeping: false,
        ready: false,
        hover: false,
        pressed: None,
        last_time: None,
    };
    SESSIONS.with_borrow_mut(|all| all.insert(hwnd, live));
    unsafe {
        WTSRegisterSessionNotification(hwnd, 0);
    }
    refresh(hwnd);
}
pub(super) fn remove(hwnd: HWND) {
    if SESSIONS.with_borrow_mut(|all| all.remove(&hwnd)).is_some() {
        unsafe {
            KillTimer(hwnd, RETRY);
            WTSUnRegisterSessionNotification(hwnd);
        }
    }
}

fn refresh(hwnd: HWND) {
    let Some((id, source)) = edit(hwnd, |l| (l.id, l.source)) else {
        return;
    };
    let status = source.status();
    let room = room(hwnd);
    edit(hwnd, |l| {
        if id != l.id || matches!(l.state, State::Closed | State::Static | State::Protected) {
            return;
        }
        if l.sleeping || l.locked {
            l.stop(hwnd, State::Locked);
        } else if l.hidden || l.paused {
            l.stop(hwnd, State::Paused);
        } else if let Err(state) = status {
            l.stop(hwnd, state);
        } else if l.worker.is_none() {
            unsafe {
                KillTimer(hwnd, RETRY);
            }
            if !room {
                l.stop(hwnd, State::Unavailable);
                return;
            }
            match frames::Worker::open(hwnd as usize, source, l.rate) {
                Ok(worker) => {
                    l.worker = Some(worker);
                    l.state = State::Waiting;
                    unsafe {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                Err(state) => l.stop(hwnd, state),
            }
        }
    });
}

pub(super) fn allow(hwnd: HWND, action: Action) -> bool {
    if action == Action::Close {
        return true;
    }
    if matches!(action, Action::Ocr | Action::Translate | Action::Annotate | Action::Todo) {
        return freeze(hwnd);
    }
    if edit(hwnd, |l| {
        l.state != State::Static && (l.blocked() || !l.ready)
    }) == Some(true)
    {
        notice(hwnd, "来源不可用，尚无可用画面");
        return false;
    }
    true
}
pub(super) fn freeze(hwnd: HWND) -> bool {
    let mut closed = false;
    let result = edit(hwnd, |l| {
        if l.state == State::Static {
            return true;
        }
        if l.blocked() || !l.ready {
            return false;
        }
        closed = l.state == State::Closed;
        l.stop(hwnd, State::Static);
        l.hover = false;
        l.pressed = None;
        true
    });
    if closed {
        remove(hwnd);
    }
    if result == Some(false) {
        notice(hwnd, "尚无可用画面，无法转为静态");
        return false;
    }
    true
}

fn receive(hwnd: HWND, serial: usize) {
    let Some((id, Some(frame))) = edit(hwnd, |l| {
        (l.id, l.worker.as_ref().and_then(|w| w.take(serial)))
    }) else {
        return;
    };
    let bytes = match frame {
        Ok(data) => data,
        Err(state) => {
            edit(hwnd, |l| l.stop(hwnd, state));
            return;
        }
    };
    let mut drawn = false;
    update(hwnd, |c| {
        let Area { w, h, .. } = c.selection;
        if c.editor.pin.id != id || !c.pinned || bytes.len() != w as usize * h as usize * 4 {
            return;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        drawn = unsafe {
            SetDIBitsToDevice(
                c.dc,
                0,
                0,
                w as u32,
                h as u32,
                0,
                0,
                0,
                h as u32,
                bytes.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            ) == h
        };
    });
    edit(hwnd, |l| {
        if !drawn {
            l.stop(hwnd, State::Unavailable);
            return;
        }
        if let Some(worker) = &l.worker {
            worker.recycle(bytes);
        }
        l.state = State::Live;
        let mut local = SYSTEMTIME::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local);
        }
        l.last_time = Some(local);
        l.ready = true;
        l.retries = 0;
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize, p: Pt) -> bool {
    match msg {
        FRAME => {
            receive(hwnd, wp);
            return true;
        }
        SOURCE => {
            let mut discard = false;
            let restart = edit(hwnd, |l| {
                if l.id as usize != wp {
                    return false;
                }
                if lp as u32 == EVENT_OBJECT_DESTROY {
                    if l.state == State::Static {
                        discard = true;
                    } else {
                        l.stop(hwnd, State::Closed);
                    }
                    return false;
                }
                !matches!(
                    l.state,
                    State::Closed
                        | State::Static
                        | State::Unavailable
                        | State::Retry
                        | State::Protected
                ) && !l.paused
                    && !l.sleeping
                    && !l.hidden
                    && !l.locked
            });
            if discard {
                remove(hwnd);
            }
            if restart == Some(true) {
                refresh(hwnd);
            }
            return true;
        }
        WM_TIMER if wp == RETRY => {
            unsafe {
                KillTimer(hwnd, RETRY);
            }
            if edit(hwnd, |l| l.state == State::Retry) == Some(true) {
                refresh(hwnd);
            }
            return true;
        }
        WM_SHOWWINDOW | WM_SIZE | WM_WTSSESSION_CHANGE | WM_POWERBROADCAST => {
            if edit(hwnd, |l| {
                let old = (l.hidden, l.sleeping, l.locked);
                match (msg, wp as u32) {
                    (WM_WTSSESSION_CHANGE, 7) => l.locked = true,
                    (WM_WTSSESSION_CHANGE, 8) => l.locked = false,
                    (WM_POWERBROADCAST, PBT_APMSUSPEND) => l.sleeping = true,
                    (
                        WM_POWERBROADCAST,
                        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND,
                    ) => l.sleeping = false,
                    (WM_SHOWWINDOW, _) => l.hidden = wp == 0,
                    (WM_SIZE, _) => {
                        l.hidden =
                            wp as u32 == SIZE_MINIMIZED || unsafe { IsWindowVisible(hwnd) } == 0
                    }
                    _ => {}
                }
                old != (l.hidden, l.sleeping, l.locked) && l.state != State::Static
            }) == Some(true)
            {
                refresh(hwnd);
            }
        }
        _ => return controls::event(hwnd, msg, p),
    }
    false
}
