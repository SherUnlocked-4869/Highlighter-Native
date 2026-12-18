//! AULA SC580 read-only device-info query. Protocol sources: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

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
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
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
    Some(Battery {
        percent: Some(r[13]),
        charging: Some(r[12] == 1),
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::AulaSc580 || t.address != 0 || !control(i) || t.key != target(i).key
    {
        return Err(UNAVAILABLE.into());
    }
    let reply = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&reply).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.name = "AULA SC580".into();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for AulaSc580 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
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
            let started = Instant::now();
            let mut remaining = 32u8;
            let reply = device.transact_with_input_report(packet, 0, 600, |r| {
                remaining = remaining.saturating_sub(1);
                battery(r).is_some() || remaining == 0
            });
            trace::record(
                current,
                BackendId::AulaSc580,
                "query-battery",
                0,
                0x30,
                packet.len(),
                reply.as_ref().map_or(0, Vec::len),
                started,
                match reply.as_deref() {
                    Some(r) if battery(r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            reply
        })
    }
}
