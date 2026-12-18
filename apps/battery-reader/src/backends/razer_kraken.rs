//! Kraken V4: one query per round; paired publication retains battery measurement time.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

pub struct RazerKraken;
const LENGTH: u16 = 64;
const REPORT_ID: u8 = 2;
const POWER: u8 = 0x21;
const CHARGE: u8 = 0x2a;
const QUERY_INTERVAL: Duration = Duration::from_secs(60);
const ROUND_BUDGET: Duration = Duration::from_millis(1500);
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1532
        && interface.product_id == 0x056c
        && interface.usage_page == 0xff14
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    management(interface) && interface.input_len == LENGTH && interface.output_len == LENGTH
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
    let mut target = Target::new(BackendId::RazerKraken, interface, 0);
    target.name = "Razer Kraken V4".into();
    target.family = DeviceFamily::Headset;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::RazerKraken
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
    interface: &HidInterface,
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
    trace::record(
        interface,
        BackendId::RazerKraken,
        "query",
        u16::from(REPORT_ID),
        command,
        packet.len(),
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
    Ok((sample.ok_or(UNAVAILABLE)?, measured))
}

#[derive(Default)]
struct Schedule {
    pending: Option<(u8, Instant)>,
    next_attempt: Option<Instant>,
    cached: Option<Snapshot>,
}

impl Schedule {
    fn accept(
        &mut self,
        interface: &HidInterface,
        prior: Option<(u8, Instant)>,
        result: Result<(u8, Instant), String>,
    ) -> Result<Snapshot, String> {
        let (value, at) = result?;
        let Some((percent, measured)) = prior else {
            self.pending = Some((value, at));
            return Err(UNAVAILABLE.into());
        };
        if at
            .checked_duration_since(measured)
            .is_none_or(|age| age >= Duration::from_secs(120))
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(Snapshot {
            target: target(interface),
            battery: Some(Battery {
                percent: Some(percent),
                charging: match value {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                },
                estimated_percent: None,
                approximate: false,
                voltage_mv: None,
                level: None,
            }),
            battery_at: Some(measured),
            connected: true,
            battery_unavailable: false,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        })
    }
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
    query: impl FnOnce(&HidInterface, u8, Instant) -> Result<(u8, Instant), String>,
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
                        .is_some_and(|age| age < BackendId::RazerKraken.sample_lifetime())
                })
            })
            .ok_or_else(|| UNAVAILABLE.into());
    }
    // Reserve before opening the device, including failed opens and unanswered queries.
    schedule.next_attempt = Some(started + QUERY_INTERVAL);
    let prior = schedule.pending.take();
    let command = if prior.is_some() { CHARGE } else { POWER };
    let result = query(interface, command, deadline).and_then(|reading| {
        if !prove(interface) || now() >= deadline {
            return Err(UNAVAILABLE.into());
        }
        Ok(reading)
    });
    let result = schedule.accept(interface, prior, result);
    schedule.cached = result.as_ref().ok().cloned();
    result
}

impl DeviceBackend for RazerKraken {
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
            |interface, command, deadline| {
                let mut device = HidDevice::open(interface)?;
                if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH
                {
                    return Err(UNAVAILABLE.into());
                }
                query_with(
                    interface,
                    command,
                    deadline,
                    Instant::now,
                    |packet, timeout| {
                        exchange_with(command, |accept| device.transact(packet, timeout, accept))
                    },
                )
            },
        )
    }
}
