//! AULA L9 Ultra: documented status81 query only; evidence: docs/PROTOCOLS.md.
use super::scheduled::{Scheduled, UNAVAILABLE};
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct AulaL9;
const REPORT_ID: u8 = 0x0b;
static SCHEDULES: Scheduled = Scheduled::new(control, management, proven, target);

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x38a6
        && interface.product_id == 0x28fd
        && interface.usage_page == 0xffa8
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && (19..=64).contains(&interface.input_len)
        && (3..=64).contains(&interface.output_len)
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|descriptor| {
            descriptor.only_reports(
                interface,
                0x0a,
                interface.input_len,
                REPORT_ID,
                interface.output_len,
            )
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::AulaL9, interface, 0);
    target.name = "AULA L9 Ultra".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn request(interface: &HidInterface) -> Vec<u8> {
    let mut packet = vec![0; usize::from(interface.output_len)];
    packet[..2].copy_from_slice(&[REPORT_ID, 0x81]);
    packet
}

fn battery(interface: &HidInterface, response: &[u8]) -> Option<Battery> {
    if response.len() != usize::from(interface.input_len)
        || response.len() < 19
        || response[..2] != [0x0a, 0x81]
        || response[18] > 100
    {
        return None;
    }
    Some(Battery::reading(
        Some(response[18]),
        match response[17] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
    ))
}

fn exchange_with(
    interface: &HidInterface,
    exchange: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut invalid = None;
    let response = exchange(&mut |response| {
        if battery(interface, response).is_some() {
            return true;
        }
        invalid = Some(response.to_vec());
        false
    });
    response.or(invalid)
}

fn query_with(
    interface: &HidInterface,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    exchange: impl FnOnce(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let started = now();
    let timeout = deadline
        .checked_duration_since(started)
        .ok_or(UNAVAILABLE)?
        .as_millis()
        .min(1200) as u32;
    if timeout == 0 {
        return Err(UNAVAILABLE.into());
    }
    let packet = request(interface);
    let response = exchange(&packet, timeout);
    let measured = now();
    let sample = response
        .as_deref()
        .and_then(|frame| battery(interface, frame))
        .filter(|_| measured < deadline);
    Ok(Snapshot::measured(
        target(interface),
        sample.ok_or(UNAVAILABLE)?,
        measured,
    ))
}

impl DeviceBackend for AulaL9 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        SCHEDULES.discover(api, interfaces)
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        SCHEDULES.read(api, original, |interface, deadline| {
            let mut device = HidDevice::open(interface)?;
            if !device.writable
                || device.input_len() != interface.input_len
                || device.output_len() != interface.output_len
            {
                return Err(UNAVAILABLE.into());
            }
            query_with(interface, deadline, Instant::now, |packet, timeout| {
                exchange_with(interface, |accept| device.transact(packet, timeout, accept))
            })
        })
    }
}
