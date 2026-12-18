//! MCHOSE USB receivers. Match the product AND management collection before
//! sending a battery query. Ignore boot input, firmware and charging docks.
mod io;
mod reports;

use super::{Batch, Device, Issue, Kind, Level, pnp};
use io::Channel;
use std::{
    collections::BTreeMap,
    fs::File,
    os::windows::io::AsRawHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;

#[derive(Clone, Copy)]
enum Protocol {
    Mouse4d,
    G3,
    Inverted(u8),
    Legacy,
    Qhw,
    Glw,
    By,
    Mc,
    V9,
}

struct Receiver {
    channel: Channel,
    name: String,
    pid: u16,
    protocol: Protocol,
}

struct Descriptor(PHIDP_PREPARSED_DATA);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            HidD_FreePreparsedData(self.0);
        }
    }
}

impl Descriptor {
    fn supports(&self, ty: HIDP_REPORT_TYPE, id: u8, length: u16) -> bool {
        let mut bytes = [0u8; 65];
        (1..=65).contains(&length)
            && unsafe {
                HidP_InitializeReportForID(ty, id, self.0, bytes.as_mut_ptr(), length.into())
                    == HIDP_STATUS_SUCCESS
            }
    }
}

fn product(file: &File) -> String {
    let mut buf = [0u16; 128];
    if !unsafe {
        HidD_GetProductString(
            file.as_raw_handle(),
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
        )
    } {
        return String::new();
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim()
        .replace(char::is_control, "")
}

fn candidate(file: File, instance: &str, deadline: Instant) -> Option<Receiver> {
    let handle = file.as_raw_handle();
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    let mut raw = 0;
    if !unsafe { HidD_GetAttributes(handle, &mut attrs) }
        || !unsafe { HidD_GetPreparsedData(handle, &mut raw) }
    {
        return None;
    }
    let descriptor = Descriptor(raw);
    let mut caps = HIDP_CAPS::default();
    if unsafe { HidP_GetCaps(raw, &mut caps) } != HIDP_STATUS_SUCCESS {
        return None;
    }
    let input = caps.InputReportByteLength;
    let output = caps.OutputReportByteLength;
    let feature = caps.FeatureReportByteLength;
    let pair = |id| {
        descriptor.supports(HidP_Input, id, input) && descriptor.supports(HidP_Output, id, output)
    };
    let same = |len, id| input == len && output == len && pair(id);
    let pid = attrs.ProductID;
    let protocol = match (attrs.VendorID, pid, caps.UsagePage, caps.Usage) {
        (
            0x3837,
            0x1014 | 0x1016 | 0x1018 | 0x101c | 0x101d | 0x102c | 0x102d | 0x4028,
            0xff01,
            1,
        ) if same(64, 0x4d) => Protocol::Mouse4d,
        (0x3837, 0x4245 | 0x418c, 0xff01, 0x10) if same(65, 0) => Protocol::G3,
        (
            0x3837,
            0x1001 | 0x100a | 0x100b | 0x100c | 0x1012 | 0x1020 | 0x4018 | 0x4023 | 0x4019 | 0x4021
            | 0x4015,
            0xff01,
            1,
        )
        | (0x5253, 0x1011 | 0x1020 | 0x1021, 0xff01, 1)
        | (0x41e4, 0x1101 | 0x1102, 0xff01, 1)
            if feature == 65 || (pid == 0x100c && feature == 21) =>
        {
            let id = [0x11, 0x12]
                .into_iter()
                .find(|&id| descriptor.supports(HidP_Feature, id, feature))?;
            if pid == 0x100c
                && (id != 0x11 || input < 3 || !descriptor.supports(HidP_Input, 0x13, input))
            {
                return None;
            }
            Protocol::Inverted(id)
        }
        (0x2023, 0xf013 | 0xf015 | 0xf017..=0xf019 | 0xf024, 0xffff, 0)
            if feature == 65 && descriptor.supports(HidP_Feature, 0, feature) =>
        {
            Protocol::Legacy
        }
        (0x3837, 0x1015 | 0x2023 | 0x2025 | 0x2029, 0xff80, 1)
            if input >= 11 && output >= 9 && pair(0x4d) =>
        {
            Protocol::Qhw
        }
        (0x3837, 0x3033, 1, 0) if same(65, 0) && instance.contains("&MI_01") => Protocol::Glw,
        (0x3837, 0x201b, 0xff02, 0 | 2)
        | (0x41e4, 0x2001, 0xff02 | 0xff04, 2)
        | (0x41e4, 0x2004, 0xff02, 2)
            if same(20, 0x13) =>
        {
            Protocol::By
        }
        (0x3837, 0x6011 | 0x6013, 0xff07, 0x0222) if same(64, 0x55) => Protocol::Mc,
        (0x3837, 0x600a | 0x600d | 0x6045, 0xff90, 1) | (0x291d, 0x385d, 0xff90, 1)
            if same(64, 0x55) =>
        {
            Protocol::V9
        }
        _ => return None,
    };
    let name = product(&file);
    let label = name.to_ascii_uppercase();
    let allowed = match protocol {
        Protocol::Glw => matches!(
            label.as_str(),
            "MCHOSE G87 V2 2.4G" | "MCHOSE G75 V2 2.4G" | "MCHOSE K99 V3 2.4G" | "MCHOSE K87S 2.4G"
        ),
        Protocol::By if pid != 0x201b => matches!(
            label.as_str(),
            "2.4G WIRELESS RECEIVER" | "MCHOSE 2.4G WIRELESS"
        ),
        Protocol::Mc => matches!(
            (pid, label.as_str()),
            (0x6011, "MCHOSE V9 PRO 2") | (0x6013, "MCHOSE R9")
        ),
        Protocol::Legacy if pid == 0xf024 => {
            label == "MCHOSE AX5 2.4G" && instance.contains("&MI_02")
        }
        Protocol::Inverted(_) if pid == 0x1021 => {
            label == "MCHOSE A7 PRO" && instance.contains("&MI_02")
        }
        Protocol::Mouse4d if pid == 0x101d => label == "MCHOSE V7 PRO",
        Protocol::V9 if pid == 0x6045 => label == "MCHOSE X9",
        Protocol::V9 if pid == 0x385d => label.contains("V9 PRO"),
        _ => !name.is_empty() && !label.contains("MAGDOCK"),
    };
    allowed.then_some(Receiver {
        channel: Channel {
            file,
            input: input.into(),
            output: output.into(),
            deadline,
        },
        name,
        pid,
        protocol,
    })
}

pub(super) fn read(deadline: Instant) -> Batch {
    let mut result = Batch::default();
    let Some(ids) = pnp::devices("HID") else {
        result.issue = Some(Issue::Incomplete);
        return result;
    };
    let mut groups = BTreeMap::new();
    for id in ids {
        let upper = id.to_ascii_uppercase();
        let Some(hw) = upper.split('\\').nth(1) else {
            continue;
        };
        if !matches!(
            hw.split('&').next(),
            Some("VID_3837" | "VID_41E4" | "VID_5253" | "VID_2023" | "VID_291D")
        ) {
            continue;
        }
        if Instant::now() >= deadline || groups.len() >= 16 {
            result.issue = Some(Issue::Incomplete);
            break;
        }
        let Some(paths) = pnp::paths(&GUID_DEVINTERFACE_HID, Some(&id)) else {
            result.issue = Some(Issue::Incomplete);
            continue;
        };
        for path in paths {
            let Some(receiver) = pnp::open(&path).and_then(|f| candidate(f, &upper, deadline))
            else {
                continue;
            };
            let key = pnp::locate(&id)
                .and_then(pnp::container)
                .ok_or_else(|| id.clone());
            // Ambiguous management collections must never both receive a query.
            groups
                .entry(key)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(receiver));
        }
    }
    for slot in groups.into_values() {
        let Some(mut receiver) = slot else {
            result.issue = Some(Issue::Incomplete);
            continue;
        };
        if Instant::now() >= deadline {
            result.issue = Some(Issue::Incomplete);
            break;
        }
        receiver.channel.deadline = deadline.min(Instant::now() + Duration::from_millis(320));
        if let Some(device) = receiver.read() {
            result.devices.push(device);
        }
    }
    result.devices.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

impl Receiver {
    fn read(mut self) -> Option<Device> {
        let ch = &self.channel;
        let (kind, value) = match self.protocol {
            Protocol::Mouse4d => (Kind::Mouse, reports::mouse_4d(ch, self.pid)),
            Protocol::Inverted(id) => (Kind::Mouse, reports::inverted(ch, id, self.pid)),
            Protocol::Legacy => (Kind::Mouse, reports::legacy(ch)),
            Protocol::G3 => (Kind::Mouse, reports::g3(ch)),
            Protocol::Qhw => (Kind::Keyboard, reports::qhw(ch)),
            Protocol::Glw => (Kind::Keyboard, reports::glw(ch, &self.name)),
            Protocol::By => (Kind::Keyboard, reports::by(ch, self.pid, &mut self.name)?),
            Protocol::Mc => (Kind::Headphones, reports::mc(ch)),
            Protocol::V9 => (Kind::Headphones, reports::v9(ch, self.pid)),
        };
        let level = value
            .filter(|&n| n <= 100)
            .map_or(Level::Unknown, Level::Percent);
        Some(Device {
            name: self.name,
            kind,
            level,
        })
    }
}
