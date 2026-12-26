//! One-shot exports. Capture the clipboard generation when the user asks to
//! copy, then verify ownership and generation while the clipboard is locked.
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::WindowsAndMessaging::GetForegroundWindow,
};

pub(crate) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn unchanged(owner: HWND, foreground: HWND, opened_by: HWND, prior: u32, current: u32) -> bool {
    !owner.is_null() && foreground == owner && opened_by == owner && prior == current
}

pub(crate) fn clipboard(
    prior: u32,
    owner: HWND,
    format: u32,
    size: usize,
    fill: impl FnOnce(&mut [u8]),
) -> Result<String, String> {
    struct Memory(HGLOBAL);
    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
        if handle.is_null() {
            return Err("无法准备复制内容".into());
        }
        let memory = Memory(handle);
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Err("无法锁定复制内容".into());
        }
        fill(std::slice::from_raw_parts_mut(ptr.cast(), size));
        SetLastError(0);
        if GlobalUnlock(handle) != 0 || GetLastError() != 0 {
            return Err("无法准备复制内容".into());
        }
        if OpenClipboard(owner) == 0 {
            return Err("无法打开剪贴板".into());
        }
        let valid = unchanged(
            owner,
            GetForegroundWindow(),
            GetOpenClipboardWindow(),
            prior,
            sequence(),
        );
        let copied = valid && EmptyClipboard() != 0 && !SetClipboardData(format, handle).is_null();
        if copied {
            std::mem::forget(memory);
        }
        let closed = CloseClipboard() != 0;
        if !valid {
            return Err("窗口或剪贴板已变化，未复制".into());
        }
        if !closed || !copied {
            return Err("复制失败".into());
        }
        Ok("已复制".into())
    }
}

pub(crate) fn copy_text(owner: HWND, text: &str) -> Result<String, String> {
    copy_text_at(owner, sequence(), text)
}

pub(crate) fn copy_text_at(owner: HWND, prior: u32, text: &str) -> Result<String, String> {
    if text.is_empty() || text.contains('\0') {
        return Err("没有可复制的内容".into());
    }
    // Encode directly into the final CF_UNICODETEXT allocation.
    let bytes = (text.encode_utf16().count() + 1) * 2;
    clipboard(prior, owner, 13, bytes, |dst| {
        let units = text.encode_utf16().chain([0]);
        let (pairs, _) = dst.as_chunks_mut::<2>();
        for (pair, unit) in pairs.iter_mut().zip(units) {
            *pair = unit.to_le_bytes();
        }
    })
}

#[test]
fn asynchronous_copy_requires_original_window_and_unchanged_clipboard() {
    let home = std::ptr::without_provenance_mut(11);
    let other = std::ptr::without_provenance_mut(22);
    assert!(unchanged(home, home, home, 11, 11));
    assert!(!unchanged(home, other, home, 11, 11));
    assert!(!unchanged(home, home, other, 11, 11));
    assert!(!unchanged(home, home, home, 11, 12));
    assert!(!unchanged(home, home, home, u32::MAX, 0));
    assert!(!unchanged(
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        0,
        0
    ));
}
