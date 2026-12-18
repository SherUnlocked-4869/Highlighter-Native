//! DELUX M900 Pro passive report 03; evidence: VigilWatt c97adc389b60b0e945a62cddacbaaace39887723.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

pub struct Delux;

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(90);
const LENGTH: u16 = 5;
const REPORT_ID: u8 = 3;
const TIMEOUT_MS: u32 = 5_000;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1d57
        && interface.product_id == 0xfa65
        && interface.usage_page == 0x000a
        && interface.usage == 0
}

fn receiver_group(interface: &HidInterface) -> Option<String> {
    if !management(interface) {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[2].contains(['\\', '/'])
        || parts[2].split('&').any(str::is_empty)
        || parts[3] != "{4d1e55b2-f16f-11cf-88cb-001111000030}"
        || path.contains('\0')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    if !(2..=4).contains(&fields.len()) || fields[..2] != ["vid_1d57", "pid_fa65"] {
        return None;
    }
    let hex_pair =
        |value: &str| value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    let mut next = 2;
    if let Some(number) = fields.get(next).and_then(|field| field.strip_prefix("mi_")) {
        if !hex_pair(number) {
            return None;
        }
        next += 1;
    }
    if next == fields.len() {
        return Some(path);
    }
    let collection = fields[next].strip_prefix("col")?;
    if next + 1 != fields.len() || !hex_pair(collection) || collection == "00" {
        return None;
    }
    let (instance, suffix) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 2
        || suffix.len() != 4
        || !suffix.starts_with("00")
        || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "{}#{}#{instance}#{}",
        parts[0],
        fields[..next].join("&"),
        parts[3]
    ))
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && interface.input_len == LENGTH
        && interface.output_len == 0
        && interface.feature_len == 0
        && receiver_group(interface).is_some()
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other) && receiver_group(other) == receiver_group(interface)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn descriptor_gate(interface: &HidInterface, proof: impl FnOnce(u16, &[u8]) -> bool) -> bool {
    control(interface) && proof(LENGTH, &[REPORT_ID])
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    descriptor_gate(interface, |length, ids| {
        descriptor::Descriptor::open(api, interface)
            .is_some_and(|descriptor| descriptor.input_report_ids(interface, length, ids))
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Delux, interface, 0);
    target.name = "DELUX M900 Pro".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::Delux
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Discharging(u8),
    Charging,
    UnconfirmedFull,
}

fn status(frame: &[u8]) -> Option<Status> {
    if frame.len() != usize::from(LENGTH) || frame[..3] != [REPORT_ID, 0x30, 0x40] || frame[4] > 100
    {
        return None;
    }
    match frame[3] {
        1 => Some(Status::Discharging(frame[4])),
        3 => Some(Status::Charging),
        2 => Some(Status::UnconfirmedFull),
        _ => None,
    }
}

#[derive(Clone, Default)]
struct ChargeFilter {
    uncertain: bool,
    settle_until: Option<Instant>,
    last_seen: Option<Instant>,
}

impl ChargeFilter {
    fn apply(&mut self, status: Status, now: Instant) -> Battery {
        // A long gap may conceal an entire dock cycle. Require a new settling window.
        if self
            .last_seen
            .is_none_or(|last| now.saturating_duration_since(last) >= SAMPLE_LIFETIME)
        {
            self.settle_until = Some(now + Duration::from_secs(8));
        }
        self.last_seen = Some(now);
        let (percent, charging) = match status {
            Status::Charging => {
                self.uncertain = true;
                (None, Some(true))
            }
            Status::UnconfirmedFull => {
                self.uncertain = true;
                (None, None)
            }
            Status::Discharging(value) => {
                if self.uncertain {
                    self.uncertain = false;
                    self.settle_until = Some(now + Duration::from_secs(8));
                }
                let settled = self.settle_until.is_none_or(|until| now >= until);
                (settled.then_some(value), Some(false))
            }
        };
        Battery {
            percent,
            charging,
            estimated_percent: None,
            approximate: false,
            voltage_mv: None,
            level: None,
        }
    }
}

#[derive(Default)]
struct Filters(BTreeMap<String, (String, ChargeFilter)>);

impl Filters {
    fn for_interface(&mut self, interface: &HidInterface) -> &mut ChargeFilter {
        let entry = self
            .0
            .entry(interface.path.to_ascii_lowercase())
            .or_insert_with(|| (interface.serial.clone(), Default::default()));
        if entry.0 != interface.serial {
            *entry = (interface.serial.clone(), Default::default());
        }
        &mut entry.1
    }
    fn retain_present(&mut self, interfaces: &[HidInterface]) {
        self.0.retain(|path, (serial, _)| {
            candidates(interfaces).iter().any(|interface| {
                interface.path.eq_ignore_ascii_case(path) && &interface.serial == serial
            })
        });
    }
}

fn filters() -> &'static Mutex<Filters> {
    static FILTERS: OnceLock<Mutex<Filters>> = OnceLock::new();
    FILTERS.get_or_init(Default::default)
}

