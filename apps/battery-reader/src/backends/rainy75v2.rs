//! WOBKEY Rainy75 V2 battery read. This is not the first Rainy75's protocol.
//! Source: BatteryHub rainy75v2.rs / issue 1126, pinned in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Rainy75V2;
const LENGTH: u16 = 257;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x36b0
        && matches!(i.product_id, 0x3071 | 0x3075)
        && i.usage_page == 0xff60
        && i.usage == 0x61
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
            .is_some_and(|d| d.only_reports(i, 0, LENGTH, 0, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Rainy75V2, i, 0);
    t.name = "WOBKEY Rainy75 V2".into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    r[..5].copy_from_slice(&[0, 0xbe, 0xbb, 4, 0xed]);
    r
}

fn battery(frame: &[u8]) -> Option<Battery> {
    // Capacity is 256 payload bytes, but the complete embedded frame can be
    // returned without padding. Validate its boundary rather than requiring padding.
    if !(6..=usize::from(LENGTH - 1)).contains(&frame.len())
        || frame[..2] != [0xbe, 0xbb]
        || !matches!(frame[2], 6 | 10 | 14)
        || frame.get(usize::from(frame[2]) - 1) != Some(&0xed)
        || !(1..=100).contains(&frame[3])
        || frame[4] > 2
    {
        return None;
    }
    // Full is a state, not permission to replace the device's value with 100.
    Some(Battery {
        percent: Some(frame[3]),
        charging: Some(frame[4] == 2),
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
    if t.backend != BackendId::Rainy75V2 || t.address != 0 || !control(i) || t.key != target(i).key
    {
        return Err(UNAVAILABLE.into());
    }
    let frame = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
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

impl DeviceBackend for Rainy75V2 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::Rainy75V2 || !control(i) {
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
            let response = device.transact_with_input_report(packet, 0, 2000, |frame| {
                remaining = remaining.saturating_sub(1);
                battery(frame).is_some() || remaining == 0
            });
            trace::record(
                current,
                BackendId::Rainy75V2,
                "query-battery",
                0,
                0xbb,
                packet.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(frame) if battery(frame).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
