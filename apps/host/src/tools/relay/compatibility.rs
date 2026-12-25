//! Opt-in selection fallback. Only the isolated selection worker can borrow
//! an empty or plain-text clipboard. No global keystrokes, document reads or
//! delayed ownership by the toolbar process.
use platform_win::selection::{COPY_IN_PROGRESS, RESTORED_SEQUENCE, Target};
use std::{
    ptr::null_mut,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::WindowsAndMessaging::*,
};

const TEXT: u32 = 13;
static IN_USE: Mutex<()> = Mutex::new(());

struct Open;
impl Open {
    fn for_host(host: HWND) -> Option<Self> {
        (unsafe { OpenClipboard(host) } != 0).then(|| Self)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

struct Muted(HWND);
impl Drop for Muted {
    fn drop(&mut self) {
        unsafe {
            RemovePropW(self.0, COPY_IN_PROGRESS);
        }
    }
}

// Make all allocations before asking the source to copy. Preserve Windows
// locale, ANSI and OEM variants when present. Never flatten a rich clipboard.
struct Block(u32, HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        if !self.1.is_null() {
            unsafe {
                GlobalFree(self.1);
            }
        }
    }
}

fn with_data<T>(id: u32, limit: usize, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    unsafe {
        let h = GetClipboardData(id);
        if h.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        if size == 0 || size > limit {
            return None;
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            return None;
        }
        let result = read(std::slice::from_raw_parts(ptr.cast::<u8>(), size));
        GlobalUnlock(h);
        result
    }
}

fn backup() -> Option<Vec<Block>> {
    unsafe {
        let mut formats = Vec::new();
        let mut id = 0;
        loop {
            SetLastError(ERROR_SUCCESS);
            id = EnumClipboardFormats(id);
            if id == 0 {
                if GetLastError() != ERROR_SUCCESS {
                    return None;
                }
                break;
            }
            if !matches!(id, 1 | 7 | TEXT | 16) || formats.len() >= 4 {
                return None;
            }
            formats.push(id);
        }
        if !formats.is_empty() && !formats.contains(&TEXT) {
            return None;
        }
        formats.sort_by_key(|id| *id != TEXT);
        let mut remaining = 1024 * 1024;
        let mut blocks = Vec::new();
        for id in formats {
            blocks.push(with_data(id, remaining, |data| {
                remaining -= data.len();
                let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
                if h.is_null() {
                    return None;
                }
                let block = Block(id, h);
                let dst = GlobalLock(h);
                if dst.is_null() {
                    return None;
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), dst.cast::<u8>(), data.len());
                GlobalUnlock(h);
                Some(block)
            })?);
        }
        Some(blocks)
    }
}

// The explicit explanation command is independent of selection fallback.
// Acquire read access to the revision captured by the button or hotkey only.
pub(super) fn explanation(sequence: u32) -> Option<String> {
    let _guard = IN_USE.try_lock().ok()?;
    let _open = Open::for_host(null_mut())?;
    if sequence == 0 || unsafe { GetClipboardSequenceNumber() } != sequence {
        return None;
    }
    let text = selected(32768)?;
    let text = text.trim();
    (text.encode_utf16().count() <= platform_win::session::EXPLAIN_UNITS
        && unsafe { GetClipboardSequenceNumber() } == sequence)
        .then(|| text.to_owned())
}

fn selected(units: usize) -> Option<String> {
    // A source can publish privacy hints even in a non-password edit.
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
        "CanIncludeInClipboardHistory",
        "CanUploadToCloudClipboard",
    ] {
        let format = unsafe { RegisterClipboardFormatW(platform_win::wide(name).as_ptr()) };
        if format == 0 || unsafe { IsClipboardFormatAvailable(format) } != 0 {
            return None;
        }
    }
    with_data(TEXT, units * 4, |data| {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .take(units + 1)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let n = units.iter().position(|v| *v == 0)?;
        let text = String::from_utf16(&units[..n]).ok()?;
        (!text.trim().is_empty()).then_some(text)
    })
}

pub(super) fn read(
    host: HWND,
    target: Target,
    range: [u32; 2],
    live: impl Fn() -> bool,
) -> Option<(Target, String)> {
    let _lease = IN_USE.try_lock().ok()?;
    if !crate::home::clipboard_fallback() || !live() || target.edit_range()? != range {
        return None;
    }
    let mut blocks = {
        let _open = Open::for_host(host)?;
        if !target.accepts(Target::current()) {
            return None;
        }
        backup()?
    };
    if !live() || target.edit_range()? != range || !crate::home::clipboard_fallback() {
        return None;
    }
    unsafe {
        if SetPropW(host, COPY_IN_PROGRESS, target.pid as usize as HANDLE) == 0 {
            return None;
        }
        let _mute = Muted(host);
        if !live() {
            return None;
        }
        let mut ignored = 0;
        let sent = SendMessageTimeoutW(
            target.focus as HWND,
            WM_COPY,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            200,
            &mut ignored,
        );
        let revision = GetClipboardSequenceNumber();
        let owner = GetClipboardOwner();
        let mut pid = 0;
        if revision == 0
            || revision == target.sequence
            || owner.is_null()
            || GetWindowThreadProcessId(owner, &mut pid) == 0
            || pid != target.pid
        {
            return None;
        }
        // From here until restoration, even cancellation or a vanished source
        // must not discard the backup. A later copy always wins.
        let deadline = Instant::now() + Duration::from_millis(90);
        let locked = loop {
            if GetClipboardSequenceNumber() != revision || GetClipboardOwner() != owner {
                return None;
            }
            if let Some(lock) = Open::for_host(host) {
                break lock;
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(3));
        };
        if GetClipboardSequenceNumber() != revision || GetClipboardOwner() != owner {
            return None;
        }
        // Delayed rendering may change the sequence while our handle still
        // holds the lock. No other writer can have opened the clipboard here.
        let text = live().then(|| selected(4096)).flatten();
        if GetClipboardOwner() != owner || GetOpenClipboardWindow() != host || EmptyClipboard() == 0
        {
            return None;
        }
        let mut restored = true;
        for block in &mut blocks {
            if GetClipboardOwner() != host || SetClipboardData(block.0, block.1).is_null() {
                restored = false;
            } else {
                block.1 = null_mut();
            }
        }
        drop(locked);
        let sequence = GetClipboardSequenceNumber();
        if GetClipboardOwner() != host {
            return None;
        }
        SetPropW(host, RESTORED_SEQUENCE, sequence as usize as HANDLE);
        let current = Target::current()?;
        if sent == 0
            || !restored
            || !live()
            || current.sequence != sequence
            || !target.accepts_after_clear(Some(current), host as usize)
            || current.edit_range()? != range
            || !crate::home::clipboard_fallback()
        {
            return None;
        }
        Some((current, text?))
    }
}
