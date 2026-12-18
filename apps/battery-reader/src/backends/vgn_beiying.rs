//! Read-only BY battery query for exact VGN / VXE 2.4G keyboard receivers.
//!
//! These identities share a 20-byte report transport. The exact VID/PID pairs,
//! `FF02:0002` collection, report `0x13`, request checksum and reply checksum
//! are all required. `3554:FA09` belongs exclusively to the unified MCHOSE
//! keyboard backend and is never claimed here.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct VgnBeiying;

const QUERY_TIMEOUT_MS: u32 = 2_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Model {
    name: &'static str,
    charging_known: bool,
}

fn model(interface: &HidInterface) -> Option<Model> {
    if interface.usage_page != 0xff02
        || interface.usage != 2
        || interface.input_len != 20
        || interface.output_len != 20
    {
        return None;
    }
    match (interface.vendor_id, interface.product_id) {
        (0x258a, 0x024f) => Some(Model {
            name: "VGN V98 Pro V3",
            charging_known: true,
        }),
        (0x258a, 0x027f) => Some(Model {
            name: "VGN V98 Pro V3",
            charging_known: false,
        }),
        (0x258a, 0x027b) => Some(Model {
            name: "VGN V87 V2",
            charging_known: false,
        }),
        (0x258a, 0x0233) => Some(Model {
            name: "EWEADN X98 (1K) Touch",
            charging_known: false,
        }),
        (0x391d, 0x2a01) => Some(Model {
            name: "VGN N75 V2",
            charging_known: false,
        }),
        (0x391d, 0x2a02) => Some(Model {
            name: "VGN V108",
            charging_known: false,
        }),
        _ => None,
    }
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            model(interface).is_some()
                && interfaces
                    .iter()
                    .filter(|other| {
                        other.vendor_id == interface.vendor_id
                            && other.product_id == interface.product_id
                            && model(other).is_some()
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    model(interface).is_some()
        && descriptor::Descriptor::open(api, interface)
            .is_some_and(|caps| caps.only_input_output_report(interface, 0x13, 20))
}

fn checksum(frame: &[u8]) -> u8 {
    frame.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn request() -> [u8; 20] {
    let mut frame = [0; 20];
    frame[..3].copy_from_slice(&[0x13, 0x4a, 1]);
    frame[19] = checksum(&frame[..19]);
    frame
}

fn identity_request() -> [u8; 20] {
    let mut frame = [0; 20];
    frame[..3].copy_from_slice(&[0x13, 5, 1]);
    frame[19] = checksum(&frame[..19]);
    frame
}

fn battery(reply: &[u8], selected: Model) -> Option<Battery> {
    if reply.len() != 20
        || reply[..4] != [0x13, 0x4a, 1, 0]
        || reply == request()
        || reply == identity_request()
        || reply[19] != checksum(&reply[..19])
        || reply[5] > 100
    {
        return None;
    }
    Some(Battery {
        percent: Some(reply[5]),
        estimated_percent: None,
        charging: selected.charging_known.then_some(reply[6] & 0x10 != 0),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn target(interface: &HidInterface) -> Option<Target> {
    let selected = model(interface)?;
    let mut target = Target::new(BackendId::VgnBeiying, interface, 0);
    target.name = selected.name.into();
    target.family = DeviceFamily::Keyboard;
    Some(target)
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    let selected = model(target.hid()?).ok_or_else(fail)?;
    let reply = exchange(&request(), QUERY_TIMEOUT_MS).ok_or_else(fail)?;
    let battery = battery(&reply, selected).ok_or_else(fail)?;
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

impl DeviceBackend for VgnBeiying {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| proven(api, interface))
            .filter_map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::VgnBeiying || !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |request, timeout| {
            let started = Instant::now();
            let selected = model(interface)?;
            let response =
                device.transact(request, timeout, |reply| battery(reply, selected).is_some());
            trace::record(
                interface,
                BackendId::VgnBeiying,
                "query-battery",
                0x13,
                0x4a,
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
