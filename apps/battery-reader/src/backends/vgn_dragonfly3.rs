//! VGN Dragonfly3 SE / Pro receiver battery. No configuration probes.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct VgnDragonfly3;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x391d
        && matches!(i.product_id, 0x1a01 | 0x1a03)
        && i.usage_page == 0xff01
        && i.usage == 0x10
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, LENGTH, 0, LENGTH))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn candidate(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::VgnDragonfly3, i, 0);
    target.name = if i.product_id == 0x1a03 {
        "VGN Dragonfly3 Pro"
    } else {
        "VGN Dragonfly3 SE"
    }
    .into();
    target.family = DeviceFamily::Mouse;
    target
}

fn request() -> [u8; 65] {
    let mut packet = [0; 65];
    packet[..3].copy_from_slice(&[0, 0x55, 0x30]);
    packet
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    Battery(u8),
    Wired,
}

fn reply(frame: &[u8]) -> Option<Reply> {
    // Unnumbered Windows input omits the leading report-ID slot.
    if frame.len() != 64 || frame[1] != 0x30 || frame == &request()[1..] {
        return None;
    }
    match frame[9] {
        0 if frame[8] <= 100 => Some(Reply::Battery(frame[8])),
        1 => Some(Reply::Wired),
        _ => None,
    }
}

fn receiver_reply(frame: &[u8], pid: u16) -> Option<Reply> {
    if pid == 0x1a03 && frame.first() != Some(&0xaa) {
        return None;
    }
    reply(frame)
}

impl DeviceBackend for VgnDragonfly3 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            candidate,
        ))
    }

    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let interface = &target.interface;
        if target.backend != BackendId::VgnDragonfly3 || !proven(api, interface) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let mut remaining = 32;
        let response = device
            .transact_with_input_report(&request(), 0, 1000, |r| {
                remaining -= 1;
                receiver_reply(r, interface.product_id).is_some() || remaining == 0
            })
            .and_then(|r| receiver_reply(&r, interface.product_id));
        let response = response.ok_or(UNAVAILABLE)?;
        let mut target = candidate(interface);
        target.verified_identity = true;
        let (battery, battery_at, unavailable) = match response {
            Reply::Battery(percent) => (
                Some(Battery::reported(percent)),
                Some(Instant::now()),
                false,
            ),
            Reply::Wired => (None, None, true),
        };
        Ok(Snapshot {
            target,
            battery,
            battery_at,
            battery_unavailable: unavailable,
            connected: true,
        })
    }
}
