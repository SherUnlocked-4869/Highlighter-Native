//! Placement, lifetime and tray discovery for one selection result process.
use super::*;
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::{ERROR_SUCCESS, HANDLE, HWND, POINT},
        Graphics::Gdi::*,
        System::Registry::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const KEY: *const u16 = w!("Software\\Highlighter-Native\\Preferences");
const SIZE: *const u16 = w!("SelectionResultSize");

/// Use the one foreground grant from the initiating action. Raising a normal
/// window must not turn on the user's independent always-on-top preference.
pub(super) fn present(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return;
        }
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        );
        if GetForegroundWindow() != hwnd {
            SetForegroundWindow(hwnd);
        }
    }
}

fn preferred_size() -> gpui::Size<gpui::Pixels> {
    let mut value = 0u32;
    let mut len = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            SIZE,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        )
    };
    let (width, height) = (value & 0xffff, value >> 16);
    if status == ERROR_SUCCESS && (380..=10000).contains(&width) && (340..=10000).contains(&height)
    {
        size(px(width as f32), px(height as f32))
    } else {
        size(px(550.), px(560.))
    }
}

pub(super) fn restore_anchor() -> [i32; 4] {
    let mut cursor = POINT::default();
    unsafe {
        GetCursorPos(&mut cursor);
    }
    [
        cursor.x,
        cursor.y,
        cursor.x.saturating_add(1),
        cursor.y.saturating_add(1),
    ]
}

pub(super) fn options(cx: &App, [x, y, _, _]: [i32; 4]) -> Option<WindowOptions> {
    // The original action window centers on the strip's top-left corner.
    let anchor = POINT { x, y };
    let monitor = unsafe { MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST) };
    let display = cx
        .displays()
        .into_iter()
        .find(|d| u64::from(d.id()) == monitor as u64)
        .or_else(|| home::display(cx))?;
    // The bridge uses physical pixels. GPUI applies this display's scale to
    // the desktop origin too, including monitors to the left of primary.
    let area = display.visible_bounds();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let scale = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        (info.rcMonitor.right - info.rcMonitor.left) as f32 / f32::from(display.bounds().size.width)
    } else {
        1.
    };
    let preferred = preferred_size();
    let width = preferred.width.min(area.size.width);
    let height = preferred.height.min(area.size.height);
    let x = px(anchor.x as f32 / scale) - width / 2.;
    let top = px(anchor.y as f32 / scale);
    let below = top + px(48.);
    let y = if below + height > area.bottom() {
        top - height - px(12.)
    } else {
        below
    };
    let origin = gpui::point(
        x.min(area.right() - width).max(area.left()),
        y.max(area.top()),
    );
    Some(WindowOptions {
        display_id: Some(display.id()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            origin,
            size(width, height),
        ))),
        window_min_size: Some(size(px(380.).min(width), px(340.).min(height))),
        titlebar: window_frame::custom_titlebar(NAME),
        ..Default::default()
    })
}

impl Answer {
    // Transcripts only contain accepted questions. Hidden windows with
    // unsent edits must survive both host eviction and the idle timeout.
    fn keep_window(&self, cx: &App) -> bool {
        let input = self.input.read(cx);
        self.pinned
            || self.busy()
            || !self.recoverable
            || input.composing()
            || !input.query().is_empty()
    }

    pub(super) fn mark(&self, w: &Window, cx: &App) {
        if let Some(hwnd) = home::handle(w) {
            let state = if self.keep_window(cx) { 2usize } else { 1 };
            unsafe {
                SetPropW(hwnd, w!("Highlighter.SelectionAnswer"), state as HANDLE);
            }
        }
    }

    pub(super) fn pin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = home::handle(w) else { return };
        let z = if self.pinned {
            HWND_NOTOPMOST
        } else {
            HWND_TOPMOST
        };
        if unsafe {
            SetWindowPos(
                hwnd,
                z,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        } != 0
        {
            self.pinned = !self.pinned;
            self.mark(w, cx);
            cx.notify();
        }
    }

    pub(super) fn attach(w: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_appearance(w, |this, w, cx| {
            this.palette = Palette::load(w);
            cx.notify();
        })
        .detach();
        cx.observe_window_bounds(w, |this, w, _| {
            let s = w.bounds().size;
            if !w.is_maximized()
                && !w.is_fullscreen()
                && s != this.window_size
                && s.width >= px(380.)
                && s.height >= px(340.)
            {
                this.window_size = s;
                this.resized = true;
            }
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if !w.is_window_active() {
                this.stop_drag();
            }
            if w.is_window_active() {
                this.palette = Palette::load(w);
                this.reclaim = None;
                cx.notify();
            } else if !this.pinned {
                this.save_size();
                if let Some(hwnd) = home::handle(w) {
                    this.mark(w, cx);
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    // A hidden window still owns its in-flight round. Finish
                    // persists the transcript and re-arms reclamation if the
                    // user has not brought it back through the tray.
                    this.arm_reclaim(w, cx);
                }
            }
        })
        .detach();
    }

    pub(super) fn arm_reclaim(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.keep_window(cx) || w.is_window_active() {
            self.reclaim = None;
            return;
        }
        if self.reclaim.is_some() {
            return;
        }
        let timer = cx.background_executor().timer(Duration::from_secs(120));
        self.reclaim = Some(cx.spawn_in(w, async move |window, cx| {
            timer.await;
            let _ = window.update_in(cx, |this, w, cx| {
                if !this.keep_window(cx)
                    && !w.is_window_active()
                    && home::handle(w).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) == 0 })
                    && this
                        .link
                        .try_lock()
                        .is_ok_and(|mut pipe| pipe.reclaim_answer().is_ok())
                {
                    w.remove_window();
                }
            });
        }));
    }

    pub(super) fn save_size(&mut self) {
        if !self.resized {
            return;
        }
        let width = f32::from(self.window_size.width).round() as u32;
        let height = f32::from(self.window_size.height).round() as u32;
        let value = width.min(10000) | (height.min(10000) << 16);
        self.resized = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                SIZE,
                REG_DWORD,
                (&value as *const u32).cast(),
                4,
            ) != ERROR_SUCCESS
        };
    }
}
