//! Only the two probe-owned native Edit controls are eligible. No global hook.
use super::*;
use std::cell::RefCell;

#[derive(PartialEq, Debug)]
struct Selection {
    ticket: Ticket,
    start: u32,
    end: u32,
    units: Vec<u16>,
}
thread_local! {
    static OFFER:RefCell<Option<Selection>> = const {RefCell::new(None)};
}

fn read(parent: HWND) -> Option<Selection> {
    let ticket = current();
    if !matches!(ticket.field, 1 | 2) {
        return None;
    }
    unsafe {
        let edit = GetDlgItem(parent, ticket.field as _);
        if edit.is_null() || GetParent(edit) != parent {
            return None;
        }
        let (mut start, mut end) = (0u32, 0u32);
        SendMessageW(
            edit,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        if start >= end || end > 4096 {
            return None;
        }
        let mut text = [0u16; 4097];
        let n = GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32);
        if n < end as i32 {
            return None;
        }
        let units = text[start as usize..end as usize].to_vec();
        String::from_utf16(&units).ok()?;
        Some(Selection {
            ticket,
            start,
            end,
            units,
        })
    }
}

pub fn dismiss(parent: HWND) {
    OFFER.with_borrow_mut(|v| *v = None);
    unsafe {
        let bar = GetWindowLongPtrW(parent, GWLP_USERDATA) as HWND;
        if !bar.is_null() && GetWindow(bar, GW_OWNER) == parent {
            ShowWindow(bar, SW_HIDE);
        }
    }
}

pub fn offer(parent: HWND, bar: HWND) -> bool {
    if show(parent, bar) {
        return true;
    }
    dismiss(parent);
    false
}

fn show(parent: HWND, bar: HWND) -> bool {
    let Some(s) = read(parent) else {
        return false;
    };
    let Some(screen) = secondary() else {
        return false;
    };
    unsafe {
        let edit = GetDlgItem(parent, s.ticket.field as _);
        let pos = SendMessageW(edit, EM_POSFROMCHAR, s.start as usize, 0);
        let mut rect = RECT::default();
        if pos == -1
            || GetWindowRect(edit, &mut rect) == 0
            || screen.right - screen.left < 150
            || screen.bottom - screen.top < 36
        {
            return false;
        }
        let x = (rect.left + pos as i16 as i32).clamp(screen.left, screen.right - 150);
        let y = if rect.bottom + 40 <= screen.bottom {
            rect.bottom + 4
        } else {
            rect.top - 40
        };
        let y = y.clamp(screen.top, screen.bottom - 36);
        if SetWindowPos(
            bar,
            HWND_TOP,
            x,
            y,
            150,
            36,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0
        {
            return false;
        }
        UpdateWindow(bar);
    }
    OFFER.with_borrow_mut(|v| *v = Some(s));
    true
}

pub fn accept(parent: HWND, live: bool) -> bool {
    let Some(saved) = OFFER.with_borrow_mut(Option::take) else {
        return false;
    };
    if read(parent).as_ref() != Some(&saved) {
        return false;
    }
    deliver(parent, &mut Some(saved.ticket), 1, live)
}

pub fn probe(parent: HWND, bar: HWND) -> Result<(), &'static str> {
    let screen = secondary().ok_or("secondary absent")?;
    println!("iteration,selection_to_update_us");
    let before = unsafe { GetForegroundWindow() };
    for i in 0..100 {
        let id = i % 2 + 1;
        ACTIVE.store(id as usize, Ordering::Relaxed);
        unsafe {
            let target = GetDlgItem(parent, id);
            SetWindowTextW(target, w!("左中😀文右"));
            SendMessageW(target, EM_SETSEL, 1, 5);
            let start = Instant::now();
            if !offer(parent, bar) {
                return Err("bar not shown");
            }
            let elapsed = start.elapsed().as_micros();
            let mut r = RECT::default();
            if GetWindowRect(bar, &mut r) == 0
                || r.left < screen.left
                || r.top < screen.top
                || r.right > screen.right
                || r.bottom > screen.bottom
                || IsWindowVisible(bar) == 0
            {
                return Err("bar off screen");
            }
            if GetForegroundWindow() != before {
                return Err("foreground changed");
            }
            if read(parent).is_none_or(|s| String::from_utf16_lossy(&s.units) != "中😀文") {
                return Err("selection lost");
            }
            // Moving only the selection does not change the edit revision.
            SendMessageW(target, EM_SETSEL, 0, 1);
            if accept(parent, false) {
                return Err("stale selection accepted");
            }
            if !offer(parent, bar) {
                return Err("focus setup");
            }
            SendMessageW(
                parent,
                WM_COMMAND,
                id as usize | ((EN_KILLFOCUS as usize) << 16),
                target as isize,
            );
            if IsWindowVisible(bar) != 0 || accept(parent, false) {
                return Err("focus loss did not dismiss offer");
            }
            SendMessageW(target, EM_SETSEL, 1, 5);
            if !offer(parent, bar) || !accept(parent, false) || accept(parent, false) {
                return Err("selection delivery");
            }
            let mut chars = [0u16; 128];
            let n = GetWindowTextW(target, chars.as_mut_ptr(), 128);
            if String::from_utf16_lossy(&chars[..n as usize]) != format!("左{}右", ITEMS[1]) {
                return Err("replacement mismatch");
            }
            ShowWindow(bar, SW_HIDE);
            println!("{i},{elapsed}");
        }
    }
    Ok(())
}
