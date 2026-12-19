//! HECATE G3M PRO battery only. No configuration session or DPI writes.
use super::*;
use crate::hid::HidDevice;

pub struct G3m;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x320f && i.product_id == 0x706e && i.usage_page == 0xff1c && i.usage == 0x0092
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == 64 && i.output_len == 64
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, 4, 64))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn candidate(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::G3m, i, 0);
    target.name = "HECATE G3M PRO".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn request() -> [u8; 64] {
    let mut packet = [0; 64];
    packet[..5].copy_from_slice(&[0x04, 0x20, 0x00, 0x1a, 0x06]);
    packet
}

fn reply(frame: &[u8]) -> Option<Battery> {
    if frame.len() != 64
        || frame[0] != 0x04
        || frame[3] != 0x1a
        || matches!(frame[7], 0xfe | 0xff)
        || frame[8] > 100
        || frame == request()
    {
        return None;
    }
    Some(Battery::reported(frame[8]))
}

impl DeviceBackend for G3m {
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
        if target.backend != BackendId::G3m || !proven(api, interface) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let response = device
            .transact(&request(), 1000, |r| reply(r).is_some())
            .and_then(|r| reply(&r));
        let battery = response.ok_or(UNAVAILABLE)?;
        let mut target = candidate(interface);
        target.verified_identity = true;
        Ok(Snapshot::fresh(target, battery))
    }
}
