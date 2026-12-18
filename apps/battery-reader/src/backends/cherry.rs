//! Fixed MX 2.0S WL Pro and PIXIU75 battery queries, without configuration writes.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Cherry;

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x046a
        && matches!(i.product_id, 0x01e0 | 0x01de | 0x01e4 | 0x01e2)
        && i.usage_page == 0xff1c
        && i.usage == 0x0092
}

fn pixiu(i: &HidInterface) -> bool {
    matches!(i.product_id, 0x01e4 | 0x01e2)
}

fn pixiu_group(i: &HidInterface) -> Option<String> {
    if !management(i) || !pixiu(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[2].contains('\\')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    let pid = format!("{:04x}", i.product_id);
    for (prefix, expected) in [("vid_", "046a"), ("pid_", pid.as_str()), ("mi_", "01")] {
        let values: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        if values.as_slice() != [expected] {
            return None;
        }
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let [collection] = collections.as_slice() else {
        return None;
    };
    if collection.len() != 2 || !collection.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (instance, suffix) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 2
        || suffix.len() != 4
        || !suffix.starts_with("00")
        || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "{}#vid_046a&pid_{pid}&mi_01#{instance}#{}",
        parts[0], parts[3]
    ))
}

fn control(i: &HidInterface) -> bool {
    management(i)
        && i.input_len == 64
        && i.output_len == 64
        && match i.product_id {
            0x01e0 => i.product == "MX 2.0S Pro Dongle",
            0x01de => i.product == "MX 2.0S WL Pro",
            0x01e4 => i.product == "PIXIU75 Dongle",
            0x01e2 => i.product == "PIXIU 75",
            _ => false,
        }
        && i.path
            .to_ascii_lowercase()
            .split(['#', '&'])
            .any(|p| p == "mi_01")
        && (!pixiu(i)
            || (i.feature_len == 0
                && pixiu_group(i).is_some()
                && i.path
                    .to_ascii_lowercase()
                    .split(['#', '&'])
                    .any(|part| part == "col04")))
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
                            && if pixiu(i) {
                                pixiu_group(i) == pixiu_group(other)
                            } else {
                                channel::collection_group(i) == channel::collection_group(other)
                            }
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|caps| {
            if pixiu(interface) {
                caps.single_input_output_byte_report_ids(interface, 64, 64) == Some((4, 4))
            } else {
                caps.only_input_output_report(interface, 4, 64)
            }
        })
}

fn request() -> [u8; 64] {
    let mut frame = [0; 64];
    frame[..5].copy_from_slice(&[4, 0x20, 0, 0x1a, 6]);
    frame
}

fn battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 64
        || reply[..5] != [4, 0x20, 0, 0x1a, 6]
        || reply[7] != 0
        || !(1..=100).contains(&reply[8])
        || reply[9] > 1
    {
        return None;
    }
    // A zero reply is indistinguishable from an echoed query. Its battery
    // meaning is unverified, so it cannot replace or renew a valid observation.
    Some(Battery {
        percent: Some(reply[8]),
        estimated_percent: None,
        charging: Some(reply[9] == 1),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn pixiu_request() -> [u8; 64] {
    let mut frame = [0; 64];
    frame[..8].copy_from_slice(&[4, 0, 0, 0x1a, 4, 0, 0, 0]);
    frame
}

fn pixiu_reply(reply: &[u8]) -> bool {
    reply.len() == 64 && reply[..8] == [4, 0, 0, 0x1a, 4, 0, 0, 0]
}

fn pixiu_battery(reply: &[u8]) -> Option<Battery> {
    if !pixiu_reply(reply) || !(1..=100).contains(&reply[8]) {
        return None;
    }
    // Zero can echo the query. Reserved charging bits have no captured meaning.
    Some(Battery {
        percent: Some(reply[8]),
        estimated_percent: None,
        charging: match reply[9] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn pixiu_read_with(
    target: &Target,
    exchange: impl FnOnce(&[u8], &mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if target.backend != BackendId::Cherry || !pixiu(interface) || !control(interface) {
        return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
    }
    let started = Instant::now();
    let mut remaining = 32;
    let response = exchange(&pixiu_request(), &mut |frame| {
        remaining -= 1;
        // Stop on an unusable matching reply; a later old sample cannot replace it.
        pixiu_reply(frame) || remaining == 0
    });
    let battery = response.as_deref().and_then(pixiu_battery);
    trace::record(
        interface,
        BackendId::Cherry,
        "query-battery",
        0,
        0x1a,
        64,
        response.as_ref().map_or(0, Vec::len),
        started,
        match (&response, &battery) {
            (_, Some(_)) => trace::Outcome::Ok,
            (Some(_), None) => trace::Outcome::InvalidData,
            (None, None) => trace::Outcome::NoReply,
        },
    );
    let battery =
        battery.ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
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

fn read_pixiu(api: &HidApi, target: &Target) -> Result<Snapshot, String> {
    let interfaces = enumeration::scan(api)?.interfaces;
    let interface = candidates(&interfaces)
        .into_iter()
        .find(|interface| {
            target
                .hid()
                .is_ok_and(|original| interface.path.eq_ignore_ascii_case(&original.path))
        })
        .filter(|interface| proven(api, interface))
        .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
    let lock = channel::lock(
        &pixiu_group(interface)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?,
    );
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut device = HidDevice::open(interface)?;
    // Existing interrupt OUT transport drains queued notifications before querying.
    pixiu_read_with(target, |request, matches| {
        device.transact(request, 1700, matches)
    })
}

impl DeviceBackend for Cherry {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(|i| {
                let mut target = Target::new(BackendId::Cherry, i, 0);
                target.name = if pixiu(i) {
                    "CHERRY PIXIU75"
                } else {
                    "CHERRY MX 2.0S WL Pro"
                }
                .into();
                target.family = DeviceFamily::Keyboard;
                target
            })
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if pixiu(interface) {
            return read_pixiu(api, target);
        }
        if !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let started = Instant::now();
        let response = device.transact(&request(), 800, |r| battery(r).is_some());
        trace::record(
            interface,
            BackendId::Cherry,
            "query-battery",
            0x20,
            0x1a,
            64,
            response.as_ref().map_or(0, Vec::len),
            started,
            if response.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        let battery = response
            .as_deref()
            .and_then(battery)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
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
}
