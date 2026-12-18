//! HECATE G5M Pro 35BB:D00B. Protocol evidence: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

pub struct HecateG5m;
const LENGTH: u16 = 64;
const REPORT_ID: u8 = 4;
const HEADER: [u8; 8] = [4, 0, 0, 0x1a, 0, 0, 0, 0];
const QUERY_INTERVAL: Duration = Duration::from_secs(60);
const ROUND_BUDGET: Duration = Duration::from_millis(1500);
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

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
    let mut target = Target::new(BackendId::HecateG5m, interface, 0);
    target.name = "HECATE G5M Pro".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::HecateG5m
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
    Some(Battery {
        percent: Some(response[8]),
        estimated_percent: None,
        approximate: false,
        charging: match response[9] {
            0 => Some(false),
            1 => Some(true),
            2 if response[8] == 100 => Some(false),
            _ => None,
        },
        voltage_mv: None,
        level: None,
    })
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
    trace::record(
        interface,
        BackendId::HecateG5m,
        "query-battery",
        u16::from(REPORT_ID),
        0x1a,
        usize::from(LENGTH),
        response.as_ref().map_or(0, Vec::len),
        started,
        if sample.is_some() {
            trace::Outcome::Ok
        } else if response.is_some() {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        },
    );
    Ok(Snapshot {
        target: target(interface),
        battery: Some(sample.ok_or(UNAVAILABLE)?),
        battery_at: Some(measured),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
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
                        .is_some_and(|age| age < BackendId::HecateG5m.sample_lifetime())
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

impl DeviceBackend for HecateG5m {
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
            |interface, deadline| {
                let mut device = HidDevice::open(interface)?;
                if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH
                {
                    return Err(UNAVAILABLE.into());
                }
                query_with(interface, deadline, Instant::now, |packet, timeout| {
                    exchange_with(|accept| device.transact(packet, timeout, accept))
                })
            },
        )
    }
}
