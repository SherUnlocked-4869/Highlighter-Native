//! Run visibility changes on the GPUI owner thread. A tray request owns the
//! restore before it asks for a hide, even if the reply times out.
use super::*;
use std::{cell::Cell, sync::atomic::AtomicUsize};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute,
};

const ROOT: *const u16 = w!("Highlighter.Native.HomeRoot");
const REQUEST: *const u16 = w!("Highlighter.Native.CaptureRequest");
const VISIBILITY: u32 = WM_APP + 133;
const HIDE: isize = 1;
const RELEASE: isize = 2;
const UNCHANGED: usize = 1;
const HIDDEN: usize = 2;
const FOCUSED: usize = 3;
const FAILED: &str = "未能隐藏主界面，已取消截图";

// Home process. Only the root window installs this callback. Never use a
// window supplied in a message as the target of a visibility operation.
pub fn install_capture(handle: isize) {
    let window = handle as HWND;
    unsafe {
        let host = FindWindowW(HOST, null_mut());
        if !host.is_null()
            && GetWindowThreadProcessId(window, null_mut()) == GetCurrentThreadId()
            && SetWindowSubclass(window, Some(on_capture), VISIBILITY as usize, host as usize) != 0
        {
            SetPropW(window, ROOT, host);
        }
    }
}

#[derive(Clone, Copy)]
struct Held {
    window: HWND,
    token: usize,
    focused: bool,
    reset_transitions: bool,
    reset_affinity: bool,
}

thread_local! {
    static HELD: Cell<Option<Held>> = const { Cell::new(None) };
}

fn hide(window: HWND, token: usize) -> usize {
    unsafe {
        // A second hotkey may overtake an already queued restore. Transfer
        // ownership rather than treating our own hidden window as user-hidden.
        let mut held = if let Some(prior) = HELD.get().filter(|s| s.window == window) {
            Held { token, ..prior }
        } else {
            if IsWindowVisible(window) == 0 || IsIconic(window) != 0 {
                return UNCHANGED;
            }
            let attr = DWMWA_TRANSITIONS_FORCEDISABLED as u32;
            let mut prior = 0i32;
            let disable = 1i32;
            let mut affinity = WDA_NONE;
            // Some compositors support setting this attribute but not reading
            // it. This GPUI window starts with normal transitions.
            let disabled =
                DwmGetWindowAttribute(window, attr, (&raw mut prior).cast(), 4) >= 0 && prior != 0;
            Held {
                window,
                token,
                focused: GetForegroundWindow() == window,
                reset_transitions: !disabled
                    && DwmSetWindowAttribute(window, attr, (&raw const disable).cast(), 4) >= 0,
                reset_affinity: GetWindowDisplayAffinity(window, &mut affinity) != 0
                    && affinity == WDA_NONE
                    && SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) != 0,
            }
        };
        let visible = IsWindowVisible(window) != 0;
        if visible {
            held.focused = GetForegroundWindow() == window;
        }
        HELD.set(Some(held));
        if visible {
            ShowWindow(window, SW_HIDE);
        }
        // ShowWindow reports the previous visibility, not completion.
        if IsWindowVisible(window) != 0 {
            return 0;
        }
        if held.focused { FOCUSED } else { HIDDEN }
    }
}

