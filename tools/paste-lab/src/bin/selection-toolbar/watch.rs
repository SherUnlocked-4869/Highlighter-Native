//! A single invocation watches only its source GUI thread. Notifications can
//! invalidate the original selection, never authorize reading another one.
use super::{Area, Target, intersects};
use std::cell::Cell;
use windows::Win32::{
    Foundation::HWND as Window,
    UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

thread_local! {
    static LIVE: Cell<Option<Target>> = const { Cell::new(None) };
    static LOADING: Cell<Option<usize>> = const { Cell::new(None) };
}

// Chromium may expose an unfocused shell while it publishes the focused
// document. Only defer one virtual focus notification on the exact renderer
// under the gesture. UIA must then bind the document before reading any text.
pub(super) struct LoadingDocument(pub usize);

impl LoadingDocument {
    pub fn start(renderer: usize) -> Self {
        LOADING.set(Some(renderer));
        Self(renderer)
    }
}

impl Drop for LoadingDocument {
    fn drop(&mut self) {
        LOADING.set(None);
    }
}

fn initial_focus(kind: u32, window: usize, object: i32, child: i32) -> bool {
    if kind == EVENT_OBJECT_FOCUS
        && object == OBJID_CLIENT
        && child < 0
        && LOADING.get() == Some(window)
    {
        LOADING.set(None);
        return true;
    }
    false
}

fn invalidates(target: Target, event: u32, hwnd: usize, object: i32) -> bool {
    // A quick switch away and back defeats snapshot comparisons. The hook
    // is scoped to the source thread, so even a return to that thread counts.
    if matches!(event, EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_FOCUS) {
        return true;
    }
    if hwnd != target.focus && hwnd != target.window {
        return false;
    }
    match event {
        EVENT_OBJECT_LOCATIONCHANGE => matches!(object, OBJID_WINDOW | OBJID_CLIENT),
        EVENT_OBJECT_VALUECHANGE => matches!(object, OBJID_CLIENT | OBJID_VSCROLL | OBJID_HSCROLL),
        EVENT_OBJECT_SELECTION..=EVENT_OBJECT_SELECTIONWITHIN
        | EVENT_OBJECT_TEXTSELECTIONCHANGED
        | EVENT_OBJECT_CONTENTSCROLLED => true,
        _ => false,
    }
}

unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    kind: u32,
    window: Window,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // OUTOFCONTEXT callbacks run on the installing message thread. Keep this
    // one-way so a late notification can never resurrect a dismissed bar.
    if !initial_focus(kind, window.0 as usize, object, child)
        && LIVE
            .get()
            .is_some_and(|t| invalidates(t, kind, window.0 as usize, object))
    {
        LIVE.set(None);
    }
}

#[test]
fn only_one_virtual_renderer_focus_can_be_deferred_during_discovery() {
    let focus = |hwnd, child| initial_focus(EVENT_OBJECT_FOCUS, hwnd, OBJID_CLIENT, child);
    assert!(!focus(5, -10));
    {
        let _guard = LoadingDocument::start(5);
        assert!(!focus(6, -10));
        assert!(!focus(5, 0));
        assert!(!initial_focus(
            EVENT_SYSTEM_FOREGROUND,
            5,
            OBJID_CLIENT,
            -10
        ));
        assert!(!initial_focus(EVENT_OBJECT_FOCUS, 5, OBJID_WINDOW, -10));
        assert!(focus(5, -10));
        assert!(!focus(5, -11));
    }
    drop(LoadingDocument::start(5));
    assert!(!focus(5, -12));
}

#[derive(PartialEq)]
struct Anchor {
    window: Area,
    focus: Area,
    caret: Option<(usize, Area)>,
}

