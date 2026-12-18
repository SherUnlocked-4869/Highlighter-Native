//! Read-only Weisheng keyboard receiver protocol used by VGN / VXE.
//! The shared USB ID does not identify a brand or a particular keyboard model.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct VgnKeyboard;
const QUERY_TIMEOUT_MS: u32 = 2_500;

fn management(i: &HidInterface) -> bool {
    matches!(
        (i.vendor_id, i.product_id),
        (0x320f, 0x5088) | (0x373b, 0x1012)
    ) && i.usage_page == 0xff1c
        && i.usage == 0x0092
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == 64 && i.output_len == 64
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

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface)
            .is_some_and(|caps| caps.only_input_output_report(interface, 4, 64))
}

fn target(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::VgnKeyboard, i, 0);
    target.family = DeviceFamily::Keyboard;
    if target.name.trim().is_empty() {
        target.name = format!("2.4G {}", crate::tr!("键盘"));
    }
    target
}

fn request() -> [u8; 64] {
    let mut frame = [0; 64];
    frame[..5].copy_from_slice(&[4, 0, 0, 0x1a, 6]);
    frame
}

fn asleep(reply: &[u8]) -> bool {
    reply.len() == 64 && reply[..5] == [4, 0, 0, 0xff, 6]
}

fn battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 64 || reply[..5] != [4, 0, 0, 0x1a, 6] || reply[8] > 100 || reply == request()
    {
        return None;
    }
    // No established charging field or response checksum. An all-zero payload
    // is a query echo, not evidence of an empty battery.
    Some(Battery {
        percent: Some(reply[8]),
        estimated_percent: None,
        charging: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    if !control(target.hid()?) {
        return Err(fail());
    }
    let reply = exchange(&request(), QUERY_TIMEOUT_MS).ok_or_else(fail)?;
    let battery = battery(&reply).ok_or_else(fail)?;
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for VgnKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |request, timeout| {
            let started = Instant::now();
            let response = device.transact(request, timeout, |r| battery(r).is_some() || asleep(r));
            let sleep = response.as_deref().is_some_and(asleep);
            trace::record(
                interface,
                BackendId::VgnKeyboard,
                if sleep {
                    "query-battery-asleep"
                } else {
                    "query-battery"
                },
                4,
                0x1a,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if response.is_some() && !sleep {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}
