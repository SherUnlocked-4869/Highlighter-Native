use super::feature::FeatureChannel;
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

pub struct InphicIn9;

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(120);
const LENGTH: u16 = 33;
const REPORT_ID: u8 = 0x0c;
const ROUND_BUDGET: Duration = Duration::from_millis(3200);
const IO_TIMEOUT_MS: u32 = 400;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x248a
        && interface.product_id == 0x5b2f
        && interface.usage_page == 0xff00
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    if !management(interface)
        || interface.input_len != 0
        || interface.output_len != 0
        || interface.feature_len != LENGTH
    {
        return false;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    parts.len() == 4
        && parts[0] == r"\\?\hid"
        && parts[1] == "vid_248a&pid_5b2f&mi_01&col04"
        && !parts[2].is_empty()
        && !parts[2].contains(['\\', '/', '\0'])
        && parts[3] == "{4d1e55b2-f16f-11cf-88cb-001111000030}"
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
                            && other.feature_len > 0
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
            descriptor.feature_reports(interface, LENGTH, &[REPORT_ID], &[REPORT_ID])
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::InphicIn9, interface, 0);
    target.name = "Inphic IN9".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::InphicIn9
        && original.address == 0
        && original
            .hid()
            .is_ok_and(|interface| control(interface) && original.key == target(interface).key)
}

#[derive(Default)]
struct Schedule {
    sequence: u8,
    failures: u8,
    next_attempt: Option<Instant>,
    cached: Option<Snapshot>,
}

impl Schedule {
    fn next_sequence(&mut self) -> u8 {
        self.sequence = if self.sequence == u8::MAX {
            1
        } else {
            self.sequence + 1
        };
        self.sequence
    }

    fn begin(&mut self, now: Instant) -> bool {
        if self.next_attempt.is_some_and(|next| now < next) {
            return false;
        }
        self.next_attempt = Some(now + Duration::from_secs(10));
        true
    }

    fn finish(&mut self, success: bool, now: Instant) {
        if success {
            self.failures = 0;
            return;
        }
        self.cached = None;
        self.failures = self.failures.saturating_add(1);
        let seconds = (10u64 << self.failures.saturating_sub(1).min(3)).min(60);
        self.next_attempt = Some(now + Duration::from_secs(seconds));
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
        self.0.retain(|path, (serial, _)| {
            interfaces.iter().any(|interface| {
                control(interface)
                    && interface.path.eq_ignore_ascii_case(path)
                    && &interface.serial == serial
            })
        });
    }
}

fn schedules() -> &'static Mutex<Schedules> {
    static SCHEDULES: OnceLock<Mutex<Schedules>> = OnceLock::new();
    SCHEDULES.get_or_init(Default::default)
}

