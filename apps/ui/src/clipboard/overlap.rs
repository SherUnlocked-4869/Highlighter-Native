//! One synthetic query and a single host-supplied image. The session protocol
//! owns stdout. Only our window title signals frame readiness to the host.
use super::*;
use gpui::EntityInputHandler;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::*},
};

const QUERY: &str = "图片";
const INPUT_READY: &str = "Highlighter · 共存输入就绪";
const IMAGE_READY: &str = "Highlighter · 共存图片就绪";

fn fail(cx: &mut App, stage: &'static str) {
    eprintln!("overlap-panel failed stage={stage}");
    cx.quit();
}

fn isolated(panel: &Panel, w: &Window, cx: &App) -> bool {
    w.display(cx)
        .zip(cx.primary_display())
        .is_some_and(|(display, primary)| display.id() != primary.id())
        && panel.search.focus_handle(cx).is_focused(w)
        && !panel.search.read(cx).composing()
        && panel._inbox.is_some()
        && panel.recording.is_none()
        && !panel.media
        && !panel.reading
        && !panel.publishing
        && panel.pending_copy.is_none()
}

fn ready_panel(panel: &Panel, w: &Window, cx: &App) -> Option<HWND> {
    if !isolated(panel, w, cx)
        || w.is_window_active()
        || panel.search.read(cx).query() != QUERY
        || panel.query != QUERY
        || *panel.rows != panel.history.filtered(QUERY)
    {
        return None;
    }
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let mut pid = 0;
    unsafe {
        (GetWindowThreadProcessId(hwnd, &mut pid) == GetCurrentThreadId()
            && pid == std::process::id()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && GetActiveWindow() != hwnd
            && GetForegroundWindow() != hwnd)
            .then_some(hwnd)
    }
}

fn signal(hwnd: HWND, name: &str) -> bool {
    let title = platform_win::wide(name);
    let mut actual = [0u16; 64];
    unsafe {
        SetWindowTextW(hwnd, title.as_ptr()) != 0
            && GetWindowTextW(hwnd, actual.as_mut_ptr(), actual.len() as i32) as usize + 1
                == title.len()
            && actual[..title.len()] == title
    }
}

pub(super) fn start(view: Entity<Panel>, w: &mut Window, cx: &mut App) {
    let deadline = cx.background_executor().timer(Duration::from_secs(20));
    let timeout = cx.spawn(async move |cx| {
        deadline.await;
        cx.update(|cx| fail(cx, "deadline"));
    });
    w.on_next_frame(move |w, cx| {
        let panel = view.read(cx);
        if !isolated(panel, w, cx)
            || !panel.search.read(cx).query().is_empty()
            || panel.history.len() != 0
        {
            return fail(cx, "initial");
        }
        panel.search.clone().update(cx, |field, cx| {
            field.replace_text_in_range(None, QUERY, w, cx)
        });
        w.refresh();
        w.on_next_frame(move |w, cx| input_frame(view, timeout, w, cx));
    });
}

fn input_frame(view: Entity<Panel>, timeout: Task<()>, w: &mut Window, cx: &mut App) {
    let panel = view.read(cx);
    let Some(hwnd) = ready_panel(panel, w, cx) else {
        return fail(cx, "query");
    };
    if panel.history.len() != 0
        || panel.selected.is_some()
        || panel.preview
        || panel.recognition.busy()
    {
        return fail(cx, "empty");
    }
    // The existing test hook sends the actual request after RecognizeAsync
    // starts. No polling or wait for the engine's recognition result.
    let (tx, rx) = async_channel::bounded(1);
    view.update(cx, |this, _| this.on_ocr = Some(tx));
    if !signal(hwnd, INPUT_READY) {
        return fail(cx, "input-title");
    }
    let weak = view.downgrade();
    w.spawn(cx, async move |cx| {
        let issued = rx.recv().await.is_ok();
        let _ = cx.update(|w, cx| {
            if !issued {
                return fail(cx, "ocr-dispatch");
            }
            w.refresh();
            w.on_next_frame(move |w, cx| {
                drop(timeout);
                let Some(view) = weak.upgrade() else {
                    return fail(cx, "closed");
                };
                let panel = view.read(cx);
                if ready_panel(panel, w, cx) != Some(hwnd) || !has_fixture(panel) {
                    return fail(cx, "preview");
                }
                if !signal(hwnd, IMAGE_READY) {
                    fail(cx, "image-title");
                }
                // The host observes this title and closes our window.
            });
        });
    })
    .detach();
}

fn has_fixture(panel: &Panel) -> bool {
    let Some(item) = panel.selected.and_then(|id| panel.history.get(id)) else {
        return false;
    };
    let Content::Image(image) = &item.content else {
        return false;
    };
    let pixels = image.pixels().as_chunks::<4>().0;
    panel.history.len() == 1
        && panel.rows.as_slice() == [item.id]
        && panel.preview
        && (image.width(), image.height()) == (240, 130)
        && pixels.contains(&[255; 4])
        && pixels.contains(&[0, 0, 0, 255])
        && item
            .thumbnail
            .as_ref()
            .and_then(|t| t.as_bytes(0))
            .is_some_and(|bytes| !bytes.is_empty() && bytes.len() < image.pixels().len())
        && panel.large.as_ref().and_then(|v| v.as_bytes(0)) == Some(image.pixels())
}
