//! Snap against the frozen desktop's window order. The helper only refines
//! geometry inside one window, never the covering screenshot popup.
use super::*;
use crate::ui_process::UiChild;
use platform_win::session::regions::{Bounds, Query};
use std::sync::{
    Arc, OnceLock,
    mpsc::{self, Receiver, SyncSender},
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};

pub(super) const READY: u32 = WM_APP + 134;
pub(super) const DWELL: usize = 110;
pub(super) const TIMEOUT: usize = 111;

struct Target {
    window: usize,
    pid: u32,
    physical: Area,
    frame: Area,
    client: Option<Area>,
}

fn contains(a: Area, (x, y): Pt) -> bool {
    (a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y)
}

fn clip(screen: Area, bounds: Area, [l, t, r, b]: Bounds) -> Option<Area> {
    let x = l.saturating_sub(screen.x).max(bounds.x);
    let y = t.saturating_sub(screen.y).max(bounds.y);
    let w = r
        .saturating_sub(screen.x)
        .min(bounds.x + bounds.w)
        .saturating_sub(x);
    let h = b
        .saturating_sub(screen.y)
        .min(bounds.y + bounds.h)
        .saturating_sub(y);
    (w >= 8 && h >= 8).then_some(Area { x, y, w, h })
}

fn target(hwnd: HWND, screen: Area) -> Option<Target> {
    unsafe {
        if IsWindowVisible(hwnd) == 0
            || !modes::application_window(hwnd)
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0
        {
            return None;
        }
        let (pid, raw) = modes::bounds(hwnd)?;
        if GetWindowTextLengthW(hwnd) <= 0 {
            return None;
        }
        let mut rect = RECT::default();
        let frame = if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        ) >= 0
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            [rect.left, rect.top, rect.right, rect.bottom]
        } else {
            [raw.x, raw.y, raw.x + raw.w, raw.y + raw.h]
        };
        let frame = clip(
            screen,
            Area {
                x: 0,
                y: 0,
                ..screen
            },
            frame,
        )?;
        let mut origin = POINT::default();
        let client =
            if GetClientRect(hwnd, &mut rect) != 0 && ClientToScreen(hwnd, &mut origin) != 0 {
                clip(
                    screen,
                    frame,
                    [
                        origin.x,
                        origin.y,
                        origin.x.saturating_add(rect.right),
                        origin.y.saturating_add(rect.bottom),
                    ],
                )
            } else {
                None
            };
        Some(Target {
            window: hwnd as usize,
            pid,
            physical: raw,
            frame,
            client,
        })
    }
}

// The GUI owns the job even while the reader is stuck inside a pipe read.
// Dropping the last strong reference kills the worker and unblocks that read.
struct Worker {
    request: SyncSender<Query>,
    result: Receiver<(Query, Vec<Bounds>)>,
    _job: Arc<OnceLock<UiChild>>,
}

impl Worker {
    fn start(hwnd: HWND) -> Option<Self> {
        let (request, requests) = mpsc::sync_channel::<Query>(1);
        let (results, result) = mpsc::sync_channel(1);
        let job = Arc::new(OnceLock::new());
        let owner = Arc::downgrade(&job);
        let notify = hwnd as usize;
        std::thread::Builder::new()
            .name("capture-regions".into())
            .spawn(move || -> Option<()> {
                let exe = std::env::current_exe()
                    .ok()?
                    .with_file_name("selection-toolbar.exe");
                let mut child = UiChild::spawn(&exe, &["--capture-regions"], true).ok()?;
                let mut output = child.stdin.take()?;
                let mut input = child.stdout.take()?;
                owner.upgrade()?.set(child).ok()?;
                while let Ok(q) = requests.recv() {
                    let rects = q.ask(&mut output, &mut input).ok()?;
                    results.try_send((q, rects)).ok()?;
                    if unsafe { PostMessageW(notify as HWND, READY, 0, 0) } == 0 {
                        break;
                    }
                }
                Some(())
            })
            .ok()?;
        Some(Self {
            request,
            result,
            _job: job,
        })
    }
}

