//! VT3 PRO MAX / VT9Pro / VT9 Pro 4K：仅监听 FF00:0002 的 BB 状态，不发送命令。
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct RapooVt3Pro;
const REPORT: u8 = 0xbb;
const LENGTH: u16 = 7;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x24ae
        && matches!(i.product_id, 0x1244 | 0x185a | 0x1205)
        && i.usage_page == 0xff00
        && i.usage == 2
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && i.feature_len == 0
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.input_report_ids(i, LENGTH, &[REPORT]))
}

fn discover_with(
    interfaces: &[HidInterface],
    proof: impl Fn(&HidInterface) -> bool,
) -> Vec<Target> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .filter(|i| proof(i))
        .map(|i| {
            let mut target = Target::new(BackendId::RapooVt3Pro, i, 0);
            target.name = match i.product_id {
                0x185a => "Rapoo VT9Pro",
                0x1205 => "Rapoo VT9 Pro 4K",
                _ => "Rapoo VT3 PRO MAX",
            }
            .into();
            target.family = DeviceFamily::Mouse;
            target
        })
        .collect()
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..2] != [REPORT, 0xb0]
        || !matches!(frame[5], 1 | 2)
        || frame[6] > 100
    {
        return None;
    }
    Some(Battery::reading(Some(frame[6]), Some(frame[5] == 2)))
}

fn read_with(
    target: &Target,
    mut receive: impl FnMut(u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if target.backend != BackendId::RapooVt3Pro
        || target.address != 0
        || !control(&target.interface)
    {
        return Err(UNAVAILABLE.into());
    }
    let deadline = Instant::now() + Duration::from_millis(3500);
    for _ in 0..32 {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let Some(frame) = receive(left.as_millis().max(1) as u32) else {
            break;
        };
        if let Some(battery) = battery(&frame) {
            return Ok(Snapshot::fresh(target.clone(), battery));
        }
    }
    Err(UNAVAILABLE.into())
}

impl DeviceBackend for RapooVt3Pro {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |i| proven(api, i)))
    }

    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let i = &target.interface;
        if target.backend != BackendId::RapooVt3Pro || target.address != 0 || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open_read_only(i)?;
        read_with(target, |timeout| device.read_report(timeout))
    }
}
