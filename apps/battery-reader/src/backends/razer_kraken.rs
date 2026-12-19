//! Kraken V4: one query per round; paired publication retains battery measurement time.
use super::scheduled::{Scheduled, UNAVAILABLE};
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct RazerKraken;
const LENGTH: u16 = 64;
const REPORT_ID: u8 = 2;
const POWER: u8 = 0x21;
const CHARGE: u8 = 0x2a;
type Pending = Option<(u8, Instant)>;
static SCHEDULES: Scheduled<Pending> = Scheduled::new(control, management, proven, target);

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1532
        && interface.product_id == 0x056c
        && interface.usage_page == 0xff14
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    management(interface) && interface.input_len == LENGTH && interface.output_len == LENGTH
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|descriptor| {
            descriptor.only_input_output_report(interface, REPORT_ID, LENGTH)
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::RazerKraken, interface, 0);
    target.name = "Razer Kraken V4".into();
    target.family = DeviceFamily::Headset;
    target
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |value, byte| value ^ byte)
}

fn request(command: u8) -> Option<[u8; 64]> {
    if !matches!(command, POWER | CHARGE) {
        return None;
    }
    let mut packet = [0; 64];
    packet[0] = REPORT_ID;
    packet[2] = 0x60;
    packet[6] = 4;
    packet[9] = 0x80;
    packet[10] = command;
    packet[62] = checksum(&packet[..62]);
    Some(packet)
}

fn reply(command: u8, frame: &[u8]) -> Option<u8> {
    if !matches!(command, POWER | CHARGE)
        || frame.len() != 64
        || frame[..3] != [2, 2, 0x60]
        || frame[10..13] != [command, 1, 1]
        || frame[62] != checksum(&frame[1..62])
        || frame[63] != 0
        || command == POWER && frame[13] > 100
    {
        return None;
    }
    Some(frame[13])
}

fn exchange_with(
    command: u8,
    exchange: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut invalid = None;
    let response = exchange(&mut |response| {
        if reply(command, response).is_some() {
            return true;
        }
        invalid = Some(response.to_vec());
        false
    });
    response.or(invalid)
}

fn query_with(
    command: u8,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    exchange: impl FnOnce(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<(u8, Instant), String> {
    let started = now();
    let timeout = deadline
        .checked_duration_since(started)
        .ok_or(UNAVAILABLE)?
        .as_millis()
        .min(1200) as u32;
    if timeout == 0 {
        return Err(UNAVAILABLE.into());
    }
    let packet = request(command).ok_or(UNAVAILABLE)?;
    let response = exchange(&packet, timeout);
    let measured = now();
    let sample = response
        .as_deref()
        .and_then(|frame| reply(command, frame))
        .filter(|_| measured < deadline);
    Ok((sample.ok_or(UNAVAILABLE)?, measured))
}

fn accept(
    pending: &mut Pending,
    interface: &HidInterface,
    prior: Pending,
    (value, at): (u8, Instant),
) -> Result<Snapshot, String> {
    let Some((percent, measured)) = prior else {
        *pending = Some((value, at));
        return Err(UNAVAILABLE.into());
    };
    if at
        .checked_duration_since(measured)
        .is_none_or(|age| age >= Duration::from_secs(120))
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(Snapshot::measured(
        target(interface),
        Battery::reading(
            Some(percent),
            match value {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
        ),
        measured,
    ))
}

impl DeviceBackend for RazerKraken {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        SCHEDULES.discover(api, interfaces)
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        SCHEDULES.read_with(
            api,
            original,
            |interface, deadline, prior| {
                let command = if prior.is_some() { CHARGE } else { POWER };
                let mut device = HidDevice::open(interface)?;
                if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH
                {
                    return Err(UNAVAILABLE.into());
                }
                query_with(command, deadline, Instant::now, |packet, timeout| {
                    exchange_with(command, |accept| device.transact(packet, timeout, accept))
                })
            },
            accept,
        )
    }
}
