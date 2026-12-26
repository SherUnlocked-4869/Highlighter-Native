//! Window-only playback isolation. The workbench sends an ephemeral identity
//! and consent, never an executable path or a process name to match later.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, WAIT_TIMEOUT},
    System::Threading::{GetProcessTimes, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

mod activation;
mod request;
#[cfg(test)]
mod tests;
pub(super) use activation::activate;
pub use request::RecordingRequest;

pub(super) fn created(process: HANDLE) -> Option<u64> {
    let mut start = FILETIME::default();
    let mut end = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let value = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    (value != 0).then_some(value)
}

#[derive(Debug)]
pub(super) struct Binding {
    handle: OwnedHandle,
    hwnd: isize,
    pid: u32,
}

impl Binding {
    // Keep the verified process handle from confirmation through activation,
    // capture and shutdown. Never reopen a PID after its object signals exit.
    fn bind(
        target: &WindowTarget,
        intent: &request::Intent,
        settings: &RecordingSettings,
    ) -> Option<Arc<Self>> {
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                target.pid,
            )
        };
        if raw.is_null() {
            return None;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        if !intent.matches(target, created(raw), settings) {
            return None;
        }
        let bound = Arc::new(Self {
            handle,
            hwnd: target.hwnd,
            pid: target.pid,
        });
        bound.live().then_some(bound)
    }

    pub fn live(&self) -> bool {
        let mut pid = 0;
        unsafe {
            let owner = (GetWindowThreadProcessId(self.hwnd as HWND, &mut pid) != 0).then_some(pid);
            same_root(
                self.pid,
                owner,
                WaitForSingleObject(self.handle.as_raw_handle(), 0),
            )
        }
    }
}

fn same_root(pid: u32, window_owner: Option<u32>, wait_result: u32) -> bool {
    // Child audio, a replacement HWND and a recycled PID cannot make a
    // signalled or invalid root process handle live again.
    window_owner == Some(pid) && wait_result == WAIT_TIMEOUT
}

pub(super) fn resolve(payload: isize, settings: &RecordingSettings) -> Result<WindowTarget, u8> {
    let intent = request::read(payload).ok_or(ERROR_AUDIO_REQUEST)?;
    let hwnd = intent.window(settings).ok_or(ERROR_AUDIO_REQUEST)?;
    let mut target = window_target(hwnd)?;
    if settings.application_audio() {
        target.application =
            Some(Binding::bind(&target, &intent, settings).ok_or(ERROR_APP_TARGET)?);
    } else if !intent.matches(&target, window_app(target.pid).1, settings) {
        return Err(ERROR_AUDIO_REQUEST);
    }
    Ok(target)
}

pub(super) fn display_matches(payload: isize, settings: &RecordingSettings) -> bool {
    !settings.last_display_id.is_empty()
        && request::read(payload) == Some(request::Intent::display(settings))
}
