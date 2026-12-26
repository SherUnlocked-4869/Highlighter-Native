//! The normal tray entry remains unchanged. When it is disabled, a separate
//! transient shell entry owns only the reminder, never the capture gestures.
use super::*;
use platform_win::locale::pick;
use std::cell::Cell;
use windows_sys::Win32::UI::Shell::*;

pub(crate) const TEMP_EVENT: u32 = WM_APP + 160;
pub(crate) const TEMP_TIMER: usize = 0x5443;
const TEMP_ID: u32 = 2;
const LIFETIME: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
struct Temporary {
    deadline: Instant,
    overlap: bool,
}

impl Temporary {
    fn new(now: Instant, previous: Option<Self>) -> Self {
        Self {
            deadline: now + LIFETIME,
            overlap: previous.is_some(),
        }
    }

    fn remaining(self, now: Instant) -> u32 {
        self.deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(LIFETIME.as_millis()) as u32
    }
}

thread_local! {
    static TEMP: Cell<Option<Temporary>> = const { Cell::new(None) };
}

fn put(buffer: &mut [u16], text: &str) {
    buffer.fill(0);
    let mut cursor = 0;
    for ch in text.chars() {
        if cursor + ch.len_utf16() >= buffer.len() {
            break;
        }
        cursor += ch.encode_utf16(&mut buffer[cursor..]).len();
    }
}

pub(super) fn show(hwnd: HWND, text: &str) -> bool {
    let Some((mut data, normal)) = STATE.with(|s| {
        let owner = s.try_borrow().ok()?;
        Some((owner.icon, owner.show_tray))
    }) else {
        return false;
    };
    let caption = pick(
        "Highlighter · 待办提醒",
        "Highlighter · Task reminder",
        "Highlighter · 待辦提醒",
    );
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    put(&mut data.szInfoTitle, caption);
    put(&mut data.szInfo, text);
    // Shell can reenter the host here. Never carry the Host borrow across
    // this call and never keep the text in its normal NOTIFYICONDATAW.
    if normal && unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0 {
        return true;
    }
    data.uID = TEMP_ID;
    data.uCallbackMessage = TEMP_EVENT;
    data.uFlags |= NIF_ICON | NIF_MESSAGE | NIF_TIP;
    put(&mut data.szTip, caption);
    // Ensure the temporary icon can be reaped before asking the shell to
    // deliver anything. A successful shell delivery must not be retried.
    if unsafe { SetTimer(hwnd, TEMP_TIMER, LIFETIME.as_millis() as u32, None) } == 0 {
        return false;
    }
    let previous = TEMP.get();
    TEMP.set(Some(Temporary::new(Instant::now(), previous)));
    let sent = unsafe {
        (previous.is_some() && Shell_NotifyIconW(NIM_MODIFY, &data) != 0)
            || Shell_NotifyIconW(NIM_ADD, &data) != 0
    };
    if !sent {
        remove(hwnd);
    }
    sent
}

pub(super) fn remove(hwnd: HWND) {
    if TEMP.take().is_some() {
        unsafe {
            KillTimer(hwnd, TEMP_TIMER);
            Shell_NotifyIconW(
                NIM_DELETE,
                &NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: TEMP_ID,
                    ..Default::default()
                },
            );
        }
    }
}

pub(crate) fn expire(hwnd: HWND) {
    let Some(icon) = TEMP.get() else { return };
    // KillTimer cannot retract a queued WM_TIMER from an earlier delivery.
    let left = icon.remaining(Instant::now());
    if left == 0 || unsafe { SetTimer(hwnd, TEMP_TIMER, left, None) } == 0 {
        remove(hwnd);
    }
}

pub(crate) fn temporary(hwnd: HWND, wp: usize, lp: isize) {
    let Some(icon) = TEMP.get() else { return };
    if wp != TEMP_ID as usize {
        return;
    }
    match lp as u32 {
        NIN_BALLOONUSERCLICK | WM_LBUTTONUP => {
            remove(hwnd);
            super::open(hwnd, true);
        }
        // The shell identifies the icon, not the balloon. A hide for the
        // previous delivery must never retract a newer one.
        NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT if !icon.overlap => remove(hwnd),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_temporary_icon_ignores_the_old_hide_and_timeout() {
        let now = Instant::now();
        let first = Temporary::new(now, None);
        assert!(!first.overlap);
        let later = Temporary::new(now + Duration::from_secs(54), Some(first));
        assert!(later.overlap);
        assert_eq!(later.remaining(first.deadline), 54_000);
        assert_eq!(later.remaining(later.deadline), 0);
        assert_eq!(later.remaining(later.deadline + LIFETIME), 0);
    }

    #[test]
    fn shell_text_always_has_a_terminator_and_never_splits_surrogate_pairs() {
        let mut slot = [0xffff; 5];
        put(&mut slot, "字📝📝");
        assert_eq!(String::from_utf16(&slot[..3]).unwrap(), "字📝");
        assert_eq!(slot[3..], [0, 0]);
        put(&mut slot, "abcdxyz");
        assert_eq!(slot, [97, 98, 99, 100, 0]);
        put(&mut slot, "");
        assert_eq!(slot, [0; 5]);
    }
}
