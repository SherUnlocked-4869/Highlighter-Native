//! GPUI 0.3 shows the native window before constructing the root view.
//! Apply the opt-in DWM attribute after creation, before SetWindowPlacement.
use std::{cell::Cell, io, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::*,
};

thread_local! {
    static APPLIED: Cell<Option<i32>> = const { Cell::new(None) };
}

unsafe extern "system" fn created(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && lp != 0 {
            let event = &*(lp as *const CWPRETSTRUCT);
            if event.message == WM_CREATE && event.lResult == 0 {
                let mut pid = 0;
                let mut class = [0u16; 32];
                let count = GetClassNameW(event.hwnd, class.as_mut_ptr(), class.len() as i32);
                if count > 0
                    && class[..count as usize]
                        .iter()
                        .copied()
                        .eq("Zed::Window".encode_utf16())
                    && GetWindowThreadProcessId(event.hwnd, &mut pid) == GetCurrentThreadId()
                    && pid == std::process::id()
                {
                    let disable = 1i32;
                    let result = DwmSetWindowAttribute(
                        event.hwnd,
                        DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                        (&disable as *const i32).cast(),
                        size_of_val(&disable) as u32,
                    );
                    APPLIED.set(Some(result));
                }
            }
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}

/// Only the calling UI thread, only while its single window open is pending.
/// The handle is thread-bound and dropped even if GPUI cancels the task.
pub struct Opening(HHOOK);
impl Opening {
    pub fn without_transitions() -> io::Result<Self> {
        APPLIED.set(None);
        let hook = unsafe {
            SetWindowsHookExW(
                WH_CALLWNDPROCRET,
                Some(created),
                null_mut(),
                GetCurrentThreadId(),
            )
        };
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hook))
    }
    pub fn applied(&self) -> bool {
        APPLIED.get().is_some_and(|hr| hr >= 0)
    }
}
impl Drop for Opening {
    fn drop(&mut self) {
        if unsafe { UnhookWindowsHookEx(self.0) } == 0 {
            eprintln!(
                "Window creation hook removal failed: {}",
                io::Error::last_os_error()
            );
        }
    }
}
