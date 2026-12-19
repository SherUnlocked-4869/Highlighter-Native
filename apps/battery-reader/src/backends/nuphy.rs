//! NuPhyIO battery read, independently implemented from BatteryHub's protocol notes.
//! Pinned source and hardware-validation limits: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;

pub struct Nuphy;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn model(i: &HidInterface) -> Option<&'static str> {
    if i.vendor_id != 0x19f5 {
        return None;
    }
    match i.product_id {
        0x1037 => Some("NuPhy Node 100 LP"),
        0xa011 | 0x8f01 => Some("NuPhy WH80"),
        0x2620 => Some("NuPhy Kick75 IO"),
        0x8f0b => Some("RK T98 2.4G"),
        _ => None,
    }
}

fn management(i: &HidInterface) -> bool {
    model(i).is_some() && i.usage_page == 1 && i.usage == 0
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH && i.feature_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, LENGTH, 0, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Nuphy, i, 0);
    t.name = model(i).unwrap_or("NuPhy Keyboard").into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut frame = [0; LENGTH as usize];
    frame[..9].copy_from_slice(&[0, 0x55, 5, 0, 0x21, 1, 0x20, 0, 0]);
    frame
}

fn battery(frame: &[u8]) -> Option<Battery> {
    // The descriptor-proven zero Report ID is removed by the transport.
    if frame.len() != 64
        || frame[..2] != [0xaa, 5]
        || frame[4..8] != [1, 0x20, 0, 0]
        || frame[4..].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != frame[3]
    {
        return None;
    }
    let raw = frame[8] ^ frame[2];
    if raw & 0x7f > 100 {
        return None;
    }
    // NuPhyIO reports coarse ten-point levels; do not advertise 1% accuracy.
    Some(Battery {
        percent: Some(raw & 0x7f),
        charging: Some(raw & 0x80 != 0),
        estimated_percent: None,
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::Nuphy || t.address != 0 || !control(i) || t.key != target(i).key {
        return Err(UNAVAILABLE.into());
    }
    let frame = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, battery))
}

impl DeviceBackend for Nuphy {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            target,
        ))
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::Nuphy || !control(i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let current = candidates(&interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&i.path)
                    && current.serial == i.serial
                    && proven(api, current)
            })
            .ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(current)?;
        read_with(t, |packet| {
            let mut remaining = 32u8;
            device.transact_with_input_report(packet, 0, 600, |frame| {
                remaining = remaining.saturating_sub(1);
                battery(frame).is_some() || remaining == 0
            })
        })
    }
}
