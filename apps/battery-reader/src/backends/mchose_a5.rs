//! MCHOSE A5 V2 Ultra Feature11 + notification13; evidence: docs/PROTOCOLS.md.
use super::feature::FeatureChannel;
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

pub struct MchoseA5;
const LENGTH: u16 = 21;
const REPORT_ID: u8 = 0x11;
const QUERY_INTERVAL: Duration = Duration::from_secs(60);
const ROUND_BUDGET: Duration = Duration::from_millis(1500);
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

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

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::MchoseA5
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
    Some(Battery {
        percent: Some(percent),
        estimated_percent: None,
        approximate: false,
        charging: match !frame[12] {
            0 => Some(false),
            1 => Some(true),
            2 if percent == 100 => Some(false),
            _ => None,
        },
        voltage_mv: None,
        level: None,
    })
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
    let sent = io.send(&request(), timeout);
    trace::record(
        interface,
        BackendId::MchoseA5,
        "query-battery",
        u16::from(REPORT_ID),
        6,
        usize::from(LENGTH),
        0,
        start,
        if sent.is_ok() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::NoReply
        },
    );
    sent?;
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
        let started = io.now();
        let response = io.feature(timeout);
        let measured = io.now();
        let sample = response
            .as_ref()
            .ok()
            .and_then(|frame| battery(frame))
            .filter(|_| measured < response_deadline);
        trace::record(
            interface,
            BackendId::MchoseA5,
            "read-battery",
            u16::from(REPORT_ID),
            6,
            0,
            response.as_ref().map_or(0, Vec::len),
            started,
            if sample.is_some() {
                trace::Outcome::Ok
            } else if response.is_ok() {
                trace::Outcome::InvalidData
            } else {
                trace::Outcome::NoReply
            },
        );
        return Ok(Snapshot {
            target: target(interface),
            battery: Some(sample.ok_or(UNAVAILABLE)?),
            battery_at: Some(measured),
            connected: true,
            battery_unavailable: false,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        });
    }
    Err(UNAVAILABLE.into())
}

#[derive(Default)]
struct Schedule {
    next_attempt: Option<Instant>,
    cached: Option<Snapshot>,
}

#[derive(Default)]
struct Schedules(BTreeMap<String, (String, Arc<Mutex<Schedule>>)>);

impl Schedules {
    fn for_interface(&mut self, interface: &HidInterface) -> Arc<Mutex<Schedule>> {
        let entry = self
            .0
            .entry(interface.path.to_ascii_lowercase())
            .or_insert_with(|| (interface.serial.clone(), Default::default()));
        if entry.0 != interface.serial {
            *entry = (interface.serial.clone(), Default::default());
        }
        entry.1.clone()
    }

    fn retain_present(&mut self, interfaces: &[HidInterface]) {
        let present = candidates(interfaces);
        self.0.retain(|path, (serial, _)| {
            present.iter().any(|interface| {
                interface.path.eq_ignore_ascii_case(path) && interface.serial == *serial
            })
        });
    }
}

fn schedules() -> &'static Mutex<Schedules> {
    static SCHEDULES: OnceLock<Mutex<Schedules>> = OnceLock::new();
    SCHEDULES.get_or_init(Default::default)
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut prove: impl FnMut(&HidInterface) -> bool,
    query: impl FnOnce(&HidInterface, Instant) -> Result<Snapshot, String>,
) -> Result<Snapshot, String> {
    if !valid_target(original) {
        return Err(UNAVAILABLE.into());
    }
    let original_interface = original.hid()?;
    let interface = candidates(interfaces)
        .into_iter()
        .find(|interface| {
            interface
                .path
                .eq_ignore_ascii_case(&original_interface.path)
                && interface.serial == original_interface.serial
        })
        .ok_or(UNAVAILABLE)?;
    let lock = channel::lock(&channel::collection_group(interface));
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if now() >= deadline || !prove(interface) || now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    let schedule = schedules()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .for_interface(interface);
    let mut schedule = match schedule.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    let started = now();
    if schedule.next_attempt.is_some_and(|next| started < next) {
        return schedule
            .cached
            .clone()
            .filter(|snapshot| {
                snapshot.battery_at.is_some_and(|at| {
                    started
                        .checked_duration_since(at)
                        .is_some_and(|age| age < BackendId::MchoseA5.sample_lifetime())
                })
            })
            .ok_or_else(|| UNAVAILABLE.into());
    }
    // Reserve before opening the device, including failed opens and unanswered queries.
    schedule.next_attempt = Some(started + QUERY_INTERVAL);
    let result = query(interface, deadline).and_then(|snapshot| {
        if !prove(interface) || now() >= deadline {
            return Err(UNAVAILABLE.into());
        }
        Ok(snapshot)
    });
    schedule.cached = result.as_ref().ok().cloned();
    result
}

impl DeviceBackend for MchoseA5 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        schedules()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain_present(interfaces);
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        let deadline = Instant::now() + ROUND_BUDGET;
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        read_with(
            original,
            &interfaces,
            deadline,
            Instant::now,
            |interface| proven(api, interface),
            |interface, deadline| query_with(interface, deadline, &mut Channel::open(interface)?),
        )
    }
}
