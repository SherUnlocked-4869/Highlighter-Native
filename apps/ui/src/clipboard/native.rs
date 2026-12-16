//! Opt-in session clipboard. The message window emits only sequence numbers.
//! Reads and writes are explicit operations, with no retries or persistence.
use async_channel::Sender;
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const TEXT: u32 = 13; // CF_UNICODETEXT
const LIMIT: usize = 32_768;
const CHANGED: &str = "剪贴板已变化，请重新操作";
const PRIVATE: &str = "内容标记为私密，已跳过";
const INVALID: &str = "文本格式无效或长度超限";
const CLASS: *const u16 = w!("Highlighter.Native.ClipboardSession");

pub(super) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

struct Watch {
    last: u32,
    tx: Sender<u32>,
}
impl Watch {
    fn update(&mut self, seq: u32) {
        if seq != 0 && seq != self.last {
            self.last = seq;
            // Only the latest content can still be collected during a burst.
            let _ = self.tx.force_send(seq);
        }
    }
}
thread_local! {
    static WATCHES: RefCell<HashMap<HWND, Watch>> = RefCell::new(HashMap::new());
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_CLIPBOARDUPDATE => {
            let seq = sequence();
            let _ = WATCHES.try_with(|all| {
                if let Ok(mut watches) = all.try_borrow_mut()
                    && let Some(watch) = watches.get_mut(&hwnd)
                {
                    watch.update(seq);
                }
            });
            0
        }
        WM_CLOSE => 0, // The owner drops this message-only window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

struct Window(HWND);
impl Window {
    fn new() -> Result<Self, &'static str> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(callback),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if instance.is_null()
                || (RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS)
            {
                return Err("无法注册剪贴板窗口");
            }
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!(""),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err("无法创建剪贴板窗口");
            }
            Ok(Self(hwnd))
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

// Created and dropped on the GPUI message thread. No polling or worker thread.
pub(super) struct Listener(Window);
pub(super) fn listen(tx: Sender<u32>) -> Result<Listener, &'static str> {
    let window = Window::new()?;
    if unsafe { AddClipboardFormatListener(window.0) } == 0 {
        return Err("无法监听剪贴板");
    }
    // Ignore any initial notification for the content present at opt-in.
    let watch = Watch {
        last: sequence(),
        tx,
    };
    WATCHES.with_borrow_mut(|all| all.insert(window.0, watch));
    Ok(Listener(window))
}
impl Drop for Listener {
    fn drop(&mut self) {
        let hwnd = self.0.0;
        let _ = WATCHES.try_with(|all| all.borrow_mut().remove(&hwnd));
        unsafe {
            RemoveClipboardFormatListener(hwnd);
        }
    }
}

struct Open;
impl Open {
    fn finish(self) -> Result<(), &'static str> {
        // The early-return path still uses Drop. Never close twice or report
        // a confirmed publication if Windows did not release the clipboard.
        std::mem::forget(self);
        if unsafe { CloseClipboard() } == 0 {
            return Err("剪贴板关闭失败，结果未确认");
        }
        Ok(())
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
fn open(window: &Window) -> Result<Open, &'static str> {
    if unsafe { OpenClipboard(window.0) } == 0 {
        return Err("剪贴板忙，请稍后再试");
    }
    Ok(Open)
}

// An old owner can already have exited. Compare the actual owner (including
// null) together with a nonzero sequence, not just one of them.
fn unchanged(expected: u32, owner: HWND) -> bool {
    expected != 0 && sequence() == expected && unsafe { GetClipboardOwner() } == owner
}

fn with_bytes<T>(
    format: u32,
    f: impl FnOnce(&[u8]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err("无法读取剪贴板数据");
        }
        let len = GlobalSize(handle).min((LIMIT + 1) * 2);
        if len == 0 {
            return Err("剪贴板数据无效");
        }
        let data = GlobalLock(handle);
        if data.is_null() {
            return Err("无法锁定剪贴板数据");
        }
        let result = f(std::slice::from_raw_parts(data.cast(), len));
        SetLastError(0);
        if GlobalUnlock(handle) == 0 && GetLastError() != 0 {
            return Err("无法释放剪贴板数据");
        }
        result
    }
}

fn allow_format(name: &str, flag: impl FnOnce() -> bool) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "canincludeinclipboardhistory" | "canuploadtocloudclipboard" => flag(),
        "excludeclipboardcontentfrommonitorprocessing"
        | "clipboard viewer ignore"
        | "clipboardviewerignore" => false,
        _ => ![
            "keepass",
            "bitwarden",
            "1password",
            "onepassword",
            "lastpass",
            "passwordmanager",
            "password manager",
            "passwordsafe",
            "password safe",
            "concealedtype",
        ]
        .iter()
        .any(|&key| lower.contains(key)),
    }
}

