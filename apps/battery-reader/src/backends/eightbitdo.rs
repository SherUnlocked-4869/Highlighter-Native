//! 8BitDo Pro 3 D-input mode. Receive-only: no mode, rumble or lighting writes.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct EightBitDo;
const REPORT_ID: u8 = 0x04;
const BATTERY_OFFSET: usize = 14;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x2dc8
        && i.product_id == 0x6009
        && i.usage_page == 1
        && i.usage == 5
        && (15..=64).contains(&i.input_len)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    management(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.input_report_ids(i, i.input_len, &[REPORT_ID]))
}

fn candidate(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::EightBitDo, i, 0);
    target.name = "8BitDo Pro 3".into();
    target.family = DeviceFamily::Gamepad;
    target
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            management(i)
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

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() <= BATTERY_OFFSET || frame[0] != REPORT_ID {
        return None;
    }
    let raw = frame[BATTERY_OFFSET];
    let percent = raw & 0x7f;
    if percent > 100 {
        return None;
    }
    Some(Battery {
        percent: Some(percent),
        estimated_percent: None,
        // At exactly 100% the controller is reported as charged, not actively
        // charging, matching SDL's state mapping.
        charging: Some(raw & 0x80 != 0 && percent < 100),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn receive(mut read: impl FnMut(u32) -> Option<Vec<u8>>) -> Option<(Battery, usize)> {
    let deadline = Instant::now() + Duration::from_millis(400);
    for _ in 0..64 {
        let left = deadline.checked_duration_since(Instant::now())?;
        let frame = read(left.as_millis().max(1) as u32)?;
        if let Some(battery) = battery(&frame) {
            return Some((battery, frame.len()));
        }
    }
    None
}

impl DeviceBackend for EightBitDo {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(candidate)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::EightBitDo || !proven(api, interface) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open_read_only(interface)?;
        let started = Instant::now();
        let expected = usize::from(interface.input_len);
        let sample = receive(|timeout| {
            device
                .read_report(timeout)
                .filter(|frame| frame.len() == expected)
        });
        trace::record(
            interface,
            BackendId::EightBitDo,
            "read-input",
            u16::from(REPORT_ID),
            BATTERY_OFFSET as u8,
            usize::from(interface.input_len),
            sample.as_ref().map_or(0, |(_, bytes)| *bytes),
            started,
            if sample.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        let (battery, _) = sample.ok_or(UNAVAILABLE)?;
        let mut target = candidate(interface);
        target.verified_identity = true;
        Ok(Snapshot {
            target,
            battery: Some(battery),
            battery_at: Some(Instant::now()),
            battery_unavailable: false,
            connected: true,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        })
    }
}
