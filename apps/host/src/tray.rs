use super::*;
use windows_sys::Win32::Graphics::Gdi::*;

pub(super) const TIMER: usize = 21;
const KEY_SELECT: u32 = WM_USER + 1; // NIN_KEYSELECT

#[derive(Default)]
pub(super) struct Click {
    pending: Option<(POINT, Instant)>,
    after_double: bool,
}

pub(super) fn install(icon: &NOTIFYICONDATAW) -> bool {
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, icon) == 0 {
            return false;
        }
        let mut version = *icon;
        version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &version);
        true
    }
}

fn anchor(hwnd: HWND, packed: Option<usize>) -> POINT {
    if let Some(bits) = packed {
        let x = bits as i16 as i32;
        let y = (bits >> 16) as i16 as i32;
        if (x, y) != (-1, -1) {
            return POINT { x, y };
        }
    }
    let mut cursor = POINT::default();
    unsafe {
        let icon = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let mut rect = RECT::default();
        if Shell_NotifyIconGetRect(&icon, &mut rect) >= 0 {
            return POINT {
                x: rect.left + (rect.right - rect.left) / 2,
                y: rect.top + (rect.bottom - rect.top) / 2,
            };
        }
        GetCursorPos(&mut cursor);
    }
    cursor
}

pub(super) fn menu_position(mut p: POINT) -> (POINT, u32) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return (p, 0);
        }
    }
    let r = info.rcWork;
    if r.right <= r.left || r.bottom <= r.top {
        return (p, 0);
    }
    p.x = p.x.clamp(r.left, r.right - 1);
    p.y = p.y.clamp(r.top, r.bottom - 1);
    let mut flags = 0;
    if p.x - r.left > r.right - p.x {
        flags |= TPM_RIGHTALIGN;
    }
    if p.y - r.top > r.bottom - p.y {
        flags |= TPM_BOTTOMALIGN;
    }
    (p, flags)
}

pub(super) fn event(hwnd: HWND, wp: usize, lp: isize) -> isize {
    let message = lp as u32 & 0xffff;
    let v4 = lp as u32 >> 16 == 1;
    // Version 4 delivers both mouse notifications and WM_CONTEXTMENU.
    // Legacy callbacks have no coordinates and only deliver WM_RBUTTONUP.
    match message {
        WM_LBUTTONDOWN => STATE.with_borrow_mut(|s| s.click.after_double = false),
        WM_LBUTTONDBLCLK => {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            STATE.with_borrow_mut(|s| {
                s.click.pending = None;
                s.click.after_double = true;
            });
            open_ui(hwnd);
        }
        WM_LBUTTONUP => {
            let point = anchor(hwnd, v4.then_some(wp));
            let delay = unsafe { GetDoubleClickTime() };
            let queue = STATE.with_borrow_mut(|s| {
                if std::mem::take(&mut s.click.after_double) || s.game_mode || s.tools.is_none() {
                    return false;
                }
                s.click.pending =
                    Some((point, Instant::now() + Duration::from_millis(delay.into())));
                true
            });
            if queue && unsafe { SetTimer(hwnd, TIMER, delay, None) } == 0 {
                STATE.with_borrow_mut(|s| s.click.pending = None);
                surface::open_at(hwnd, Some(point));
            }
        }
        KEY_SELECT | WM_CONTEXTMENU | WM_RBUTTONUP if message != WM_RBUTTONUP || !v4 => {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            STATE.with_borrow_mut(|s| s.click = Click::default());
            return menu(
                hwnd,
                Some(anchor(hwnd, (v4 && message != KEY_SELECT).then_some(wp))),
            );
        }
        _ => {}
    }
    0
}

pub(super) fn fire(hwnd: HWND) {
    let point = STATE.with_borrow_mut(|s| {
        let (_, until) = s.click.pending?;
        if Instant::now() < until {
            return None;
        }
        let (point, _) = s.click.pending.take()?;
        (!s.game_mode).then_some(point)
    });
    if STATE.with_borrow(|s| s.click.pending.is_none()) {
        unsafe {
            KillTimer(hwnd, TIMER);
        }
    }
    if let Some(point) = point {
        surface::open_at(hwnd, Some(point));
    }
}
