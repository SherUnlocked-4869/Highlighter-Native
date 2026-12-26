//! The existing home command has 56 payload bits. Use a short-lived section
//! for the selected screen or window identity and exact audio scope. Neither
//! raw window handles nor unscoped full-screen starts convey user consent.
use super::*;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
    Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
    System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile, OpenFileMappingW,
        PAGE_READWRITE, UnmapViewOfFile,
    },
};

const FLAG: usize = 1 << 55;
const SIZE: usize = 8192;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Target {
    Display(String),
    Window {
        hwnd: isize,
        pid: u32,
        class: String,
        created: Option<u64>,
    },
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Sources {
    playback: bool,
    application_only: bool,
    // None means no microphone. An empty ID means the default input.
    microphone: Option<String>,
}

impl From<&RecordingSettings> for Sources {
    fn from(settings: &RecordingSettings) -> Self {
        Self {
            playback: settings.audio_system,
            application_only: settings.audio_window_only,
            microphone: settings
                .audio_microphone
                .then(|| settings.audio_microphone_device_id.clone()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Intent {
    target: Target,
    sources: Sources,
}

impl Intent {
    pub(super) fn new(window: &WindowInfo, settings: &RecordingSettings) -> Option<Self> {
        if settings.application_audio() && !window.application_available() {
            return None;
        }
        Some(Self {
            target: Target::Window {
                hwnd: window.handle,
                pid: window.pid,
                class: window.class.clone(),
                created: window.created,
            },
            sources: settings.into(),
        })
    }

    pub(super) fn display(settings: &RecordingSettings) -> Self {
        Self {
            target: Target::Display(settings.last_display_id.clone()),
            sources: settings.into(),
        }
    }

    pub(super) fn window(&self, settings: &RecordingSettings) -> Option<isize> {
        match self.target {
            Target::Window { hwnd, .. } if self.sources == Sources::from(settings) => Some(hwnd),
            _ => None,
        }
    }

    pub(super) fn matches(
        &self,
        target: &WindowTarget,
        created_now: Option<u64>,
        settings: &RecordingSettings,
    ) -> bool {
        let Target::Window {
            pid,
            class,
            created,
            ..
        } = &self.target
        else {
            return false;
        };
        self.window(settings) == Some(target.hwnd)
            && *pid == target.pid
            && class == &target.class
            && *created == created_now
            && (!settings.application_audio() || created_now.is_some_and(|t| t != 0))
    }
}

pub(super) fn scoped(payload: isize) -> bool {
    payload > 0 && (payload as usize & FLAG) != 0
}

fn name(payload: usize) -> Vec<u16> {
    platform_win::wide(&format!(
        r"Local\Highlighter.RecordingWindow.v1.{payload:014x}"
    ))
}

pub struct RecordingRequest {
    payload: usize,
    command: usize,
    _lease: OwnedHandle,
}

impl RecordingRequest {
    pub fn command(&self) -> usize {
        self.command | self.payload << 8
    }

    pub fn display(settings: &RecordingSettings) -> Option<Self> {
        if settings.last_display_id.is_empty() {
            return None;
        }
        Self::publish(&Intent::display(settings))
    }

    pub(super) fn publish(intent: &Intent) -> Option<Self> {
        let bytes = serde_json::to_vec(intent).ok()?;
        if bytes.len() >= SIZE {
            return None;
        }
        let mut nonce = [0; size_of::<usize>()];
        unsafe {
            if BCryptGenRandom(
                null_mut(),
                nonce.as_mut_ptr(),
                nonce.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            ) < 0
            {
                return None;
            }
            let payload = FLAG | (usize::from_ne_bytes(nonce) & (FLAG - 1));
            let raw = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                SIZE as u32,
                name(payload).as_ptr(),
            );
            if raw.is_null() {
                return None;
            }
            let collided = GetLastError() == ERROR_ALREADY_EXISTS;
            let section = OwnedHandle::from_raw_handle(raw);
            if collided {
                return None;
            }
            let view = MapViewOfFile(raw, FILE_MAP_WRITE, 0, 0, SIZE);
            if view.Value.is_null() {
                return None;
            }
            // A fresh pagefile-backed section is zero initialized.
            view.Value
                .cast::<u8>()
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            UnmapViewOfFile(view);
            Some(Self {
                payload,
                command: match intent.target {
                    Target::Window { .. } => crate::home::RECORD_START_WINDOW,
                    Target::Display(_) => crate::home::RECORD_START,
                },
                _lease: section,
            })
        }
    }
}

pub(super) fn read(payload: isize) -> Option<Intent> {
    if !scoped(payload) {
        return None;
    }
    let mut bytes = [0u8; SIZE];
    unsafe {
        let raw = OpenFileMappingW(FILE_MAP_READ, 0, name(payload as usize).as_ptr());
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let view = MapViewOfFile(handle.as_raw_handle(), FILE_MAP_READ, 0, 0, SIZE);
        if view.Value.is_null() {
            return None;
        }
        bytes
            .as_mut_ptr()
            .copy_from_nonoverlapping(view.Value.cast(), SIZE);
        UnmapViewOfFile(view);
    }
    let end = bytes.iter().position(|b| *b == 0)?;
    serde_json::from_slice(&bytes[..end]).ok()
}

impl WindowInfo {
    pub fn process_id(&self) -> u32 {
        self.pid
    }

    pub fn application_available(&self) -> bool {
        self.created.is_some() && !self.app.is_empty()
    }

    pub fn window_request(&self, settings: &RecordingSettings) -> Option<RecordingRequest> {
        // Process loopback must go through its own affirmative prompt.
        if settings.application_audio() {
            return None;
        }
        let intent = Intent::new(self, settings)?;
        RecordingRequest::publish(&intent)
    }

    pub fn application_request(&self, settings: &RecordingSettings) -> Option<RecordingRequest> {
        if !settings.application_audio() || !self.application_available() {
            return None;
        }
        let intent = Intent::new(self, settings)?;
        // The host verifies once more and pins the process across countdown.
        let target = window_target(self.handle).ok()?;
        let _verified = Binding::bind(&target, &intent, settings)?;
        RecordingRequest::publish(&intent)
    }
}
