//! DJI Mic Mini family, firmware v2. Only the receiver's status IN pipe is used.
//! No audio capture, driver changes, OUT transfers or device configuration.
use super::{Batch, Device, Issue, Kind, Level, pnp};
use std::{
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::DEVPKEY_Device_Service, Usb::*},
        System::Registry::*,
    },
    core::{GUID, w},
};

const RECEIVER: &str = r"USB\VID_2CA3&PID_4011&MI_06";
const STATUS_IN: u8 = 0x86;

pub(super) fn read(deadline: Instant) -> Batch {
    let mut batch = Batch::default();
    let Some(ids) = pnp::devices("USB") else {
        batch.issue = Some(Issue::Incomplete);
        return batch;
    };
    for id in ids.iter().filter(|id| {
        id.rsplit_once('\\')
            .is_some_and(|(hw, _)| hw.eq_ignore_ascii_case(RECEIVER))
    }) {
        let Some(node) = pnp::locate(id) else {
            continue;
        };
        if !pnp::text(node, DEVPKEY_Device_Service)
            .is_some_and(|s| s.eq_ignore_ascii_case("WinUSB"))
        {
            batch.issue = Some(Issue::MicDriver);
            continue;
        }
        let Some(slots) = interface_paths(id, node).find_map(|path| receive(&path, deadline))
        else {
            batch.issue = Some(Issue::MicUnavailable);
            continue;
        };
        if slots.is_empty() {
            batch.issue = Some(Issue::NoTransmitters);
        }
        batch.devices.extend(slots);
    }
    batch
}

// Some WinUSB installations publish their own interface GUID. Restrict both
// the default and custom GUID lookups to the same MI_06 instance.
fn interface_paths(id: &str, node: u32) -> impl Iterator<Item = String> + '_ {
    let mut classes = vec![GUID_DEVINTERFACE_USB_DEVICE];
    let mut key = null_mut();
    if unsafe {
        CM_Open_DevNode_Key(
            node,
            KEY_QUERY_VALUE,
            0,
            RegDisposition_OpenExisting,
            &mut key,
            CM_REGISTRY_HARDWARE,
        )
    } == CR_SUCCESS
    {
        let mut buf = [0u16; 512];
        let mut bytes = size_of_val(&buf) as u32;
        let status = unsafe {
            let status = RegGetValueW(
                key,
                null(),
                w!("DeviceInterfaceGUIDs"),
                RRF_RT_REG_MULTI_SZ | RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            );
            RegCloseKey(key);
            status
        };
        if status == 0 {
            for part in buf.split(|&c| c == 0).take_while(|s| !s.is_empty()).take(4) {
                let hex = String::from_utf16_lossy(part).replace(['{', '}', '-'], "");
                if hex.len() == 32
                    && let Ok(guid) = u128::from_str_radix(&hex, 16)
                {
                    classes.push(GUID::from_u128(guid));
                }
            }
        }
    }
    classes
        .into_iter()
        .flat_map(move |guid| pnp::paths(&guid, Some(id)).unwrap_or_default())
}

struct Interface(WINUSB_INTERFACE_HANDLE);

impl Drop for Interface {
    fn drop(&mut self) {
        unsafe {
            WinUsb_Free(self.0);
        }
    }
}

