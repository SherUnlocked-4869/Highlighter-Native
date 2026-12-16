//! Bind a short probe to one console endpoint. Never activate a replacement
//! microphone implicitly or include an endpoint ID in diagnostics.
use std::{
    io,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::Result,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Role {
    Loopback,
    Microphone,
}
impl Role {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Microphone => "microphone",
        }
    }

    pub(super) fn check<T>(self, stage: &str, result: Result<T>) -> io::Result<T> {
        result.map_err(|error| {
            let code = error.code();
            let reason = match code {
                AUDCLNT_E_DEVICE_INVALIDATED => "device invalidated",
                AUDCLNT_E_RESOURCES_INVALIDATED => "resources invalidated",
                AUDCLNT_E_SERVICE_NOT_RUNNING => "service not running",
                _ => "failed",
            };
            io::Error::other(format!(
                "{} {stage} {reason} HRESULT=0x{:08X}",
                self.label(),
                code.0
            ))
        })
    }

    fn default_endpoint(self, devices: &IMMDeviceEnumerator) -> Result<(IMMDevice, Vec<u16>)> {
        let flow = if self == Self::Loopback {
            eRender
        } else {
            eCapture
        };
        unsafe {
            let endpoint = devices.GetDefaultAudioEndpoint(flow, eConsole)?;
            let raw = endpoint.GetId()?;
            if raw.is_null() {
                return Err(windows::core::Error::from_hresult(
                    AUDCLNT_E_DEVICE_INVALIDATED,
                ));
            }
            let id = raw.as_wide().to_vec();
            CoTaskMemFree(Some(raw.as_ptr().cast()));
            if id.is_empty() {
                return Err(windows::core::Error::from_hresult(
                    AUDCLNT_E_DEVICE_INVALIDATED,
                ));
            }
            Ok((endpoint, id))
        }
    }

    fn same_endpoint(self, expected: &[u16], current: &[u16]) -> io::Result<()> {
        if current.is_empty() || current != expected {
            return Err(io::Error::other(format!(
                "{} default endpoint changed",
                self.label()
            )));
        }
        Ok(())
    }
}

pub(super) struct Binding {
    pub role: Role,
    devices: IMMDeviceEnumerator,
    id: Vec<u16>,
    last_check: Instant,
}
impl Binding {
    pub(super) fn open(role: Role) -> Result<(Self, IMMDevice)> {
        let devices = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let (endpoint, id) = role.default_endpoint(&devices)?;
        Ok((
            Self {
                role,
                devices,
                id,
                last_check: Instant::now(),
            },
            endpoint,
        ))
    }

    pub(super) fn verify(&mut self, final_check: bool) -> io::Result<()> {
        if !final_check && self.last_check.elapsed() < Duration::from_millis(250) {
            return Ok(());
        }
        let (_, current) = self.role.check(
            "default endpoint",
            self.role.default_endpoint(&self.devices),
        )?;
        self.last_check = Instant::now();
        self.role.same_endpoint(&self.id, &current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_fault_rejects_replacement_without_logging_identifiers() {
        let old = "private-source".encode_utf16().collect::<Vec<_>>();
        let new = "private-replacement".encode_utf16().collect::<Vec<_>>();
        let role = Role::Loopback;
        role.same_endpoint(&old, &old).unwrap();
        let error = role.same_endpoint(&old, &new).unwrap_err();
        assert_eq!(error.to_string(), "loopback default endpoint changed");
    }
}
