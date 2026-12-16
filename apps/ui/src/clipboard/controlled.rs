//! Local probe only. The two EDITs are children of a message-only window.
//! No focus changes, input injection, clipboard operations or target search.
use std::{
    ops::Range,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Controls::{EM_GETLIMITTEXT, EM_GETSEL, EM_LIMITTEXT, EM_REPLACESEL, EM_SETSEL},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const LIMIT: usize = 65_535;
const CREATE: &str = "无法建立隔离输入框";
const CHANGED: &str = "受控目标或选区已变化";
const INVALID: &str = "待写文字无效或超长";

struct Field {
    hwnd: HWND,
    id: i32,
    text: Vec<u16>,
    selection: Range<usize>,
}

pub(super) struct Target {
    parent: HWND,
    process: u32,
    thread: u32,
    // A stable address unique to this live fixture, even if an HWND is reused.
    marker: Box<u8>,
    ticket: Option<[Field; 2]>,
}

impl Target {
    pub(super) fn new() -> Result<Self, &'static str> {
        unsafe {
            let instance = GetModuleHandleW(null());
            if instance.is_null() {
                return Err(CREATE);
            }
            let parent = CreateWindowExW(
                0,
                w!("STATIC"),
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
            if parent.is_null() {
                return Err(CREATE);
            }
            let mut target = Self {
                parent,
                process: std::process::id(),
                thread: GetCurrentThreadId(),
                marker: Box::new(0),
                ticket: None,
            };
            SetWindowLongPtrW(parent, GWLP_USERDATA, target.tag());
            if !target.owns(parent) {
                DestroyWindow(parent);
                return Err(CREATE);
            }
            let first = target.field(1, "前缀🧪", "待替换", "后缀")?;
            let second = target.field(2, "对照", "保留", "不变")?;
            target.ticket = Some([first, second]);
            Ok(target)
        }
    }

    fn tag(&self) -> isize {
        (&*self.marker as *const u8) as isize
    }

    fn owns(&self, hwnd: HWND) -> bool {
        let mut pid = 0;
        unsafe {
            !hwnd.is_null()
                && GetCurrentThreadId() == self.thread
                && GetWindowThreadProcessId(hwnd, &mut pid) == self.thread
                && pid == self.process
                && GetWindowLongPtrW(hwnd, GWLP_USERDATA) == self.tag()
        }
    }

    fn field(
        &self,
        id: i32,
        before: &str,
        selected: &str,
        after: &str,
    ) -> Result<Field, &'static str> {
        if !self.owns(self.parent) {
            return Err(CREATE);
        }
        let mut text: Vec<u16> = before.encode_utf16().collect();
        let start = text.len();
        text.extend(selected.encode_utf16());
        let end = text.len();
        text.extend(after.encode_utf16());
        text.push(0);
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("EDIT"),
                text.as_ptr(),
                WS_CHILD | (ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL) as u32,
                0,
                0,
                320,
                80,
                self.parent,
                id as _,
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return Err(CREATE);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.tag());
            SendMessageW(hwnd, EM_LIMITTEXT, LIMIT, 0);
            SendMessageW(hwnd, EM_SETSEL, start, end as isize);
            text.pop();
            let field = Field {
                hwnd,
                id,
                text,
                selection: start..end,
            };
            self.matches(&field).then_some(field).ok_or(CREATE)
        }
    }

    fn matches(&self, field: &Field) -> bool {
        let hwnd = field.hwnd;
        unsafe {
            if !self.owns(self.parent)
                || !self.owns(hwnd)
                || GetParent(hwnd) != self.parent
                || GetDlgItem(self.parent, field.id) != hwnd
                || GetWindowLongW(hwnd, GWL_STYLE)
                    & (ES_PASSWORD | ES_READONLY | WS_DISABLED as i32)
                    != 0
                || SendMessageW(hwnd, EM_GETLIMITTEXT, 0, 0) != LIMIT as isize
                || GetWindowTextLengthW(hwnd) != field.text.len() as i32
            {
                return false;
            }
            let mut read = vec![0; field.text.len() + 1];
            let n = GetWindowTextW(hwnd, read.as_mut_ptr(), read.len() as i32);
            let (mut start, mut end) = (u32::MAX, u32::MAX);
            SendMessageW(
                hwnd,
                EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
            n == field.text.len() as i32
                && read[..field.text.len()] == field.text
                && (start as usize..end as usize) == field.selection
        }
    }

    pub(super) fn deliver(&mut self, text: &str) -> Result<(), &'static str> {
        // Even a refused attempt or an unconfirmed write consumes the ticket.
        let [mut edit, other] = self.ticket.take().ok_or("受控投递票据已使用")?;
        let mut units: Vec<u16> = text.encode_utf16().take(32_769).collect();
        if units.is_empty()
            || units.len() > 32_768
            || units.contains(&0)
            || edit.text.len() - edit.selection.len() + units.len() > LIMIT
        {
            return Err(INVALID);
        }
        if !self.matches(&other) || !self.matches(&edit) {
            return Err(CHANGED);
        }
        let caret = edit.selection.start + units.len();
        edit.text.splice(edit.selection, units.iter().copied());
        edit.selection = caret..caret;
        units.push(0);
        unsafe {
            SendMessageW(edit.hwnd, EM_REPLACESEL, 0, units.as_ptr() as isize);
        }
        if !self.matches(&edit) || !self.matches(&other) {
            return Err("受控投递结果未确认");
        }
        Ok(())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if self.owns(self.parent) {
            // Destroying our own parent also tears down both children.
            unsafe {
                DestroyWindow(self.parent);
            }
        }
    }
}
