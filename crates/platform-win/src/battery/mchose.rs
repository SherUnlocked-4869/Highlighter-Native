//! MCHOSE USB receivers. Match the product AND management collection before
//! sending a battery query. Ignore boot input, firmware and charging docks.
mod reports;

use super::{Device, Kind, Level, hid::Interface, io::Channel};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;

#[derive(Clone, Copy)]
pub(super) enum Protocol {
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

pub(super) fn identify(interface: &Interface, instance: &str) -> Option<Protocol> {
    let descriptor = &interface.descriptor;
    let caps = &interface.caps;
    let input = caps.InputReportByteLength;
    let output = caps.OutputReportByteLength;
    let feature = caps.FeatureReportByteLength;
    let pair = |id| {
        descriptor.supports(HidP_Input, id, input) && descriptor.supports(HidP_Output, id, output)
    };
    let same = |len, id| input == len && output == len && pair(id);
    let pid = interface.pid;
    let protocol = match (interface.vid, pid, caps.UsagePage, caps.Usage) {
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
    Some(protocol)
}

impl Protocol {
    pub(super) fn read(
        self,
        ch: &Channel,
        pid: u16,
        instance: &str,
        mut name: String,
    ) -> Option<Device> {
        let label = name.to_ascii_uppercase();
        let allowed = match self {
            Protocol::Glw => matches!(
                label.as_str(),
                "MCHOSE G87 V2 2.4G"
                    | "MCHOSE G75 V2 2.4G"
                    | "MCHOSE K99 V3 2.4G"
                    | "MCHOSE K87S 2.4G"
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
        if !allowed {
            return None;
        }
        let (kind, value) = match self {
            Protocol::Mouse4d => (Kind::Mouse, reports::mouse_4d(ch, pid)),
            Protocol::Inverted(id) => (Kind::Mouse, reports::inverted(ch, id, pid)),
            Protocol::Legacy => (Kind::Mouse, reports::legacy(ch)),
            Protocol::G3 => (Kind::Mouse, reports::g3(ch)),
            Protocol::Qhw => (Kind::Keyboard, reports::qhw(ch)),
            Protocol::Glw => (Kind::Keyboard, reports::glw(ch, &name)),
            Protocol::By => (Kind::Keyboard, reports::by(ch, pid, &mut name)?),
            Protocol::Mc => (Kind::Headphones, reports::mc(ch)),
            Protocol::V9 => (Kind::Headphones, reports::v9(ch, pid)),
        };
        let level = value
            .filter(|&n| n <= 100)
            .map_or(Level::Unknown, Level::Percent);
        Some(Device {
            name,
            kind,
            level,
            container: None,
        })
    }
}