fn request(sequence: u8) -> Option<[u8; LENGTH as usize]> {
    if sequence == 0 {
        return None;
    }
    let mut packet = [0; LENGTH as usize];
    packet[..5].copy_from_slice(&[REPORT_ID, 1, 0x20, 0, sequence]);
    Some(packet)
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..4] != [REPORT_ID, 1, 0x20, 0]
        || &frame[8..13] != b"M9094"
    {
        return None;
    }
    let (percent, charging) = match (frame[19], frame[21]) {
        (1, _) => (None, Some(true)),
        (0, 1) if (1..=100).contains(&frame[18]) => (Some(frame[18]), Some(false)),
        (0, 1) => return None,
        _ => (None, None),
    };
    Some(Battery {
        percent,
        charging,
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

trait Transport {
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String>;
    fn receive(&mut self, timeout: u32) -> Result<Vec<u8>, String>;
    fn now(&self) -> Instant;
    fn wait(&mut self, duration: Duration);
}

impl Transport for FeatureChannel {
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String> {
        FeatureChannel::send(self, packet, timeout)
    }
    fn receive(&mut self, timeout: u32) -> Result<Vec<u8>, String> {
        self.receive_raw(REPORT_ID, timeout)
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

fn remaining(deadline: Instant, now: Instant) -> Result<u32, String> {
    let millis = deadline
        .checked_duration_since(now)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(IO_TIMEOUT_MS)) as u32;
    if millis == 0 {
        Err(UNAVAILABLE.into())
    } else {
        Ok(millis)
    }
}

fn settle(transport: &mut impl Transport, deadline: Instant, millis: u64) -> Result<(), String> {
    let duration = Duration::from_millis(millis);
    if transport
        .now()
        .checked_add(duration)
        .is_none_or(|end| end >= deadline)
    {
        return Err(UNAVAILABLE.into());
    }
    transport.wait(duration);
    remaining(deadline, transport.now()).map(|_| ())
}

fn read_sample(
    interface: &HidInterface,
    transport: &mut impl Transport,
    deadline: Instant,
) -> Result<Option<Snapshot>, String> {
    let started = transport.now();
    let response = transport.receive(remaining(deadline, started)?);
    let measured = transport.now();
    let sample = response
        .as_ref()
        .ok()
        .and_then(|frame| battery(frame))
        .filter(|_| measured < deadline);
    trace::record(
        interface,
        BackendId::InphicIn9,
        "query-battery",
        u16::from(REPORT_ID),
        1,
        usize::from(LENGTH),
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
    remaining(deadline, measured)?;
    Ok(sample.map(|battery| Snapshot {
        target: target(interface),
        battery_unavailable: battery.percent.is_none() && battery.charging.is_none(),
        battery: Some(battery),
        battery_at: Some(measured),
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }))
}

fn query_with(
    interface: &HidInterface,
    schedule: &mut Schedule,
    transport: &mut impl Transport,
    deadline: Instant,
) -> Result<Snapshot, String> {
    for attempt in 0..2 {
        if attempt > 0 {
            settle(transport, deadline, 500)?;
        }
        let timeout = remaining(deadline, transport.now())?;
        let packet = request(schedule.next_sequence()).ok_or(UNAVAILABLE)?;
        let started = transport.now();
        let sent = transport.send(&packet, timeout);
        trace::record(
            interface,
            BackendId::InphicIn9,
            "refresh-battery",
            u16::from(REPORT_ID),
            1,
            packet.len(),
            0,
            started,
            if sent.is_ok() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        sent?;
        settle(transport, deadline, 30)?;
        if let Some(sample) = read_sample(interface, transport, deadline)? {
            return Ok(sample);
        }
    }
    for delay in [80, 160] {
        settle(transport, deadline, delay)?;
        if let Some(sample) = read_sample(interface, transport, deadline)? {
            return Ok(sample);
        }
    }
    Err(UNAVAILABLE.into())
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

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut prove: impl FnMut(&HidInterface) -> bool,
    query: impl FnOnce(&HidInterface, &mut Schedule, Instant) -> Result<Snapshot, String>,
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
    remaining(deadline, now())?;
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    remaining(deadline, now())?;
    let schedule = schedules()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .for_interface(interface);
    let mut schedule = match schedule.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if !schedule.begin(now()) {
        return schedule.cached.clone().ok_or_else(|| UNAVAILABLE.into());
    }
    let result = query(interface, &mut schedule, deadline).and_then(|snapshot| {
        remaining(deadline, now())?;
        if !prove(interface) {
            return Err(UNAVAILABLE.into());
        }
        remaining(deadline, now())?;
        Ok(snapshot)
    });
    schedule.cached = result.as_ref().ok().cloned();
    schedule.finish(result.is_ok(), now());
    result
}

impl DeviceBackend for InphicIn9 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        schedules()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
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
            |interface, schedule, deadline| {
                let mut transport = FeatureChannel::open(interface)?;
                query_with(interface, schedule, &mut transport, deadline)
            },
        )
    }
}