fn receive(path: &str, deadline: Instant) -> Option<Vec<Device>> {
    if Instant::now() >= deadline {
        return None;
    }
    let file = pnp::open(path)?;
    let mut handle = null_mut();
    if unsafe { WinUsb_Initialize(file.as_raw_handle(), &mut handle) } == 0 {
        return None;
    }
    let usb = Interface(handle);
    let mut descriptor = USB_INTERFACE_DESCRIPTOR::default();
    if unsafe { WinUsb_QueryInterfaceSettings(usb.0, 0, &mut descriptor) } == 0
        || descriptor.bInterfaceNumber != 6
        || descriptor.bInterfaceClass != 0xff
    {
        return None;
    }
    // The timeout is a host-side pipe policy. Read just enough packets for a
    // complete status frame (a single frame can span multiple bulk transfers).
    let mut chunk = [0u8; 512];
    let mut stream = Vec::with_capacity(768);
    let mut names = ["DJI Mic Mini / Mini 2"; 2];
    for _ in 0..32 {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let ms = remaining.as_millis().clamp(1, 350) as u32;
        let mut len = 0;
        if unsafe {
            WinUsb_SetPipePolicy(
                usb.0,
                STATUS_IN,
                PIPE_TRANSFER_TIMEOUT,
                4,
                (&ms as *const u32).cast(),
            ) == 0
                || WinUsb_ReadPipe(
                    usb.0,
                    STATUS_IN,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut len,
                    null(),
                ) == 0
        } || len == 0
        {
            break;
        }
        stream.extend_from_slice(chunk.get(..len as usize)?);
        let mut start = 0;
        while start + 3 <= stream.len() {
            let n = stream[start + 1] as usize;
            if stream[start] == 0x55 && n >= 16 && stream[start + 2] == 4 {
                if start + n > stream.len() {
                    break;
                }
                let frame = &stream[start..start + n];
                if frame[8..12] == [0, 0x5b, 3, 3] && valid_crc(frame) {
                    if let Some(devices) = status(frame, &names) {
                        return Some(devices);
                    }
                    read_names(frame, &mut names);
                    start += n;
                    continue;
                }
            }
            start += 1;
        }
        stream.drain(..start);
    }
    None
}

fn valid_crc(frame: &[u8]) -> bool {
    let mut crc = 0x3692u16;
    for &byte in frame {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0x8408 } else { 0 };
        }
    }
    crc == 0
}

// Mini and Mini 2 share a receiver. Only use an explicit model label when
// one was broadcast before the status frame. Ignore serial and level records.
fn read_names(frame: &[u8], names: &mut [&'static str; 2]) {
    let mut data = &frame[14..frame.len() - 2];
    if u16::from_le_bytes([frame[12], frame[13]]) as usize != data.len() {
        return;
    }
    while data.len() >= 6 {
        let end = 6 + usize::from(data[5]);
        let Some(value) = data.get(6..end) else { break };
        if data[0] == 6 && matches!(data[1], 1 | 2) {
            let name = &mut names[usize::from(data[1] - 1)];
            if value == b"DJI Mic Mini 2" {
                *name = "DJI Mic Mini 2";
            } else if value == b"DJI Mic Mini" {
                *name = "DJI Mic Mini";
            }
        }
        data = &data[end..];
    }
}

fn status(frame: &[u8], names: &[&str; 2]) -> Option<Vec<Device>> {
    if !matches!(frame.len(), 54 | 86 | 118) || frame[12] as usize != frame.len() - 16 {
        return None;
    }
    let slots = (frame.len() - 54) / 32;
    let mut mask = 0u8;
    let mut devices = Vec::with_capacity(slots);
    for slot in frame[52..frame.len() - 2].chunks_exact(32) {
        let tx = slot[1];
        if slot[0] != 2 || !(1..=2).contains(&tx) || slot[2..6] != [0, 0, 0, 26] {
            return None;
        }
        mask |= 1 << (tx - 1);
        // The firmware gauge counts depletion, not remaining charge.
        let level = match (slot[7] >> 2) & 7 {
            0 => Level::Unknown,
            raw => Level::Bars(8 - raw, 7),
        };
        devices.push(Device {
            name: format!("{} · TX{tx}", names[usize::from(tx - 1)]),
            kind: Kind::Microphone,
            level,
            container: None,
        });
    }
    // A reconnect can change the mask one update ahead of the slot list.
    if mask.count_ones() as usize != slots || mask != frame[44] & 3 {
        return None;
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Some(devices)
}
