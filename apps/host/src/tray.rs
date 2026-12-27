use super::*;
use windows_sys::Win32::Graphics::Gdi::*;

mod menu;
mod recovery;
pub(super) use menu::{append_pins, return_focus};
pub(super) use recovery::{
    RECOVER_TIMER, Registration, changed, recover, retry, start, tick, tip_changed,
};

pub(super) const TIMER: usize = 21;
const KEY_SELECT: u32 = WM_USER + 1; // NIN_KEYSELECT

#[derive(Default)]
pub(super) struct Click {
    pending: Option<(POINT, Instant)>,
    after_double: bool,
}

#[derive(Debug, PartialEq)]
enum Release {
    Ignore,
    Wait,
    Capture,
}

impl Click {
    fn double(&mut self, instant: bool, enabled: bool) -> bool {
        self.pending = None;
        self.after_double = true;
        !instant || !enabled
    }

    fn release(&mut self, point: POINT, instant: bool, enabled: bool, until: Instant) -> Release {
        self.pending = None;
        if std::mem::take(&mut self.after_double) || !enabled {
            Release::Ignore
        } else if instant {
            Release::Capture
        } else {
            self.pending = Some((point, until));
            Release::Wait
        }
    }

    fn due(&mut self, now: Instant, enabled: bool) -> Option<POINT> {
        if now < self.pending?.1 {
            return None;
        }
        let (point, _) = self.pending.take()?;
        enabled.then_some(point)
    }
}

// Explorer may send the second press to the newly visible screenshot window.
// Limit the guard to its first press, the original location and the system interval.
pub(super) struct FollowUp {
    origin: POINT,
    first: u32,
    delay: u32,
    radius: (u32, u32),
    pressed: bool,
}

impl FollowUp {
    fn new(origin: POINT, delay: u32) -> Self {
        unsafe {
            Self {
                origin,
                first: GetMessageTime() as u32,
                delay,
                radius: (
                    (GetSystemMetrics(SM_CXDOUBLECLK) / 2).max(1) as u32,
                    (GetSystemMetrics(SM_CYDOUBLECLK) / 2).max(1) as u32,
                ),
                pressed: false,
            }
        }
    }

    pub(super) fn consume(slot: &mut Option<Self>, msg: u32, now: u32, (x, y): (i32, i32)) -> bool {
        let Some(mut guard) = slot.take() else {
            return false;
        };
        if msg == WM_LBUTTONUP {
            return guard.pressed;
        }
        if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            && !guard.pressed
            && now.wrapping_sub(guard.first) <= guard.delay
            && x.abs_diff(guard.origin.x) <= guard.radius.0
            && y.abs_diff(guard.origin.y) <= guard.radius.1
        {
            guard.pressed = true;
            *slot = Some(guard);
            return true;
        }
        false
    }
}

pub(super) fn cancel(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER) };
    STATE.with_borrow_mut(|s| s.click = Click::default());
}

pub(super) fn set_instant(hwnd: HWND, on: bool) -> bool {
    update_instant(hwnd, on, |value| settings::set(settings::TRAY_INSTANT, value))
}

fn update_instant(hwnd: HWND, on: bool, persist: impl FnOnce(bool) -> bool) -> bool {
    if !persist(on) {
        return false;
    }
    cancel(hwnd);
    STATE.with_borrow_mut(|s| s.instant_capture = on);
    refresh_tip();
    true
}

fn install(icon: &NOTIFYICONDATAW) -> bool {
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

fn coordinates(bits: usize) -> Option<POINT> {
    let x = bits as i16 as i32;
    let y = (bits >> 16) as i16 as i32;
    ((x, y) != (-1, -1)).then_some(POINT { x, y })
}

fn anchor(hwnd: HWND, packed: Option<usize>) -> POINT {
    if let Some(point) = packed.and_then(coordinates) {
        return point;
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

pub(super) fn menu_position(p: POINT) -> (POINT, u32) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return (p, 0);
        }
    }
    menu_bounds(p, info.rcWork)
}

fn menu_bounds(mut p: POINT, r: RECT) -> (POINT, u32) {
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
    if !STATE.with_borrow(|s| s.show_tray) {
        return 0;
    }
    let message = lp as u32 & 0xffff;
    let v4 = lp as u32 >> 16 == 1;
    // Version 4 delivers both mouse notifications and WM_CONTEXTMENU.
    // Legacy callbacks have no coordinates and only deliver WM_RBUTTONUP.
    match message {
        NIN_BALLOONUSERCLICK => reminders::open(hwnd, true),
        WM_LBUTTONDOWN => STATE.with_borrow_mut(|s| s.click.after_double = false),
        WM_LBUTTONDBLCLK => {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            if STATE.with_borrow_mut(|s| {
                s.click
                    .double(s.instant_capture, !s.game_mode && s.tools.is_some())
            }) {
                open_ui(hwnd);
            }
        }
        WM_LBUTTONUP => {
            let point = anchor(hwnd, v4.then_some(wp));
            let delay = unsafe { GetDoubleClickTime() };
            let action = STATE.with_borrow_mut(|s| {
                s.click.release(
                    point,
                    s.instant_capture,
                    !s.game_mode && s.tools.is_some(),
                    Instant::now() + Duration::from_millis(delay.into()),
                )
            });
            match action {
                Release::Wait if unsafe { SetTimer(hwnd, TIMER, delay, None) } != 0 => {}
                Release::Wait | Release::Capture => {
                    cancel(hwnd);
                    surface::open_immediate(hwnd, point, FollowUp::new(point, delay));
                }
                Release::Ignore => {}
            }
        }
        KEY_SELECT | WM_CONTEXTMENU | WM_RBUTTONUP if message != WM_RBUTTONUP || !v4 => {
            cancel(hwnd);
            return super::menu(
                hwnd,
                Some(anchor(hwnd, (v4 && message != KEY_SELECT).then_some(wp))),
                menu::keyboard_invocation(message, v4, wp),
            );
        }
        _ => {}
    }
    0
}

