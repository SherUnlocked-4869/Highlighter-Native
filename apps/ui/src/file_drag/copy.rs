//! The lookup panel owns the write. Remember what was on the clipboard
//! before preparing data; never replace a newer copy from another program.
use super::{CF_HDROP, encode_file_list, existing_file, hglobal_from_bytes};
use windows_sys::Win32::{
    Foundation::HWND,
    System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardOwner, GetClipboardSequenceNumber,
        GetOpenClipboardWindow, OpenClipboard, SetClipboardData,
    },
    UI::WindowsAndMessaging::GetForegroundWindow,
};

const CHANGED: &str = "窗口或剪贴板已变化，未复制";
const BUSY: &str = "剪贴板忙，请稍后再试";
const NOT_CLOSED: &str = "已写入，但关闭剪贴板失败，请核对后再粘贴";
const PREPARE: &str = "无法准备复制内容";

pub(crate) struct CopyTarget {
    panel: HWND,
    before: (u32, HWND),
}

fn ready(panel: HWND, foreground: HWND, opener: HWND, unchanged: impl FnOnce() -> bool) -> bool {
    !panel.is_null() && panel == foreground && panel == opener && unchanged()
}

// All fallible allocation happens before opening. After a successful open
// there is exactly one close regardless of which subsequent step fails.
fn write(
    open: impl FnOnce() -> bool,
    unchanged: impl FnOnce() -> bool,
    empty: impl FnOnce() -> bool,
    publish: impl FnOnce() -> Result<(), &'static str>,
    close: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    if !open() {
        return Err(BUSY);
    }
    let result = if !unchanged() {
        Err(CHANGED)
    } else if !empty() {
        Err("无法清空剪贴板")
    } else {
        publish()
    };
    let closed = close();
    result.and(if closed { Ok(()) } else { Err(NOT_CLOSED) })
}

impl CopyTarget {
    pub(crate) fn capture(window: &gpui::Window) -> Result<Self, &'static str> {
        let panel = crate::home::handle(window).ok_or(CHANGED)?;
        unsafe {
            if panel.is_null() || GetForegroundWindow() != panel {
                return Err(CHANGED);
            }
            Ok(Self {
                panel,
                before: (GetClipboardSequenceNumber(), GetClipboardOwner()),
            })
        }
    }

    pub(crate) fn file(self, path: &str) -> Result<(), &'static str> {
        if !existing_file(path) {
            return Err("只能复制存在的文件");
        }
        self.files(&[path.to_owned()])
    }

    pub(crate) fn files(self, paths: &[String]) -> Result<(), &'static str> {
        self.publish(CF_HDROP.0.into(), &encode_file_list(paths)?)
    }

    pub(crate) fn path(self, path: &str) -> Result<(), &'static str> {
        if path.is_empty() || path.contains('\0') {
            return Err("无效的文件路径");
        }
        let bytes: Vec<_> = path
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        self.publish(13, &bytes) // CF_UNICODETEXT
    }

    fn publish(self, format: u32, bytes: &[u8]) -> Result<(), &'static str> {
        let block = hglobal_from_bytes(bytes).ok_or(PREPARE)?;
        let policy = platform_win::ClipboardPolicy::prepare(false)?;
        let owner = self.panel;
        unsafe {
            write(
                || OpenClipboard(owner) != 0,
                || {
                    ready(
                        owner,
                        GetForegroundWindow(),
                        GetOpenClipboardWindow(),
                        || platform_win::clipboard_unchanged(self.before),
                    )
                },
                || EmptyClipboard() != 0,
                || {
                    policy.publish(owner, || {
                        GetForegroundWindow() == owner
                            && !SetClipboardData(format, block.0.0).is_null()
                    })?;
                    // Windows owns the block even if CloseClipboard later fails.
                    std::mem::forget(block);
                    Ok(())
                },
                || CloseClipboard() != 0,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        ptr::{null_mut, without_provenance_mut},
    };

    #[test]
    fn lost_focus_or_opened_by_a_different_window_never_continues() {
        let panel = without_provenance_mut(3);
        let other = without_provenance_mut(11);
        for (owner, front, opener) in [
            (null_mut(), null_mut(), null_mut()),
            (panel, other, panel),
            (panel, panel, other),
        ] {
            assert!(!ready(owner, front, opener, || panic!("invalid owner")));
        }
        // platform_win tests the zero-sequence format probe and owner race.
        assert!(!ready(panel, panel, panel, || false));
        assert!(ready(panel, panel, panel, || true));
    }

    #[test]
    fn clipboard_writer_stops_before_empty_and_always_closes_the_open_session() {
        for (fail, calls, expected) in [
            ('o', "o", Err(BUSY)),
            ('v', "ovc", Err(CHANGED)),
            ('e', "ovec", Err("无法清空剪贴板")),
            ('p', "ovepc", Err("publish failed")),
            ('c', "ovepc", Err(NOT_CLOSED)),
            ('-', "ovepc", Ok(())),
        ] {
            let trace = RefCell::new(String::new());
            let step = |code| {
                trace.borrow_mut().push(code);
                fail != code
            };
            let result = write(
                || step('o'),
                || step('v'),
                || step('e'),
                || step('p').then_some(()).ok_or("publish failed"),
                || step('c'),
            );
            assert_eq!(result, expected);
            assert_eq!(&*trace.borrow(), calls);
        }
    }
}