fn receive_with(
    mut remaining: impl FnMut() -> Option<Duration>,
    mut read: impl FnMut(u32) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut last_invalid = None;
    for _ in 0..MAX_FRAMES {
        let Some(left) = remaining().filter(|left| !left.is_zero()) else {
            break;
        };
        let timeout = left.as_millis().min(u128::from(TIMEOUT_MS)).max(1) as u32;
        let Some(frame) = read(timeout) else {
            break;
        };
        if remaining().is_none_or(|left| left.is_zero()) {
            return None;
        }
        if status(&frame).is_some() {
            return Some(frame);
        }
        last_invalid = Some(frame);
    }
    last_invalid
}

struct Channel {
    device: HidDevice,
}
impl Channel {
    fn open(interface: &HidInterface) -> Result<Self, String> {
        let device = HidDevice::open_read_only(interface)?;
        if device.input_len() != LENGTH || device.writable {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self { device })
    }
    fn receive(&mut self) -> Option<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_millis(u64::from(TIMEOUT_MS));
        receive_with(
            || deadline.checked_duration_since(Instant::now()),
            |timeout| self.device.read_report(timeout),
        )
    }
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    filter: &mut ChargeFilter,
    mut prove: impl FnMut(&HidInterface) -> bool,
    receive: impl FnOnce(&HidInterface) -> Result<Option<Vec<u8>>, String>,
    mut now: impl FnMut() -> Instant,
) -> Result<Snapshot, String> {
    if !valid_target(original) {
        return Err(UNAVAILABLE.into());
    }
    let original_interface = original.hid()?;
    let interface = candidates(interfaces)
        .into_iter()
        .find(|candidate| {
            candidate
                .path
                .eq_ignore_ascii_case(&original_interface.path)
                && candidate.serial == original_interface.serial
        })
        .ok_or(UNAVAILABLE)?;
    let lock = channel::lock(&receiver_group(interface).ok_or(UNAVAILABLE)?);
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let started = now();
    let response = receive(interface);
    let received = now();
    let frame = response.as_ref().ok().and_then(|frame| frame.as_deref());
    let sample = frame.and_then(status);
    trace::record_sample(
        interface,
        BackendId::Delux,
        "passive-battery",
        u16::from(REPORT_ID),
        0,
        0,
        frame.map_or(0, <[u8]>::len),
        started,
        match (frame, sample) {
            (_, Some(_)) => trace::Outcome::Ok,
            (Some(_), None) => trace::Outcome::InvalidData,
            (None, None) => trace::Outcome::NoReply,
        },
        sample.map(|_| received),
    );
    let _ = response?;
    let sample = sample.ok_or(UNAVAILABLE)?;
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let battery = filter.apply(sample, received);
    Ok(Snapshot {
        target: target(interface),
        battery_at: Some(received),
        connected: true,
        battery_unavailable: battery.percent.is_none() && battery.charging.is_none(),
        battery: Some(battery),
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Delux {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        filters()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain_present(interfaces);
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }
    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        let mut states = filters().lock().unwrap_or_else(|error| error.into_inner());
        states.retain_present(&interfaces);
        let filter = states.for_interface(original.hid()?);
        let result = read_with(
            original,
            &interfaces,
            filter,
            |interface| proven(api, interface),
            |interface| Ok(Channel::open(interface)?.receive()),
            Instant::now,
        );
        // Never reuse a dock transition across a failed read or replaced interface.
        if result.is_err() {
            *filter = ChargeFilter::default();
        }
        result
    }
}
