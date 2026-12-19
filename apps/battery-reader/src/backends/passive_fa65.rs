//! DELUX M900 Pro and INPHIC ZHEN passive report 03; evidence: VigilWatt c97adc389b60b0e945a62cddacbaaace39887723.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Mutex, TryLockError},
    time::{Duration, Instant},
};

pub(super) enum Receiver {
    Delux,
    Inphic,
}

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(90);
const LENGTH: u16 = 5;
const REPORT_ID: u8 = 3;
const TIMEOUT_MS: u32 = 5_000;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn receiver_group(interface: &HidInterface) -> Option<String> {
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
        Battery::reading(percent, charging)
    }
}

/// 依据英菲克网页驱动公开表（BrimDeck `ab230702`）映射 `1D57:FA65 / FF00:0001` 推送帧的型号字节。
fn model_name(code: u8) -> Option<&'static str> {
    match code {
        0x71 => Some("INPHIC IN10 Pro"),
        0x76 | 0x79 => Some("INPHIC ZHEN"),
        0x77 => Some("INPHIC IN9 PRO V2"),
        0x78 => Some("INPHIC IN10"),
        0x90 => Some("INPHIC IN9 Ultra"),
        _ => None,
    }
}

fn parse_frame(frame: &[u8]) -> Option<(&'static str, Battery)> {
    if frame.len() != usize::from(LENGTH)
        || frame[0] != REPORT_ID
        || !matches!(frame[2], 0x40 | 0x41)
        || frame[4] > 100
    {
        return None;
    }
    let name = model_name(frame[1])?;
    Some((
        name,
        Battery::reading(
            Some(frame[4]),
            match frame[3] {
                1 => Some(false),
                3 => Some(true),
                _ => None,
            },
        ),
    ))
}

static FILTERS: Mutex<Filters> = Mutex::new(Filters(BTreeMap::new()));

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
    fn retain_present(&mut self, present: &[&HidInterface]) {
        self.0.retain(|path, (serial, _)| {
            present.iter().any(|interface| {
                interface.path.eq_ignore_ascii_case(path) && &interface.serial == serial
            })
        });
    }
}

impl Receiver {
    fn management(&self, i: &HidInterface) -> bool {
        i.vendor_id == 0x1d57
            && i.product_id == 0xfa65
            && (i.usage_page, i.usage)
                == match self {
                    Self::Delux => (0x000a, 0),
                    Self::Inphic => (0xff00, 1),
                }
    }

    fn control(&self, i: &HidInterface) -> bool {
        self.management(i)
            && i.input_len == LENGTH
            && (matches!(self, Self::Inphic) || (i.output_len == 0 && i.feature_len == 0))
            && receiver_group(i).is_some()
    }

    fn candidates<'a>(&self, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
        channel::unique_controls(
            interfaces,
            |i| self.control(i),
            |i| self.management(i),
            receiver_group,
        )
    }

    fn proven(&self, api: &HidApi, i: &HidInterface) -> bool {
        self.control(i)
            && descriptor::Descriptor::open(api, i)
                .is_some_and(|descriptor| descriptor.input_report_ids(i, LENGTH, &[REPORT_ID]))
    }

    fn target(&self, i: &HidInterface) -> Target {
        let (backend, name) = match self {
            Self::Delux => (BackendId::Delux, "DELUX M900 Pro"),
            Self::Inphic => (BackendId::Inphic, "INPHIC ZHEN"),
        };
        let mut target = Target::new(backend, i, 0);
        target.name = name.into();
        target.family = DeviceFamily::Mouse;
        target
    }

    fn receive<T>(&self, i: &HidInterface, parse: fn(&[u8]) -> Option<T>) -> Result<T, String> {
        let mut device = HidDevice::open_read_only(i)?;
        if device.input_len() != LENGTH || device.writable {
            return Err(UNAVAILABLE.into());
        }
        let deadline = Instant::now() + Duration::from_millis(u64::from(TIMEOUT_MS));
        for _ in 0..MAX_FRAMES {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let Some(frame) =
                device.read_report(left.as_millis().clamp(1, TIMEOUT_MS as u128) as u32)
            else {
                break;
            };
            // DELUX also rejects a frame that finished arriving after the deadline.
            if matches!(self, Self::Delux) && Instant::now() >= deadline {
                break;
            }
            if let Some(sample) = parse(&frame) {
                return Ok(sample);
            }
        }
        Err(UNAVAILABLE.into())
    }

    fn sample<T>(
        &self,
        api: &HidApi,
        original: &Target,
        candidates: &[&HidInterface],
        parse: fn(&[u8]) -> Option<T>,
        finish: impl FnOnce(Target, T, Instant) -> Snapshot,
    ) -> Result<Snapshot, String> {
        let old = &original.interface;
        let i = candidates
            .iter()
            .copied()
            .find(|i| i.path.eq_ignore_ascii_case(&old.path) && i.serial == old.serial)
            .ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
        };
        if !self.proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let sample = self.receive(i, parse)?;
        let received = Instant::now();
        if !self.proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        Ok(finish(self.target(i), sample, received))
    }
}

impl DeviceBackend for Receiver {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let present = self.candidates(interfaces);
        if matches!(self, Self::Delux) {
            FILTERS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .retain_present(&present);
        }
        Ok(channel::discover(
            api,
            present,
            |api, i| self.proven(api, i),
            |i| self.target(i),
        ))
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        if original.address != 0 || !self.control(&original.interface) {
            return Err(UNAVAILABLE.into());
        }
        let expected = self.target(&original.interface);
        if original.backend != expected.backend || original.key != expected.key {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        let present = self.candidates(&interfaces);
        match self {
            Self::Inphic => self.sample(
                api,
                original,
                &present,
                parse_frame,
                |mut target, (name, battery), received| {
                    target.name = name.into();
                    Snapshot::measured(target, battery, received)
                },
            ),
            Self::Delux => {
                let mut states = FILTERS.lock().unwrap_or_else(|p| p.into_inner());
                states.retain_present(&present);
                let filter = states.for_interface(&original.interface);
                let result = self.sample(
                    api,
                    original,
                    &present,
                    status,
                    |target, sample, received| {
                        let battery = filter.apply(sample, received);
                        let unavailable = battery.percent.is_none() && battery.charging.is_none();
                        let mut snapshot = Snapshot::measured(target, battery, received);
                        snapshot.battery_unavailable = unavailable;
                        snapshot
                    },
                );
                // A failed read or replaced receiver invalidates the dock transition.
                if result.is_err() {
                    *filter = ChargeFilter::default();
                }
                result
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguish_receiver_frames_and_filter_dock_transitions() {
        let zhen = [3, 0x76, 0x41, 3, 72];
        assert!(status(&zhen).is_none());
        let (model, battery) = parse_frame(&zhen).unwrap();
        assert_eq!(
            (model, battery.percent, battery.charging),
            ("INPHIC ZHEN", Some(72), Some(true))
        );
        let delux = [3, 0x30, 0x40, 1, 65];
        assert!(parse_frame(&delux).is_none());
        let mut filter = ChargeFilter::default();
        let measured = Instant::now();
        let read = |sec| measured + Duration::from_secs(sec);
        let normal = status(&delux).unwrap();
        assert_eq!(filter.apply(normal, read(0)).percent, None);
        assert_eq!(filter.apply(normal, read(8)).percent, Some(65));
        filter.apply(Status::Charging, read(10));
        assert_eq!(filter.apply(normal, read(15)).percent, None);
        assert_eq!(filter.apply(normal, read(23)).percent, Some(65));
    }
}