pub(super) struct Regions {
    pub(super) monitors: Option<monitor_choice::Choice>,
    screen: Area,
    windows: Vec<Target>,
    point: Option<Pt>,
    tracking: bool,
    tolerance: i64,
    target: Option<usize>,
    choices: Vec<Area>,
    level: usize,
    wheel_choice: bool,
    worker: Option<Worker>,
    pending: bool,
    unavailable: bool,
    dragging: bool,
}

impl Regions {
    pub(super) fn new(hwnd: HWND, screen: Area, dpi: i32) -> Box<Self> {
        unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> i32 {
            let snap = unsafe { &mut *(lp as *mut Regions) };
            if let Some(item) = target(hwnd, snap.screen) {
                snap.windows.push(item);
            }
            (snap.windows.len() < 256) as _
        }
        let mut regions = Box::new(Self {
            monitors: None,
            screen,
            windows: Vec::new(),
            point: None,
            tracking: false,
            tolerance: i64::from((6 * dpi + 48) / 96),
            target: None,
            choices: Vec::new(),
            level: 0,
            wheel_choice: false,
            worker: None,
            pending: false,
            unavailable: false,
            dragging: false,
        });
        unsafe {
            EnumWindows(Some(collect), (&raw mut *regions) as LPARAM);
        }
        regions.reset(hwnd);
        regions
    }

    pub(super) fn reset(&mut self, hwnd: HWND) {
        self.stop(hwnd);
        self.dragging = false;
        let mut at = POINT::default();
        if unsafe { GetCursorPos(&mut at) } != 0 {
            self.hover(hwnd, (at.x - self.screen.x, at.y - self.screen.y));
        }
    }

    // The mask froze this Z order before it was shown. Never infer the
    // original window from the position of a pin after a move or zoom.
    pub(super) fn covering_window(&self, crop: Area) -> Option<(usize, u32, Area)> {
        let first = self.windows.iter().find(|w| {
            w.frame.x < crop.x + crop.w && w.frame.x + w.frame.w > crop.x
                && w.frame.y < crop.y + crop.h && w.frame.y + w.frame.h > crop.y
        })?;
        (contains(first.frame, (crop.x, crop.y))
            && contains(first.frame, (crop.x + crop.w - 1, crop.y + crop.h - 1)))
            .then_some((first.window, first.pid, first.physical))
    }

    pub(super) fn current(&self) -> Option<Area> {
        self.choices.get(self.level).copied()
    }

    fn moved(&self, hwnd: HWND, before: Option<Area>) {
        match (before, self.current()) {
            (Some(a), Some(b)) if a != b => mask::moved(hwnd, a, b),
            (Some(a), None) | (None, Some(a)) => mask::moved(
                hwnd,
                a,
                Area {
                    x: a.x,
                    y: a.y,
                    ..Area::default()
                },
            ),
            _ => {}
        }
    }

    fn candidates(&mut self, point: Pt, details: Option<Vec<Bounds>>) {
        let index = self.windows.iter().position(|w| contains(w.frame, point));
        if index != self.target || details.is_some() {
            self.choices.clear();
        } else {
            self.choices.retain(|&a| contains(a, point));
        }
        self.target = index;
        let Some(i) = index else { return };
        let window = &self.windows[i];
        self.choices.push(window.frame);
        self.choices
            .extend(window.client.filter(|&a| contains(a, point)));
        if let Some(rects) = details {
            self.choices.extend(
                rects
                    .into_iter()
                    .filter_map(|b| clip(self.screen, window.frame, b))
                    .filter(|&a| contains(a, point)),
            );
        }
        self.choices
            .sort_unstable_by_key(|a| (i64::from(a.w) * i64::from(a.h), a.x, a.y, a.w));
        self.choices.dedup();
    }

