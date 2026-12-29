//! Native caption hit targets and interactive resizing for GPUI windows.
//! GPUI 0.3 resizes the DXGI swap chain synchronously for every WM_SIZE.
//! Keep only the latest bounds between draws during an edge drag.
use crate::home;
use gpui::{Div, InteractiveElement, Pixels, TitlebarOptions, Window, WindowControlArea, div, px};
use platform_win::locale;
use std::{cell::RefCell, collections::HashMap, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS: usize = 0x484c5246;
const MOTION_CHANGED: u32 = WM_APP + 139;
const LANGUAGE_VIEW: *const u16 = windows_sys::core::w!("Highlighter.Native.LanguageView");

/// Notify only Native windows, including parked ones. No text or pointers
/// cross processes. Each receiver reloads its own saved preference.
pub(crate) fn broadcast_language() {
    unsafe {
        let host = FindWindowW(platform_win::HOST, null());
        if !host.is_null() {
            PostMessageW(host, locale::CHANGED, 0, 0);
        }
    }
    broadcast(locale::CHANGED);
}

pub(crate) fn broadcast_motion() {
    broadcast(MOTION_CHANGED);
}

fn broadcast(message: u32) {
    unsafe extern "system" fn visit(hwnd: HWND, msg: LPARAM) -> i32 {
        unsafe {
            if !GetPropW(hwnd, LANGUAGE_VIEW).is_null() {
                PostMessageW(hwnd, msg as u32, 0, 0);
            }
        }
        1
    }
    unsafe { EnumWindows(Some(visit), message as LPARAM); }
}

/// Pair every transparent title bar with a `title_region()` in its view.
/// Windows has no system caption to drag when we draw the title ourselves.
pub(crate) fn custom_titlebar(title: &'static str) -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        ..Default::default()
    })
}

/// Each UI process must have the contrast and animation policy before the
/// first window is built. A parked tool may not receive activation until later.
pub(crate) fn run(start: impl FnOnce(&mut gpui::App) + 'static) {
    gpui_platform::application().run(move |cx| {
        crate::motion::refresh(cx);
        start(cx);
    });
}

