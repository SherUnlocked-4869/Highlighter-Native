//! MCHOSE A5 V2 Ultra Feature11 + notification13; evidence: docs/PROTOCOLS.md.
use super::feature::FeatureChannel;
use super::scheduled::{Scheduled, UNAVAILABLE};
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct MchoseA5;
const LENGTH: u16 = 21;
const REPORT_ID: u8 = 0x11;
static SCHEDULES: Scheduled = Scheduled::new(control, management, proven, target);

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x3837
        && interface.product_id == 0x100c
        && interface.usage_page == 0xff01
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && !super::mchose_readonly::first_a5_ultra(interface)
        && (3..=65).contains(&interface.input_len)
        && (LENGTH..=65).contains(&interface.feature_len)
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|descriptor| {
            descriptor.feature_byte_report(interface, REPORT_ID, LENGTH)
                && descriptor.input_report_ids(interface, interface.input_len, &[0x13])
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::MchoseA5, interface, 0);
    target.name = "MCHOSE A5 V2 Ultra".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0xff; LENGTH as usize];
    packet[0] = REPORT_ID;
    packet[1] = 0xf9;
    packet
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..2] != [REPORT_ID, 0xf9]
        || [!frame[2], !frame[3]] != [0xe4, 0x41]
        || !matches!(u16::from_le_bytes([!frame[4], !frame[5]]), 0x1101 | 0x1102)
        || !frame[11] > 100
        || !frame[12] > 2
    {
        return None;
    }
    let percent = !frame[11];
    Some(Battery::reading(
        Some(percent),
        match !frame[12] {
            0 => Some(false),
            1 => Some(true),
            2 if percent == 100 => Some(false),
            _ => None,
        },
    ))
}

trait Transport {
    fn now(&self) -> Instant;
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String>;
    fn notification(&mut self, timeout: u32) -> Option<Vec<u8>>;
    fn feature(&mut self, timeout: u32) -> Result<Vec<u8>, String>;
}

struct Channel {
    input: HidDevice,
    feature: FeatureChannel,
}
impl Channel {
    fn open(interface: &HidInterface) -> Result<Self, String> {
        let mut input = HidDevice::open_read_only(interface)?;
        if input.writable || input.input_len() != interface.input_len {
            return Err(UNAVAILABLE.into());
        }
        // Drain a bounded old queue before SET; no GET is allowed before a new notification.
        let mut quiet = false;
        for _ in 0..8 {
            if input.read_report(0).is_none() {
                quiet = true;
                break;
            }
        }
        if !quiet {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            input,
            feature: FeatureChannel::open_with_length(interface, usize::from(LENGTH))?,
        })
    }
}
impl Transport for Channel {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String> {
        self.feature.send(packet, timeout)
    }
    fn notification(&mut self, timeout: u32) -> Option<Vec<u8>> {
        self.input.read_report(timeout)
    }
    fn feature(&mut self, timeout: u32) -> Result<Vec<u8>, String> {
        self.feature.receive(REPORT_ID, timeout)
    }
}

fn remaining(deadline: Instant, now: Instant, cap: u32) -> Result<u32, String> {
    let millis = deadline
        .checked_duration_since(now)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(cap)) as u32;
    if millis == 0 {
        Err(UNAVAILABLE.into())
    } else {
        Ok(millis)
    }
}

fn query_with(
    interface: &HidInterface,
    deadline: Instant,
    io: &mut impl Transport,
) -> Result<Snapshot, String> {
    let start = io.now();
    let timeout = remaining(deadline, start, 400)?;
    io.send(&request(), timeout)?;
    let response_deadline = deadline.min(io.now() + Duration::from_millis(600));
    for _ in 0..32 {
        let timeout = remaining(response_deadline, io.now(), 100)?;
        let Some(notification) = io.notification(timeout) else {
            continue;
        };
        if notification.len() != usize::from(interface.input_len)
            || notification.len() < 3
            || notification[0] != 0x13
            || notification[2] != 0xf9
        {
            continue;
        }
        let timeout = remaining(response_deadline, io.now(), 400)?;
        let response = io.feature(timeout);
        let measured = io.now();
        let sample = response
            .as_ref()
            .ok()
            .and_then(|frame| battery(frame))
            .filter(|_| measured < response_deadline);
        return Ok(Snapshot::measured(
            target(interface),
            sample.ok_or(UNAVAILABLE)?,
            measured,
        ));
    }
    Err(UNAVAILABLE.into())
}

impl DeviceBackend for MchoseA5 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        SCHEDULES.discover(api, interfaces)
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        SCHEDULES.read(api, original, |interface, deadline| {
            query_with(interface, deadline, &mut Channel::open(interface)?)
        })
    }
}