    pub(super) fn hover(&mut self, hwnd: HWND, p: Pt) {
        if self.dragging {
            return;
        }
        if p.0 < 0 || p.1 < 0 {
            self.tracking = false;
        } else if !self.tracking && unsafe { IsWindowVisible(hwnd) } != 0 {
            self.tracking = unsafe {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                }) != 0
            };
        }
        if self.point == Some(p) {
            return;
        }
        // A small motion while clicking must not undo a deliberate wheel step.
        if self.wheel_choice
            && self.point.is_some_and(|origin| self.near(origin, p))
            && self.current().is_some_and(|a| contains(a, p))
            && self.target == self.windows.iter().position(|w| contains(w.frame, p))
        {
            return;
        }
        let before = self.current();
        self.point = Some(p);
        self.level = 0;
        self.wheel_choice = false;
        self.candidates(p, None);
        self.moved(hwnd, before);
        if !self.pending {
            self.defer(hwnd);
        }
    }

    fn defer(&self, hwnd: HWND) {
        unsafe {
            KillTimer(hwnd, DWELL);
            if !self.unavailable && self.target.is_some() {
                SetTimer(hwnd, DWELL, 40, None);
            }
        }
    }

    pub(super) fn wheel(&mut self, hwnd: HWND, point: Pt, delta: i16) {
        self.hover(hwnd, (point.0 - self.screen.x, point.1 - self.screen.y));
        if delta == 0 || self.choices.len() < 2 {
            return;
        }
        let before = self.current();
        if delta > 0 {
            self.level = (self.level + 1).min(self.choices.len() - 1);
        } else {
            self.level = self.level.saturating_sub(1);
        }
        self.wheel_choice |= self.current() != before;
        self.moved(hwnd, before);
    }

    pub(super) fn event(&mut self, hwnd: HWND, msg: u32, wp: usize) {
        if msg == READY {
            let Some((q, rects)) = self.worker.as_ref().and_then(|w| w.result.try_recv().ok())
            else {
                return;
            };
            unsafe {
                KillTimer(hwnd, TIMEOUT);
            }
            self.pending = false;
            let p = (q.x - self.screen.x, q.y - self.screen.y);
            if self.point == Some(p) {
                let before = self.current();
                self.candidates(p, Some(rects));
                if self.wheel_choice {
                    self.level = self
                        .choices
                        .iter()
                        .position(|&a| Some(a) == before)
                        .unwrap_or(0);
                }
                self.moved(hwnd, before);
            } else {
                self.defer(hwnd);
            }
            return;
        }
        unsafe {
            KillTimer(hwnd, wp);
        }
        if wp == TIMEOUT {
            if self.pending {
                self.pending = false;
                self.worker = None;
                self.unavailable = true;
            }
            return;
        }
        let (Some(index), Some(p)) = (self.target, self.point) else {
            return;
        };
        if self.pending || self.unavailable {
            return;
        }
        let window = &self.windows[index];
        let q = Query {
            window: window.window,
            pid: window.pid,
            x: p.0 + self.screen.x,
            y: p.1 + self.screen.y,
        };
        let first = self.worker.is_none();
        if first {
            self.worker = Worker::start(hwnd);
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|w| w.request.try_send(q).is_ok())
            && unsafe { SetTimer(hwnd, TIMEOUT, if first { 650 } else { 350 }, None) } != 0
        {
            self.pending = true;
        } else {
            self.unavailable = true;
            self.worker = None;
        }
    }

    /// Freeze exactly the visible preview until the user clicks or drags.
    pub(super) fn press(&mut self, hwnd: HWND, p: Pt) {
        if !self.current().is_some_and(|a| contains(a, p)) {
            self.hover(hwnd, p);
        }
        self.pause(hwnd);
    }

    fn pause(&mut self, hwnd: HWND) {
        unsafe {
            KillTimer(hwnd, DWELL);
            KillTimer(hwnd, TIMEOUT);
        }
        self.pending = false;
        self.worker = None;
        self.point = None;
        self.target = None;
    }

    pub(super) fn stop(&mut self, hwnd: HWND) {
        if self.dragging {
            return;
        }
        self.pause(hwnd);
        self.choices.clear();
        self.level = 0;
        self.dragging = true;
    }

    fn near(&self, start: Pt, p: Pt) -> bool {
        i64::from(p.0 - start.0).pow(2) + i64::from(p.1 - start.1).pow(2)
            <= self.tolerance * self.tolerance
    }

    pub(super) fn selecting(&self, start: Pt, p: Pt, draft: Area) -> bool {
        // A valid manual crop takes priority even at high DPI.
        !self.dragging && (draft.w < 8 || draft.h < 8) && self.near(start, p)
    }
}
