//! Read-only Flydigi APEX5 and Vader 5 Pro GET_INFO battery queries.
//!
//! Only the exact controller collection and Report IDs are queried. The backend
//! has no IMU, rumble, trigger, lighting, mode or configuration operations.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Flydigi;

const READ_TIMEOUT_MS: u32 = 1_000;
const VADER_5_PRO: &str = "Flydigi Vader 5 Pro";

/// Only suppress a redundant, empty display row. Never merge slot-based
/// history or settings with HID identities: Windows can reassign the slot.
pub(crate) fn redundant_slot<'a>(
    snapshots: impl IntoIterator<Item = &'a Snapshot>,
    now: Instant,
) -> Option<&'a str> {
    let mut slot = None;
    let mut controller = None;
    for s in snapshots.into_iter().filter(|s| s.connected) {
        match &s.target.endpoint {
            Endpoint::XInput {
                usb_id: Some((0x37d7, 0x2401)),
                ..
            } if s.target.backend == BackendId::XInput => {
                if slot.is_some() || s.battery.is_some() || !s.battery_unavailable {
                    return None;
                }
                slot = Some(s.target.key.as_str());
            }
            Endpoint::Hid(i)
                if s.target.backend == BackendId::Flydigi
                    && (i.vendor_id, i.product_id) == (0x37d7, 0x2401) =>
            {
                if controller.is_some() {
                    return None;
                }
                controller = Some(s);
            }
            _ => {}
        }
    }
    let sample = controller?;
    if !sample.target.verified_identity
        || sample.battery.as_ref()?.display_percent().is_none()
        || now.saturating_duration_since(sample.battery_at?) >= sample.target.sample_lifetime()
    {
        return None;
    }
    slot
}

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x37d7
        && matches!(interface.product_id, 0x2501 | 0x2401)
        && interface.usage_page == 0xffa0
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    if !management(interface) {
        return false;
    }
    match interface.product_id {
        0x2501 => interface.input_len == 32 && interface.output_len == 32,
        0x2401 => {
            interface.product == VADER_5_PRO
                && (
                    interface.input_len,
                    interface.output_len,
                    interface.feature_len,
                ) == (33, 33, 0)
                && crate::hid::path_ids(&interface.path) == (Some(0x37d7), Some(0x2401))
                && interface
                    .path
                    .to_ascii_lowercase()
                    .split('#')
                    .nth(1)
                    .is_some_and(|hardware| {
                        let mut fields =
                            hardware.split('&').filter(|field| field.starts_with("mi_"));
                        fields.next() == Some("mi_02") && fields.next().is_none()
                    })
        }
        _ => false,
    }
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|caps| {
            if interface.product_id == 0x2401 {
                caps.single_input_output_byte_report_ids(interface, 33, 33) == Some((0, 0))
            } else {
                caps.only_reports(interface, 4, 32, 3, 32)
            }
        })
}

fn request(interface: &HidInterface) -> Vec<u8> {
    let mut frame = vec![0; usize::from(interface.output_len)];
    let id = if interface.product_id == 0x2401 { 0 } else { 3 };
    frame[..6].copy_from_slice(&[id, 0x5a, 0xa5, 1, 2, 3]);
    frame
}

fn battery(interface: &HidInterface, reply: &[u8]) -> Option<Battery> {
    match interface.product_id {
        0x2401 => vader_battery(reply),
        0x2501 => apex_battery(reply),
        _ => None,
    }
}

fn vader_battery(reply: &[u8]) -> Option<Battery> {
    // Windows includes the unnumbered report's zero slot. The GPA6 response
    // has one packet (index 0), device 0x82 and observed connection mode 1.
    if reply.len() != 33
        || reply[..8] != [0, 0x5a, 0xa5, 1, 1, 0, 0x82, 1]
        || reply[3..32].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != reply[32]
    {
        return None;
    }
    let tier = reply[12] & 0x0f;
    let charging = reply[12] >> 4;
    if tier > 10 || charging > 1 {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(tier * 10),
        charging: Some(charging == 1),
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn apex_battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 32
        || reply[..7] != [4, 0x5a, 0xa5, 1, 1, 0, 0x80]
        || !matches!(reply[7], 1 | 2)
    {
        return None;
    }
    let tier = reply[12] & 0x0f;
    let charging = reply[12] >> 4;
    if charging > 1 {
        return None;
    }
    if charging == 1 {
        // The vendor uses charging as a sentinel; it is not a sixth tier and
        // must not become a fabricated 120% or zero reading.
        return Some(Battery {
            percent: None,
            estimated_percent: None,
            charging: Some(true),
            voltage_mv: None,
            approximate: true,
            level: None,
        });
    }
    if tier > 5 {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(tier * 20),
        charging: Some(false),
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Flydigi, interface, 0);
    target.name = if interface.product_id == 0x2401 {
        VADER_5_PRO
    } else {
        "Flydigi APEX5"
    }
    .into();
    target.family = DeviceFamily::Gamepad;
    target.verified_identity = interface.product_id == 0x2501;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if target.backend != BackendId::Flydigi || target.address != 0 || !control(interface) {
        return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
    }
    let reply = exchange(&request(interface), READ_TIMEOUT_MS).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let battery = battery(interface, &reply).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let mut confirmed = target.clone();
    confirmed.verified_identity = true;
    Ok(Snapshot {
        target: confirmed,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Flydigi {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| proven(api, interface))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::Flydigi || target.address != 0 || !control(interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let scan = enumeration::scan(api)?;
        let interface = candidates(&scan.interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&interface.path)
                    && current.product_id == interface.product_id
                    && current.product == interface.product
                    && current.serial == interface.serial
                    && proven(api, current)
            })
            .ok_or_else(|| {
                crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
            })?;
        let mut device = HidDevice::open(interface)?;
        read_with(target, |request, timeout| {
            let started = Instant::now();
            // transact keeps the Windows ID slot for both protocols.
            let response = device.transact(request, timeout, |reply| {
                battery(interface, reply).is_some()
            });
            trace::record(
                interface,
                BackendId::Flydigi,
                "query-battery",
                if interface.product_id == 0x2401 { 0 } else { 4 },
                request[0],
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
