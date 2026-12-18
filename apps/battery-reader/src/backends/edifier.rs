//! Halo Space EC battery query; no audio settings or device identity commands.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Edifier;

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x2d99 && i.product_id == 0xe049 && i.usage_page == 0xff14 && i.usage == 1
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

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|caps| caps.only_reports(i, 0x2f, 64, 0x2e, 64))
}

fn request() -> [u8; 64] {
    let mut frame = [0; 64];
    // The first byte is already the Windows output report ID. No extra 00.
    frame[..7].copy_from_slice(&[0x2e, 0xaa, 0xec, 0xd0, 0, 0, 0x66]);
    frame
}

fn battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 64
        || reply[..6] != [0x2f, 0xbb, 0xec, 0xd0, 0, 1]
        || reply[7] != reply[1..7].iter().fold(0u8, |sum, b| sum.wrapping_add(*b))
    {
        return None;
    }
    let percent = reply[6] ^ 0xa5;
    if percent > 100 {
        return None;
    }
    // Only the one-byte payload is defined. Device scratch data in the tail
    // must never become charging, identity or another battery component.
    Some(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    if !control(target.hid()?) {
        return Err(fail());
    }
    let reply = exchange(&request()).ok_or_else(fail)?;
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

impl DeviceBackend for Edifier {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(|i| {
                let mut target = Target::new(BackendId::Edifier, i, 0);
                target.name = "EDIFIER Halo Space".into();
                target.family = DeviceFamily::Headset;
                target
            })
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
        read_with(target, |request| {
            let started = Instant::now();
            let response = device.transact(request, 1_200, |r| battery(r).is_some());
            trace::record(
                interface,
                BackendId::Edifier,
                "query-battery",
                0xec,
                0xd0,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if response.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}
