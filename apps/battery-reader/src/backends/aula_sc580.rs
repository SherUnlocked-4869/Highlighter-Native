//! AULA SC580 read-only device-info query. Protocol sources: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;

pub struct AulaSc580;
const LENGTH: u16 = 33;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    matches!(
        (i.vendor_id, i.product_id),
        (0x089d, 0x062f) | (0x088d, 0x062e)
    ) && i.usage_page == 0xff02
        && i.usage == 0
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
            .and_then(|d| d.single_input_output_report_ids(i, LENGTH, LENGTH))
            == Some((0, 0))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaSc580, i, 0);
    // The USB IDs are shared with other mice; only an M137 response proves SC580.
    t.name = "Wireless Mouse".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    r[1..4].copy_from_slice(&[0x30, 0, 1]);
    r
}

fn battery(r: &[u8]) -> Option<Battery> {
    if r.len() != 32
        || r[..4] != [0x30, 0, 1, 11]
        || &r[4..8] != b"M137"
        || r[12] > 2
        || r[13] > 100
        || r[14] != 1
        || r[4..31].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != r[31]
    {
        return None;
    }
    Some(Battery::reading(Some(r[13]), Some(r[12] == 1)))
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::AulaSc580 || t.address != 0 || !control(i) || t.key != target(i).key
    {
        return Err(UNAVAILABLE.into());
    }
    let reply = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&reply).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.name = "AULA SC580".into();
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, battery))
}

impl DeviceBackend for AulaSc580 {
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
        if t.backend != BackendId::AulaSc580 || !control(i) {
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
            device.transact_with_input_report(packet, 0, 600, |r| {
                remaining = remaining.saturating_sub(1);
                battery(r).is_some() || remaining == 0
            })
        })
    }
}