impl Anchor {
    fn read(target: Target) -> Option<Self> {
        let bounds = |hwnd: usize| {
            let mut r = RECT::default();
            (unsafe { GetWindowRect(hwnd as HWND, &mut r) } != 0)
                .then_some(Area(r.left, r.top, r.right, r.bottom))
        };
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(target.thread, &mut info) } == 0
            || info.hwndActive as usize != target.window
            || info.hwndFocus as usize != target.focus
            || (!info.hwndCapture.is_null()
                && unsafe { GetAncestor(info.hwndCapture, GA_ROOT) } as usize == target.window)
        {
            return None;
        }
        let r = info.rcCaret;
        let window = bounds(target.window)?;
        Some(Self {
            window,
            focus: if target.focus == target.window {
                window
            } else {
                bounds(target.focus)?
            },
            caret: (!info.hwndCaret.is_null()).then_some((
                info.hwndCaret as usize,
                Area(r.left, r.top, r.right, r.bottom),
            )),
        })
    }
}

pub(super) struct Source {
    target: Target,
    anchor: Anchor,
    hooks: Vec<HWINEVENTHOOK>,
}

impl Source {
    pub fn start(target: Target, monitor: Area) -> Option<Self> {
        if !target.external(std::process::id()) {
            return None;
        }
        let anchor = Anchor::read(target)?;
        if !intersects(monitor, anchor.window) {
            return None;
        }
        let mut source = Self {
            target,
            anchor,
            hooks: Vec::with_capacity(5),
        };
        LIVE.set(Some(target));
        for (first, last) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_FOCUS, EVENT_OBJECT_SELECTIONWITHIN),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_VALUECHANGE, EVENT_OBJECT_VALUECHANGE),
            (
                EVENT_OBJECT_TEXTSELECTIONCHANGED,
                EVENT_OBJECT_CONTENTSCROLLED,
            ),
        ] {
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(event),
                    target.pid,
                    target.thread,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !hook.is_invalid() {
                source.hooks.push(hook);
            }
        }
        Some(source)
    }

    pub fn live(&self) -> bool {
        LIVE.get() == Some(self.target)
    }

    // Before the toolbar exists there is no GetMessage loop. Dispatch queued
    // out-of-context WinEvents and check for supersession before a slow retry.
    pub fn pending(&self, pipe: &platform_win::session::Pipe, mode: isize) -> bool {
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
        unsafe {
            let mut msg = MSG::default();
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            if !self.anchored() || GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
                return false;
            }
            let Some(host) = pipe.toolbar_window() else {
                return false;
            };
            platform_win::selection::toolbar_pending(host, std::process::id(), mode)
                && self.target.accepts(Target::current())
        }
    }

    // Providers need not raise every accessibility event. Compare only
    // geometry on the existing expiry timer, never poll UIA for selected text.
    pub fn anchored(&self) -> bool {
        self.live() && Anchor::read(self.target).is_some_and(|a| a == self.anchor)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        LIVE.set(None);
        for hook in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

#[test]
fn trial_a_selection_and_scroll_invalidate_but_blink_does_not() {
    let target = Target {
        window: 1,
        focus: 2,
        thread: 3,
        pid: 4,
        sequence: 5,
        owner: 0,
    };
    for (kind, window, object) in [
        (EVENT_SYSTEM_FOREGROUND, 1, OBJID_WINDOW),
        (EVENT_OBJECT_FOCUS, 3, OBJID_CLIENT),
        (EVENT_OBJECT_TEXTSELECTIONCHANGED, 2, OBJID_CLIENT),
        (EVENT_OBJECT_CONTENTSCROLLED, 1, OBJID_CLIENT),
        (EVENT_OBJECT_VALUECHANGE, 2, OBJID_VSCROLL),
        (EVENT_OBJECT_LOCATIONCHANGE, 1, OBJID_WINDOW),
    ] {
        assert!(invalidates(target, kind, window, object));
    }
    assert!(!invalidates(
        target,
        EVENT_OBJECT_LOCATIONCHANGE,
        2,
        OBJID_CARET
    ));
    assert!(!invalidates(
        target,
        EVENT_OBJECT_VALUECHANGE,
        3,
        OBJID_CLIENT
    ));
}