/// Standalone image tools acknowledge the host only after GPUI has opened
/// and activated their window. Closing it also ends the tool process.
pub(crate) fn run_tool<V: gpui::Render + 'static>(
    title: &'static str,
    initial: [f32; 2],
    minimum: [f32; 2],
    init: fn(&mut gpui::App),
    build: impl FnOnce(&mut Window, &mut gpui::Context<V>) -> V + 'static,
    ready: impl FnOnce() -> std::io::Result<()> + 'static,
) {
    use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, size};
    run(move |cx: &mut gpui::App| {
        init(cx);
        let Some(display) = home::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds().size;
        let fit = |[w, h]: [f32; 2]| size(px(w).min(area.width), px(h).min(area.height));
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(
            WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(display_id, fit(initial), cx))),
                window_min_size: Some(fit(minimum)),
                titlebar: custom_titlebar(title),
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| build(w, cx)),
        );
        cx.spawn(async move |cx| {
            if window.await.is_ok() {
                cx.update(|cx| cx.activate(true));
                if ready().is_ok() {
                    return;
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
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
    language: Option<async_channel::Sender<()>>,
}

#[derive(Default)]
struct Drag {
    breakpoint_width: Option<Pixels>,
    size: Option<LPARAM>,
    origin: Option<LPARAM>,
    replaying: bool,
}
thread_local! {
    static WINDOWS: RefCell<HashMap<HWND, Frame>> = RefCell::default();
}

pub(crate) fn install<T: 'static>(
    w: &mut Window,
    cx: &mut gpui::Context<T>,
    title: Option<&'static str>,
) {
    let Some(hwnd) = home::handle(w) else { return };
    if unsafe { SetWindowSubclass(hwnd, Some(frame_proc), SUBCLASS, 0) } != 0 {
        let (tx, rx) = async_channel::bounded(1);
        WINDOWS.with_borrow_mut(|all| {
            all.entry(hwnd).or_default().language = Some(tx);
        });
        unsafe { SetPropW(hwnd, LANGUAGE_VIEW, hwnd) };
        cx.spawn_in(w, async move |view, cx| {
            while rx.recv().await.is_ok() {
                if view
                    .update_in(cx, |_, w, cx| {
                        crate::motion::refresh(cx);
                        locale::reload();
                        if let Some(title) = title {
                            w.set_window_title(locale::tr(title));
                        }
                        cx.refresh_windows();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    cx.observe_window_activation(w, |_, w, cx| {
        if w.is_window_active() {
            crate::motion::refresh(cx);
        }
    }).detach();
    // GPUI also delivers the initial appearance after drawing the first scene.
    // Only a real change needs to invalidate the palette and request a redraw.
    let mut appearance = w.appearance();
    cx.observe_window_appearance(w, move |_, w, cx| {
        if appearance != w.appearance() {
            appearance = w.appearance();
            crate::palette::invalidate();
            cx.notify();
        }
    }).detach();
    // Close the gap between process launch and message subscription.
    locale::reload();
    if let Some(title) = title {
        w.set_window_title(locale::tr(title));
    }
}

pub(crate) fn on_resized(w: &Window, f: fn(HWND)) {
    if let Some(hwnd) = home::handle(w) {
        with_frame(hwnd, |frame| frame.saved = Some(f));
    }
}

pub(crate) fn logical_client_size(hwnd: HWND) -> Option<(u16, u16)> {
    let mut client = RECT::default();
    unsafe {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 || GetClientRect(hwnd, &mut client) == 0 {
            return None;
        }
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
        let logical = |n: i32| ((n.saturating_mul(96) + dpi / 2) / dpi).clamp(0, 65535) as u16;
        Some((logical(client.right), logical(client.bottom)))
    }
}

pub(crate) fn resizing(w: &Window) -> bool {
    home::handle(w).is_some_and(|hwnd| {
        WINDOWS.with_borrow(|all| all.get(&hwnd).is_some_and(|frame| frame.drag.is_some()))
    })
}

/// Only for layout choices such as one vs. two panes. Keep the previous
/// choice through small reversals near a breakpoint. Always size the actual
/// controls and images against the live viewport, even during the gesture.
pub(crate) fn breakpoint_width(w: &Window) -> Pixels {
    let width = w.viewport_size().width;
    let Some(hwnd) = home::handle(w) else {
        return width;
    };
    let scale = w.scale_factor();
    with_frame(hwnd, |frame| {
        let Some(drag) = &mut frame.drag else {
            return width;
        };
        let stable = drag.breakpoint_width.get_or_insert_with(|| {
            frame
                .initial
                .map_or(width, |lp| px((lp & 0xffff) as f32 / scale))
        });
        if width > *stable + px(12.) || width < *stable - px(12.) {
            *stable = width;
        }
        *stable
    })
    .unwrap_or(width)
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
        if drag.replaying || (drag.size.is_none() && drag.origin.is_none()) {
            return None;
        }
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
        locale::CHANGED | MOTION_CHANGED | WM_SETTINGCHANGE => {
            with_frame(hwnd, |frame| {
                if let Some(tx) = &frame.language {
                    let _ = tx.try_send(());
                }
            });
            if msg != WM_SETTINGCHANGE {
                return 0;
            }
        }
        WM_ENTERSIZEMOVE => {
            let initial = client_size(hwnd);
            with_frame(hwnd, |frame| {
                frame.initial = initial;
                frame.drag = None;
            });
        }
        WM_SIZING => {
            with_frame(hwnd, |frame| {
                if frame.initial.is_some() {
                    frame.drag.get_or_insert_with(Drag::default);
                }
            });
        }
        WM_WINDOWPOSCHANGING if lp != 0 => {
            // GPUI repaints the whole client area. Copying the old client
            // pixels first can shift the page when dragging the top/left.
            if with_frame(hwnd, |frame| {
                frame.drag.as_ref().is_some_and(|drag| !drag.replaying)
            }) == Some(true)
            {
                let pos = unsafe { &mut *(lp as *mut WINDOWPOS) };
                if pos.flags & SWP_NOSIZE == 0 {
                    pos.flags |= SWP_NOCOPYBITS;
                }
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
                drag.breakpoint_width = None;
                Some(std::mem::replace(&mut drag.replaying, true))
            })
            .flatten();
            let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
            if let Some(prior) = resume {
                with_frame(hwnd, |frame| {
                    if let Some(drag) = &mut frame.drag {
                        drag.replaying = prior;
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
        // Both messages can draw. A second time gate here lets GPUI paint
        // a stale viewport inside a window that Windows has already resized.
        WM_PAINT | WM_TIMER => flush(hwnd),
        WM_EXITSIZEMOVE => finish(hwnd),
        WM_NCDESTROY => {
            WINDOWS.with_borrow_mut(|all| all.remove(&hwnd));
            unsafe {
                RemovePropW(hwnd, LANGUAGE_VIEW);
                RemoveWindowSubclass(hwnd, Some(frame_proc), SUBCLASS);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
