//! HECATE G5M Pro 35BB:D00B. Protocol evidence: docs/PROTOCOLS.md.
use super::scheduled::{Scheduled, UNAVAILABLE};
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct HecateG5m;
const LENGTH: u16 = 64;
const REPORT_ID: u8 = 4;
const HEADER: [u8; 8] = [4, 0, 0, 0x1a, 0, 0, 0, 0];
static SCHEDULES: Scheduled = Scheduled::new(control, management, proven, target);

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x35bb
        && interface.product_id == 0xd00b
        && interface.usage_page == 0xff1c
        && interface.usage == 0x0092
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && interface.input_len == LENGTH
        && interface.output_len == LENGTH
        && interface.feature_len == 0
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|descriptor| {
            descriptor.only_input_output_report(interface, REPORT_ID, LENGTH)
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::HecateG5m, interface, 0);
    target.name = "HECATE G5M Pro".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[..8].copy_from_slice(&HEADER);
    packet
}

fn battery(response: &[u8]) -> Option<Battery> {
    if response.len() != usize::from(LENGTH)
        || response[..8] != HEADER
        || !(1..=100).contains(&response[8])
    {
        return None;
    }
    Some(Battery::reading(
        Some(response[8]),
        match response[9] {
            0 => Some(false),
            1 => Some(true),
            2 if response[8] == 100 => Some(false),
            _ => None,
        },
    ))
}

fn exchange_with(
    exchange: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut invalid = None;
    let response = exchange(&mut |response| {
        if battery(response).is_some() {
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
    let response = exchange(&request(), timeout);
    let measured = now();
    let sample = response
        .as_deref()
        .and_then(battery)
        .filter(|_| measured < deadline);
    Ok(Snapshot::measured(
        target(interface),
        sample.ok_or(UNAVAILABLE)?,
        measured,
    ))
}

impl DeviceBackend for HecateG5m {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        SCHEDULES.discover(api, interfaces)
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        SCHEDULES.read(api, original, |interface, deadline| {
            let mut device = HidDevice::open(interface)?;
            if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH {
                return Err(UNAVAILABLE.into());
            }
            query_with(interface, deadline, Instant::now, |packet, timeout| {
                exchange_with(|accept| device.transact(packet, timeout, accept))
            })
        })
    }
}
