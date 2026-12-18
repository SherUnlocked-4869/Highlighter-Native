//! HECATE 35BB:D3FB: documented 17-byte STATUS/POWER queries only.
//! See docs/PROTOCOLS.md for recorded frames and unverified hardware boundaries.
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

pub struct HecateWireless;

const LENGTH: u16 = 17;
const REPORT_ID: u8 = 8;
const STATUS: u8 = 3;
const POWER: u8 = 4;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x35bb
        && interface.product_id == 0xd3fb
        && interface.usage_page == 0xff02
        && interface.usage == 2
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && interface.input_len == LENGTH
        && interface.output_len == LENGTH
        && interface
            .path
            .to_ascii_lowercase()
            .contains("&mi_01&col05#")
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
        && descriptor::Descriptor::open(api, interface).is_some_and(|descriptor| {
            descriptor.only_input_output_report(interface, REPORT_ID, LENGTH)
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::HecateWireless, interface, 0);
    target.name = if interface.product.trim().is_empty() {
        "HECATE Wireless Receiver".into()
    } else {
        interface.product.trim().into()
    };
    target.family = DeviceFamily::Mouse;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::HecateWireless
        && original.address == 0
        && original
            .hid()
            .is_ok_and(|interface| control(interface) && original.key == target(interface).key)
}

fn discover_with(
    interfaces: &[HidInterface],
    mut prove: impl FnMut(&HidInterface) -> bool,
) -> Vec<Target> {
    candidates(interfaces)
        .into_iter()
        .filter(|interface| prove(interface))
        .map(target)
        .collect()
}

fn checksum(frame: &[u8]) -> u8 {
    frame
        .iter()
        .fold(0x55u8, |sum, byte| sum.wrapping_sub(*byte))
}

fn request(command: u8) -> Option<[u8; LENGTH as usize]> {
    if !matches!(command, STATUS | POWER) {
        return None;
    }
    let mut packet = [0; LENGTH as usize];
    packet[0] = REPORT_ID;
    packet[1] = command;
    packet[16] = checksum(&packet[..16]);
    Some(packet)
}

fn matches_reply(packet: &[u8], response: &[u8]) -> bool {
    packet.len() == usize::from(LENGTH)
        && response.len() == usize::from(LENGTH)
        && response[0] == REPORT_ID
        && response[1] == packet[1]
        && response != packet
        && response[16] == checksum(&response[..16])
        && match response[1] {
            STATUS => response[6] <= 1,
            POWER => response[6] <= 100,
            _ => false,
        }
}

fn exchange_with(
    packet: &[u8],
    exchange: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut invalid = None;
    let response = exchange(&mut |response| {
        if matches_reply(packet, response) {
            return true;
        }
        invalid = Some(response.to_vec());
        false
    });
    response.or(invalid)
}

fn battery(response: &[u8]) -> Option<Battery> {
    if !matches_reply(&request(POWER)?, response) {
        return None;
    }
    let voltage = u16::from_be_bytes([response[8], response[9]]);
    Some(Battery {
        percent: Some(response[6]),
        estimated_percent: None,
        approximate: false,
        // The shared Pulsar layout does not establish this receiver's charging semantics.
        charging: None,
        voltage_mv: (!matches!(voltage, 0 | u16::MAX)).then_some(voltage),
        level: None,
    })
}

fn snapshot(interface: &HidInterface, sample: Option<(Battery, Instant)>) -> Snapshot {
    let connected = sample.is_some();
    let (battery, battery_at) =
        sample.map_or((None, None), |(battery, at)| (Some(battery), Some(at)));
    Snapshot {
        target: target(interface),
        battery,
        battery_at,
        connected,
        battery_unavailable: !connected,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

fn query_with(
    interface: &HidInterface,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let deadline = Instant::now() + Duration::from_millis(3200);
    let mut query = |command| -> Result<Vec<u8>, String> {
        let packet = request(command).ok_or(UNAVAILABLE)?;
        let started = Instant::now();
        let timeout = deadline
            .checked_duration_since(started)
            .ok_or(UNAVAILABLE)?
            .as_millis()
            .min(1200) as u32;
        if timeout == 0 {
            return Err(UNAVAILABLE.into());
        }
        let response = exchange(&packet, timeout);
        let valid = response
            .as_deref()
            .is_some_and(|response| matches_reply(&packet, response))
            && Instant::now() < deadline;
        trace::record(
            interface,
            BackendId::HecateWireless,
            "query",
            0,
            command,
            packet.len(),
            response.as_ref().map_or(0, Vec::len),
            started,
            if valid {
                trace::Outcome::Ok
            } else if response.is_some() {
                trace::Outcome::InvalidData
            } else {
                trace::Outcome::NoReply
            },
        );
        response.filter(|_| valid).ok_or_else(|| UNAVAILABLE.into())
    };
    if query(STATUS)?[6] == 0 {
        return Ok(snapshot(interface, None));
    }
    let power = battery(&query(POWER)?).ok_or(UNAVAILABLE)?;
    let measured = Instant::now();
    if query(STATUS)?[6] == 0 {
        return Ok(snapshot(interface, None));
    }
    Ok(snapshot(interface, Some((power, measured))))
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    mut prove: impl FnMut(&HidInterface) -> bool,
    query: impl FnOnce(&HidInterface) -> Result<Snapshot, String>,
) -> Result<Snapshot, String> {
    if !valid_target(original) {
        return Err(UNAVAILABLE.into());
    }
    let interface = candidates(interfaces)
        .into_iter()
        .find(|interface| {
            interface
                .path
                .eq_ignore_ascii_case(&original.hid().unwrap().path)
        })
        .ok_or(UNAVAILABLE)?;
    let lock = channel::lock(&channel::collection_group(interface));
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let snapshot = query(interface)?;
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    Ok(snapshot)
}

impl DeviceBackend for HecateWireless {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        read_with(
            original,
            &interfaces,
            |interface| proven(api, interface),
            |interface| {
                let mut device = HidDevice::open(interface)?;
                if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH
                {
                    return Err(UNAVAILABLE.into());
                }
                query_with(interface, |packet, timeout| {
                    exchange_with(packet, |accept| device.transact(packet, timeout, accept))
                })
            },
        )
    }
}
