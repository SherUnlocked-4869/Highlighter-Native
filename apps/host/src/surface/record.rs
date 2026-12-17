//! One-shot region recording started from a normal desktop screenshot. The
//! screenshot window hides for the countdown, hands its hidden-home guard to
//! the host until capture ends, and is restored if the session fails or is
//! cancelled before the first frame reaches the encoder.
use super::*;
use crate::recording::{self, RegionTarget};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;

struct Pending {
    window: HWND,
    token: usize,
    first_frame: bool,
    hidden_home: Option<crate::home::HiddenHome>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Pending>> = const { RefCell::new(None) };
}
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

/// A screenshot window hidden while its region recording is still preparing
/// must not be brought back by another capture hotkey.
pub(super) fn pending_window(hwnd: HWND) -> bool {
    ACTIVE.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|pending| pending.window == hwnd && !pending.first_frame)
    })
}

fn feedback(hwnd: HWND, message: &'static str) {
    update(hwnd, |c| c.editor.status = Some(message));
    unsafe {
        SetTimer(hwnd, FEEDBACK, 3200, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn monitor_identity(screen: Area) -> Option<(String, [i32; 4])> {
    if !placement::full_display(screen) {
        return None;
    }
    let right = screen.x.checked_add(screen.w)?;
    let bottom = screen.y.checked_add(screen.h)?;
    let rect = RECT {
        left: screen.x,
        top: screen.y,
        right,
        bottom,
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) } == 0 {
        return None;
    }
    let actual = info.monitorInfo.rcMonitor;
    if (actual.left, actual.top, actual.right, actual.bottom)
        != (rect.left, rect.top, rect.right, rect.bottom)
    {
        return None;
    }
    let end = info.szDevice.iter().position(|c| *c == 0).unwrap_or(info.szDevice.len());
    let id = String::from_utf16_lossy(&info.szDevice[..end]);
    (!id.is_empty()).then_some((id, [rect.left, rect.top, rect.right, rect.bottom]))
}

fn region_target(screen: Area, selection: Area) -> Result<RegionTarget, &'static str> {
    if selection.w <= 0 || selection.h <= 0 {
        return Err(recording::REGION_EXPIRED);
    }
    let (monitor_id, monitor_rect) =
        monitor_identity(screen).ok_or(recording::REGION_EXPIRED)?;
    let left = i64::from(screen.x) + i64::from(selection.x);
    let top = i64::from(screen.y) + i64::from(selection.y);
    let right = left + i64::from(selection.w);
    let bottom = top + i64::from(selection.h);
    let [display_left, display_top, display_right, display_bottom] =
        monitor_rect.map(i64::from);
    if left < display_left
        || top < display_top
        || right > display_right
        || bottom > display_bottom
    {
        return Err(recording::REGION_EXPIRED);
    }
    let coordinate = |value: i64| i32::try_from(value).map_err(|_| recording::REGION_EXPIRED);
    Ok(RegionTarget {
        monitor_id,
        monitor_rect,
        selection: [
            coordinate(left)?,
            coordinate(top)?,
            coordinate(right)?,
            coordinate(bottom)?,
        ],
    })
}

fn confirm_marked(hwnd: HWND) -> bool {
    let body = format!(
        "{}\n\n{}",
        tr("区域录制将忽略当前标注，是否继续？"),
        tr("马赛克和遮挡不会保护视频里的内容。")
    );
    let body = wide(&body);
    let title = wide(tr("区域录制"));
    unsafe {
        MessageBoxW(
            hwnd,
            body.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

fn hide_window(hwnd: HWND) -> bool {
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        if IsWindowVisible(hwnd) != 0 {
            return false;
        }
        let start = Instant::now();
        DwmFlush();
        let wait = Duration::from_millis(50).saturating_sub(start.elapsed());
        if !wait.is_zero() {
            thread::sleep(wait);
        }
        DwmFlush() >= 0 && IsWindowVisible(hwnd) == 0
    }
}

fn restore(hwnd: HWND, message: Option<&'static str>) {
    unsafe {
        if IsWindow(hwnd) == 0 {
            return;
        }
        if let Some(message) = message {
            update(hwnd, |c| c.editor.status = Some(message));
            SetTimer(hwnd, FEEDBACK, 3200, None);
        }
        if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn start(hwnd: HWND) {
    if recording::status().active() || ACTIVE.with_borrow(|slot| slot.is_some()) {
        feedback(hwnd, "已有录制正在进行");
        return;
    }
    let Some((screen, selection, marked)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        if c.pinned
            || c.editor.whiteboard
            || c.editor.reedit.is_some()
            || !c.editing
            || !c.pass.interactive()
            || c.editor.busy()
            || c.editor.composing
        {
            return None;
        }
        Some((c.screen, c.selection, c.editor.marked()))
    }) else {
        return;
    };
    let target = match region_target(screen, selection) {
        Ok(target) => target,
        Err(message) => {
            feedback(hwnd, message);
            return;
        }
    };
    if marked && !confirm_marked(hwnd) {
        return;
    }
    // The dialog can dispatch messages. Re-check that this exact window and
    // selection still exist, and that another recording did not start.
    let still_valid = CANVASES.with_borrow(|all| {
        all.get(&hwnd).is_some_and(|c| {
            !c.pinned
                && !c.editor.whiteboard
                && c.editor.reedit.is_none()
                && c.editing
                && c.pass.interactive()
                && c.screen == screen
                && c.selection == selection
        })
    }) && session::foreground(hwnd);
    if !still_valid {
        return;
    }
    if recording::status().active() {
        feedback(hwnd, "已有录制正在进行");
        return;
    }
    let host = crate::STATE.with_borrow(|state| state.icon.hWnd);
    if host.is_null() {
        feedback(hwnd, "录制状态不可用");
        return;
    }
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let prepared = match recording::prepare_region(target, host as usize, token) {
        Ok(prepared) => prepared,
        Err(message) => {
            feedback(hwnd, message);
            return;
        }
    };
    if !hide_window(hwnd) {
        restore(hwnd, Some("无法隐藏截图窗口，已取消区域录制"));
        return;
    }
    match recording::start_region(prepared) {
        Ok(()) => {
            ACTIVE.with_borrow_mut(|slot| {
                *slot = Some(Pending {
                    window: hwnd,
                    token,
                    first_frame: false,
                    hidden_home: None,
                });
            });
        }
        Err(message) => restore(hwnd, Some(message)),
    }
}

/// Called on the host thread for notices posted by the recording worker.
/// Stale session tokens are ignored. The first encoded frame transfers the
/// screenshot's hidden-home guard and destroys the screenshot window; any
/// pre-first-frame cancellation or failure restores the same window instead.
pub(crate) fn event(token: usize, kind: usize) -> isize {
    let Some(mut pending) = ACTIVE.with_borrow_mut(|slot| {
        if slot.as_ref().is_some_and(|pending| pending.token == token) {
            slot.take()
        } else {
            None
        }
    }) else {
        return 0;
    };
    match kind {
        recording::REGION_FIRST_FRAME => {
            if !pending.first_frame {
                pending.first_frame = true;
                if unsafe { IsWindow(pending.window) } != 0 {
                    let hidden = CANVASES.with_borrow_mut(|all| {
                        all.get_mut(&pending.window)
                            .and_then(|c| c.editor.hidden_home.take())
                    });
                    if hidden.is_some() {
                        pending.hidden_home = hidden;
                    }
                    unsafe {
                        DestroyWindow(pending.window);
                    }
                }
            }
            ACTIVE.with_borrow_mut(|slot| *slot = Some(pending));
        }
        recording::REGION_FINISHED => {
            let status = recording::status();
            let error = (status.phase == recording::PHASE_ERROR).then_some(status.error_code);
            if !pending.first_frame {
                restore(pending.window, error.map(recording::error_key));
            } else if let Some(code) = error {
                crate::tools::surface_notice(recording::error_key(code));
            }
            drop(pending.hidden_home);
        }
        _ => ACTIVE.with_borrow_mut(|slot| *slot = Some(pending)),
    }
    0
}
