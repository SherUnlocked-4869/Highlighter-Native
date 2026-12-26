//! The normal tray entry remains unchanged. When it is disabled, a separate
//! transient shell entry owns only the reminder, never the capture gestures.
use super::*;
use platform_win::locale::pick;
use std::cell::Cell;
use windows_sys::Win32::UI::Shell::*;

pub(crate) const TEMP_EVENT: u32 = WM_APP + 160;
pub(crate) const TEMP_TIMER: usize = 0x5443;
const TEMP_ID: u32 = 2;
thread_local! {
    static TEMP: Cell<bool> = const { Cell::new(false) };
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
    let sent = unsafe {
        (TEMP.get() && Shell_NotifyIconW(NIM_MODIFY, &data) != 0)
            || Shell_NotifyIconW(NIM_ADD, &data) != 0
    };
    if sent {
        TEMP.set(true);
        if unsafe { SetTimer(hwnd, TEMP_TIMER, 60_000, None) } == 0 {
            remove(hwnd);
            return false;
        }
    }
    sent
}

pub(crate) fn remove(hwnd: HWND) {
    if TEMP.replace(false) {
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

pub(crate) fn temporary(hwnd: HWND, wp: usize, lp: isize) {
    if wp != TEMP_ID as usize || !TEMP.get() {
        return;
    }
    match lp as u32 {
        NIN_BALLOONUSERCLICK | WM_LBUTTONUP => {
            remove(hwnd);
            super::open(hwnd, true);
        }
        NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => remove(hwnd),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
