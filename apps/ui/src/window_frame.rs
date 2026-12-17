//! Keep the native drag loop in charge of window geometry. GPUI 0.3 resizes
//! the DXGI swap chain synchronously on every WM_SIZE, even if it will draw
//! only the last size. Collapse bursts during an interactive edge drag only.
use crate::home;
use gpui::{Div, InteractiveElement, TitlebarOptions, Window, WindowControlArea, div};
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, InvalidateRect,
        MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS: usize = 0x484c5246;

/// Pair every transparent title bar with a `title_region()` in its view.
/// Windows has no system caption to drag when we draw the title ourselves.
pub(crate) fn custom_titlebar(title: &'static str) -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        ..Default::default()
    })
}

/// Let Windows handle dragging, snapping and double-clicks. Keep controls
/// outside this region, or use `.occlude()` on each interactive child.
pub(crate) fn title_region() -> Div {
    div().window_control_area(WindowControlArea::Drag)
}

#[derive(Default)]
struct Frame {
    initial: Option<LPARAM>,
    drag: Option<Drag>,
    saved: Option<fn(HWND)>,
}

struct Drag {
    interval: Duration,
    last: Option<Instant>,
    size: Option<LPARAM>,
    origin: Option<LPARAM>,
    replaying: bool,
}
thread_local! {
    static WINDOWS: RefCell<HashMap<HWND, Frame>> = RefCell::default();
}

pub(crate) fn install(w: &Window) {
    let Some(hwnd) = home::handle(w) else { return };
    if unsafe { SetWindowSubclass(hwnd, Some(frame_proc), SUBCLASS, 0) } != 0 {
        WINDOWS.with_borrow_mut(|all| {
            all.entry(hwnd).or_default();
        });
    }
}

pub(crate) fn on_resized(w: &Window, f: fn(HWND)) {
    if let Some(hwnd) = home::handle(w) {
        with_frame(hwnd, |frame| frame.saved = Some(f));
    }
}
pub(crate) fn resizing(w: &Window) -> bool {
    home::handle(w).is_some_and(|hwnd| {
        WINDOWS.with_borrow(|all| all.get(&hwnd).is_some_and(|frame| frame.drag.is_some()))
    })
}
fn with_frame<T>(hwnd: HWND, f: impl FnOnce(&mut Frame) -> T) -> Option<T> {
    WINDOWS.with_borrow_mut(|all| all.get_mut(&hwnd).map(f))
}
fn client_size(hwnd: HWND) -> Option<LPARAM> {
    let mut r = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut r) } == 0 || r.right <= 0 || r.bottom <= 0 {
        return None;
    }
    Some(((r.bottom as isize) << 16) | (r.right as isize & 0xffff))
}

fn interval(hwnd: HWND) -> Duration {
    // Query once on the first edge gesture, never in the paint path.
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let hz = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0
            && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
            && mode.dmDisplayFrequency > 1
        {
            mode.dmDisplayFrequency
        } else {
            60
        }
    };
    // Leave room for small variations in the compositor's scheduling.
    Duration::from_nanos(850_000_000 / u64::from(hz.clamp(60, 165)))
}

fn queue(hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
    with_frame(hwnd, |frame| {
        let Some(drag) = &mut frame.drag else {
            return false;
        };
        if drag.replaying {
            return false;
        }
        if msg == WM_SIZE {
            drag.size = Some(lp);
        } else {
            drag.origin = Some(lp);
        }
        true
    })
    .unwrap_or(false)
}

fn flush(hwnd: HWND) {
    let batch = with_frame(hwnd, |frame| {
        let drag = frame.drag.as_mut()?;
        if drag.replaying
            || (drag.size.is_none() && drag.origin.is_none())
            || drag.last.is_some_and(|last| last.elapsed() < drag.interval)
        {
            return None;
        }
        drag.last = Some(Instant::now());
        drag.replaying = true;
        Some((drag.size.take(), drag.origin.take()))
    })
    .flatten();
    let Some((size, origin)) = batch else { return };
    // No RefCell borrow is live while dispatching the native callbacks.
    unsafe {
        if let Some(lp) = size {
            SendMessageW(hwnd, WM_SIZE, SIZE_RESTORED as usize, lp);
        }
        if let Some(lp) = origin {
            SendMessageW(hwnd, WM_MOVE, 0, lp);
        }
    }
    with_frame(hwnd, |frame| {
        if let Some(drag) = &mut frame.drag {
            drag.replaying = false;
        }
    });
}

fn finish(hwnd: HWND) {
    let done = with_frame(hwnd, |frame| {
        let initial = frame.initial.take();
        let drag = frame.drag.take()?;
        Some((initial, drag.origin, frame.saved))
    })
    .flatten();
    let Some((initial, origin, saved)) = done else {
        return;
    };
    unsafe {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            return;
        }
        let Some(size) = client_size(hwnd) else {
            return;
        };
        // Deliver a final bounds notification even if the last frame landed
        // exactly on the release size: views can now rebuild deferred content.
        SendMessageW(hwnd, WM_SIZE, SIZE_RESTORED as usize, size);
        if let Some(lp) = origin {
            SendMessageW(hwnd, WM_MOVE, 0, lp);
        }
        if initial != Some(size)
            && let Some(save) = saved
        {
            save(hwnd);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ENTERSIZEMOVE => {
            let initial = client_size(hwnd);
            with_frame(hwnd, |frame| {
                frame.initial = initial;
                frame.drag = None;
            });
        }
        WM_SIZING => {
            if with_frame(hwnd, |frame| {
                frame.initial.is_some() && frame.drag.is_none()
            }) == Some(true)
            {
                let interval = interval(hwnd);
                with_frame(hwnd, |frame| {
                    frame.drag = Some(Drag {
                        interval,
                        last: None,
                        size: None,
                        origin: None,
                        replaying: false,
                    })
                });
            }
        }
        WM_SIZE if wp != SIZE_RESTORED as usize => {
            with_frame(hwnd, |frame| {
                frame.drag = None;
                frame.initial = None;
            });
        }
        WM_DPICHANGED => {
            // The suggested bounds supersede queued pixels. Let the DPI
            // transition run synchronously without ending a manual resize.
            let resume = with_frame(hwnd, |frame| {
                let drag = frame.drag.as_mut()?;
                drag.size = None;
                drag.origin = None;
                drag.last = None;
                Some(std::mem::replace(&mut drag.replaying, true))
            })
            .flatten();
            let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
            if let Some(prior) = resume {
                let interval = interval(hwnd);
                with_frame(hwnd, |frame| {
                    if let Some(drag) = &mut frame.drag {
                        drag.replaying = prior;
                        drag.interval = interval;
                    }
                });
            }
            return result;
        }
        WM_SIZE | WM_MOVE if queue(hwnd, msg, lp) => {
            // Windows has already applied the outer rectangle. Only GPUI's
            // rendering work is deferred. Its modal loop supplies WM_TIMER
            // and WM_PAINT, including when the pointer stops before release.
            return 0;
        }
        WM_PAINT | WM_TIMER => flush(hwnd),
        WM_EXITSIZEMOVE => finish(hwnd),
        WM_NCDESTROY => {
            WINDOWS.with_borrow_mut(|all| all.remove(&hwnd));
            unsafe {
                RemoveWindowSubclass(hwnd, Some(frame_proc), SUBCLASS);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