pub(super) fn fire(hwnd: HWND) {
    let point = STATE.with_borrow_mut(|s| {
        s.click.due(
            Instant::now(),
            s.show_tray && !s.game_mode && s.tools.is_some(),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_setting_write_preserves_the_previous_gesture() {
        let now = Instant::now();
        STATE.with_borrow_mut(|s| {
            s.click.release(POINT { x: -80, y: 20 }, false, true, now);
        });
        assert!(!update_instant(null_mut(), true, |_| false));
        STATE.with_borrow_mut(|s| {
            assert!(!s.instant_capture);
            assert_eq!(s.click.due(now, true).unwrap().x, -80);
        });
    }

    #[test]
    fn default_waits_once_and_a_double_opens_only_home() {
        let now = Instant::now();
        let until = now + Duration::from_millis(350);
        let mut click = Click::default();
        let point = POINT { x: -8, y: 32 };
        assert_eq!(click.release(point, false, true, until), Release::Wait);
        assert!(click.due(now, true).is_none());
        assert_eq!(click.due(until, true).unwrap().x, -8);
        assert!(click.due(until, true).is_none());
        assert_eq!(click.release(point, false, true, until), Release::Wait);
        assert!(click.double(false, true));
        assert_eq!(click.release(point, false, true, until), Release::Ignore);
        assert!(click.due(until, true).is_none());
    }

    #[test]
    fn fast_double_issues_one_capture_and_game_mode_can_still_open_home() {
        let mut click = Click::default();
        let t = Instant::now();
        let p = POINT::default();
        assert_eq!(click.release(p, true, true, t), Release::Capture);
        assert!(!click.double(true, true));
        assert_eq!(click.release(p, true, true, t), Release::Ignore);
        assert!(click.due(t, true).is_none());
        assert_eq!(click.release(p, false, true, t), Release::Wait);
        assert!(click.due(t, false).is_none());
        assert!(click.due(t, true).is_none());
        assert_eq!(click.release(p, true, false, t), Release::Ignore);
        assert!(click.double(true, false));
        assert_eq!(click.release(p, true, false, t), Release::Ignore);
    }

    #[test]
    fn second_press_guard_is_local_one_shot_and_wrap_safe() {
        let guard = || {
            Some(FollowUp {
                origin: POINT { x: -600, y: 307 },
                first: u32::MAX - 200,
                delay: 500,
                radius: (2, 2),
                pressed: false,
            })
        };
        let near = (-599, 306);
        let mut slot = guard();
        assert!(FollowUp::consume(&mut slot, WM_LBUTTONDOWN, 1, near));
        assert!(FollowUp::consume(&mut slot, WM_LBUTTONUP, 700, (-800, 450)));
        assert!(!FollowUp::consume(&mut slot, WM_LBUTTONDOWN, 2, near));
        for (msg, t, point) in [
            (WM_LBUTTONDOWN, 1, (-580, 307)),
            (WM_LBUTTONDBLCLK, 300, near),
            (WM_RBUTTONDOWN, 1, near),
            (WM_KEYDOWN, 1, near),
            (WM_LBUTTONUP, 1, near),
        ] {
            let mut slot = guard();
            assert!(!FollowUp::consume(&mut slot, msg, t, point));
            assert!(slot.is_none());
        }
    }

    #[test]
    fn signed_coordinates_and_work_area_keep_the_clicked_monitor() {
        assert!(coordinates(0xffff_ffff).is_none());
        let p = coordinates(((-10i16 as u16 as usize) << 16) | (-5i16 as u16 as usize)).unwrap();
        assert_eq!((p.x, p.y), (-5, -10));
        let work = RECT {
            left: -1920,
            top: -1080,
            right: 0,
            bottom: -40,
        };
        let (clamped, align) = menu_bounds(p, work);
        assert_eq!((clamped.x, clamped.y), (-5, -41));
        assert_eq!(align, TPM_RIGHTALIGN | TPM_BOTTOMALIGN);
        let (clamped, align) = menu_bounds(POINT { x: -2000, y: -1090 }, work);
        assert_eq!((clamped.x, clamped.y, align), (-1920, -1080, 0));
    }
}
