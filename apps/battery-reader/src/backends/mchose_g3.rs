//! G3 V2/Pro read-only battery command. Pinned sources: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;

pub struct MchoseG3;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837
        && matches!(i.product_id, 0x4245 | 0x418c)
        && i.usage_page == 0xff01
        && i.usage == 0x10
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH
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
    let mut t = Target::new(BackendId::MchoseG3, i, 0);
    t.name = "MCHOSE G3 V2 / Pro".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[1..9].copy_from_slice(&[0x55, 0x30, 0xa5, 0x0b, 0x2e, 1, 1, 1]);
    packet
}

fn battery(frame: &[u8]) -> Option<Battery> {
    // HidDevice removes the descriptor-proven zero report slot after reading.
    if frame.len() != 64 || frame[..2] != [0xaa, 0x30] || !(1..=100).contains(&frame[8]) {
        return None;
    }
    Some(Battery::reading(
        Some(frame[8]),
        match frame[9] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
    ))
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::MchoseG3 || t.address != 0 || !control(i) || t.key != target(i).key {
        return Err(UNAVAILABLE.into());
    }
    let frame = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, battery))
}

impl DeviceBackend for MchoseG3 {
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
        if t.backend != BackendId::MchoseG3 {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        if !candidates(&interfaces).into_iter().any(|current| {
            current.path.eq_ignore_ascii_case(&i.path)
                && current.serial == i.serial
                && proven(api, current)
        }) {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open(i)?;
        read_with(t, |packet| {
            let mut remaining = 32u8;
            device.transact_with_input_report(packet, 0, 1000, |frame| {
                remaining = remaining.saturating_sub(1);
                battery(frame).is_some() || remaining == 0
            })
        })
    }
}