fn release(window: HWND, token: usize, show: bool) {
    let Some(held) = HELD
        .get()
        .filter(|s| s.window == window && s.token == token)
    else {
        return;
    };
    HELD.set(None);
    unsafe {
        if held.reset_affinity {
            SetWindowDisplayAffinity(window, WDA_NONE);
        }
        if held.reset_transitions {
            let enable = 0i32;
            DwmSetWindowAttribute(
                window,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const enable).cast(),
                4,
            );
        }
        if !show || IsWindowVisible(window) != 0 || IsIconic(window) != 0 {
            return;
        }
        ShowWindow(window, if held.focused { SW_SHOW } else { SW_SHOWNA });
        if IsWindowVisible(window) == 0 {
            SetWindowPos(
                window,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        if held.focused {
            SetForegroundWindow(window);
        }
    }
}

unsafe extern "system" fn on_capture(
    window: HWND,
    message: u32,
    token: WPARAM,
    action: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if message == VISIBILITY {
            let active = || token != 0 && GetPropW(data as HWND, REQUEST) as usize == token;
            if action == HIDE && active() {
                let status = hide(window, token);
                // The tray may have abandoned the request while ShowWindow
                // dispatched focus/layout notifications. Never leave it hidden.
                if active() {
                    return status as isize;
                }
                release(window, token, true);
            } else if action == RELEASE && !active() {
                release(window, token, true);
            }
            return 0;
        }
        // A manual reopen (or the emergency asynchronous show) also ends
        // the temporary capture policy, without triggering a second show.
        if message == WM_SHOWWINDOW
            && token != 0
            && let Some(held) = HELD.get()
        {
            release(window, held.token, false);
        }
        if message == WM_NCDESTROY {
            if HELD.get().is_some_and(|s| s.window == window) {
                HELD.set(None);
            }
            RemovePropW(window, ROOT);
            RemoveWindowSubclass(window, Some(on_capture), id);
        }
        DefSubclassProc(window, message, token, action)
    }
}

// Tray process. The editor owns this guard until cancellation, conversion to
// a pin, handoff to the clipboard, or the end of a scrolling capture.
pub(super) fn registered(window: HWND) -> bool {
    let host = STATE.with_borrow(|s| s.icon.hWnd);
    !host.is_null() && unsafe { GetPropW(window, ROOT) == host }
}

pub(crate) struct HiddenHome {
    host: HWND,
    window: HWND,
    token: usize,
    focused: bool,
}

impl HiddenHome {
    pub(crate) fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window) != 0 }
    }
}

impl Drop for HiddenHome {
    fn drop(&mut self) {
        unsafe {
            if GetPropW(self.host, REQUEST) as usize != self.token {
                return;
            }
            RemovePropW(self.host, REQUEST);
            let mut pid = 0;
            if GetWindowThreadProcessId(self.window, &mut pid) == 0
                || !owns(pid)
                || !registered(self.window)
            {
                return;
            }
            if self.focused {
                AllowSetForegroundWindow(pid);
            }
            // This can run inside WM_DESTROY. Let the editor finish closing
            // before the home window takes focus, without a cross-thread wait.
            if PostMessageW(self.window, VISIBILITY, self.token, RELEASE) == 0
                && SendMessageTimeoutW(
                    self.window,
                    VISIBILITY,
                    self.token,
                    RELEASE,
                    SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                    350,
                    null_mut(),
                ) == 0
                && !self.visible()
            {
                ShowWindowAsync(self.window, SW_SHOWNA);
            }
        }
    }
}

pub(crate) fn hide_for_capture() -> Result<Option<HiddenHome>, &'static str> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let host = STATE.with_borrow(|s| (!s.include_home && s.child.is_some()).then_some(s.icon.hWnd));
    let Some(host) = host else { return Ok(None) };
    let Some(window) = home_window() else {
        return Ok(None);
    };
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    unsafe {
        if !registered(window)
            || !GetPropW(host, REQUEST).is_null()
            || SetPropW(host, REQUEST, token as HANDLE) == 0
        {
            return Err(FAILED);
        }
        let mut guard = HiddenHome {
            host,
            window,
            token,
            focused: false,
        };
        let mut status = 0;
        if SendMessageTimeoutW(
            window,
            VISIBILITY,
            token,
            HIDE,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            500,
            &mut status,
        ) == 0
        {
            return Err(FAILED);
        }
        match status {
            UNCHANGED => {
                RemovePropW(host, REQUEST);
                return Ok(None);
            }
            FOCUSED => guard.focused = true,
            HIDDEN => {}
            _ => return Err(FAILED),
        }
        // Count compositor time only from the owner thread's acknowledgement,
        // never from the moment a cross-process request was posted.
        let start = Instant::now();
        DwmFlush();
        std::thread::sleep(Duration::from_millis(50).saturating_sub(start.elapsed()));
        if DwmFlush() < 0 || guard.visible() || !owns_window(window) || !registered(window) {
            return Err(FAILED);
        }
        Ok(Some(guard))
    }
}