fn check_formats() -> Result<(), &'static str> {
    let mut format = 0;
    let mut name = [0u16; 256];
    for _ in 0..128 {
        unsafe {
            SetLastError(0);
            format = EnumClipboardFormats(format);
            if format == 0 {
                return if GetLastError() == 0 {
                    Ok(())
                } else {
                    Err(PRIVATE)
                };
            }
            if format < 0xc000 {
                continue;
            }
            let n = GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32);
            if n <= 0 {
                return Err(PRIVATE);
            }
            let name = String::from_utf16(&name[..n as usize]).map_err(|_| PRIVATE)?;
            if !allow_format(&name, || {
                with_bytes(format, |data| Ok(data.starts_with(&1u32.to_le_bytes())))
                    .unwrap_or(false)
            }) {
                return Err(PRIVATE);
            }
        }
    }
    Err(PRIVATE)
}

fn decode(bytes: &[u8]) -> Result<String, &'static str> {
    let mut text = Vec::new();
    for &pair in bytes.as_chunks::<2>().0.iter().take(LIMIT + 1) {
        let unit = u16::from_le_bytes(pair);
        if unit == 0 {
            if text.is_empty() {
                return Err("剪贴板文本为空");
            }
            return String::from_utf16(&text).map_err(|_| INVALID);
        }
        text.push(unit);
    }
    Err(INVALID)
}

pub(super) fn collect(expected: u32) -> Result<String, &'static str> {
    // Keep the sequence from the user's action or notification, even when
    // this work was queued and a different owner has copied in the meantime.
    let owner = unsafe { GetClipboardOwner() };
    if !unchanged(expected, owner) {
        return Err(CHANGED);
    }
    let window = Window::new()?;
    let opened = open(&window)?;
    if !unchanged(expected, owner) {
        return Err(CHANGED);
    }
    if unsafe { IsClipboardFormatAvailable(TEXT) } == 0 {
        return Err("剪贴板中没有文本");
    }
    check_formats()?;
    // Reading a delayed-rendered policy flag can itself change the sequence.
    if !unchanged(expected, owner) {
        return Err(CHANGED);
    }
    let text = with_bytes(TEXT, decode)?;
    if !unchanged(expected, owner) {
        return Err(CHANGED);
    }
    opened.finish()?;
    Ok(text)
}

fn encode(text: &str) -> Result<Vec<u16>, &'static str> {
    let mut units: Vec<_> = text.encode_utf16().take(LIMIT + 1).collect();
    if units.is_empty() || units.len() > LIMIT || units.contains(&0) {
        return Err(INVALID);
    }
    units.push(0);
    Ok(units)
}
struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

pub(super) fn publish(text: &str, expected: u32) -> Result<(), &'static str> {
    let owner = unsafe { GetClipboardOwner() };
    if !unchanged(expected, owner) {
        return Err(CHANGED);
    }
    let units = encode(text)?;
    let window = Window::new()?;
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, units.len() * 2);
        if handle.is_null() {
            return Err("无法准备复制内容");
        }
        let block = Block(handle);
        let data = GlobalLock(handle);
        if data.is_null() {
            return Err("无法锁定复制内容");
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), data.cast(), units.len());
        // The private movable block has exactly one lock. A zero return is
        // success only when GetLastError is also zero.
        SetLastError(0);
        if GlobalUnlock(handle) != 0 || GetLastError() != 0 {
            return Err("无法准备复制内容");
        }

        let opened = open(&window)?;
        if !unchanged(expected, owner) {
            return Err(CHANGED);
        }
        if EmptyClipboard() == 0 {
            return Err("无法清空剪贴板");
        }
        if GetClipboardOwner() != window.0 || SetClipboardData(TEXT, handle).is_null() {
            return Err("剪贴板已清空，写入失败");
        }
        std::mem::forget(block); // The OS owns it only after SetClipboardData succeeds.
        opened.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_terminated_utf16_round_trip() {
        let text = "🧪".repeat(LIMIT / 2);
        let units = encode(&text).unwrap();
        let bytes: Vec<_> = units.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&bytes).unwrap(), text);
        assert!(encode(&(text + "中")).is_err());
        assert!(encode("前\0后").is_err());
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        assert!(decode(&[0, 0xd8, 0, 0]).is_err());
        assert!(decode(&[0, 0]).is_err());
    }

    #[test]
    fn reject_private_markers_and_denied_history_flags() {
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "Clipboard Viewer Ignore",
            "KeePassXC",
            "Bitwarden",
            "com.agilebits.onepassword",
        ] {
            assert!(!allow_format(name, || panic!("marker needs no data")));
        }
        for flag in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
            assert!(!allow_format(flag, || false));
            assert!(allow_format(flag, || true));
        }
        assert!(allow_format("HTML Format", || panic!("unexpected read")));
    }

    #[test]
    fn notifications_ignore_initial_and_duplicate_sequences() {
        let (tx, rx) = async_channel::bounded(1);
        let mut watch = Watch { last: 7, tx };
        watch.update(7);
        watch.update(0);
        assert!(rx.is_empty());
        watch.update(8);
        watch.update(9);
        assert_eq!(rx.try_recv(), Ok(9));
        watch.update(9);
        assert!(rx.is_empty());
    }
}
