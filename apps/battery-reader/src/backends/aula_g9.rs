//! AULA G9 passive status86; evidence and limits: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

pub struct AulaG9;
pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(10);
const LENGTH: u16 = 64;
const REPORT_ID: u8 = 0xab;
const READ_WINDOW: Duration = Duration::from_millis(1500);
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    // Upstream establishes FFAB but no usage ID or MI/Col index.
    interface.vendor_id == 0x38a6
        && interface.product_id == 0x0030
        && interface.usage_page == 0xffab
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
        && descriptor::Descriptor::open(api, interface)
            .is_some_and(|descriptor| descriptor.input_report_ids(interface, LENGTH, &[REPORT_ID]))
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::AulaG9, interface, 0);
    target.name = "AULA G9".into();
    target.family = DeviceFamily::Headset;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::AulaG9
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

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..4] != [REPORT_ID, 0x47, 0x4d, 0x86]
        || frame[6] > 100
    {
        return None;
    }
    let unavailable = frame[6] == 0 && frame[7] == 0;
    Some(Battery {
        percent: (!unavailable).then_some(frame[6]),
        estimated_percent: None,
        approximate: false,
        charging: (frame[7] == 2).then_some(true),
        voltage_mv: None,
        level: None,
    })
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
        let timeout = left.as_millis().min(READ_WINDOW.as_millis()).max(1) as u32;
        let Some(frame) = read(timeout) else {
            break;
        };
        if battery(&frame).is_some() {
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
        let deadline = Instant::now() + READ_WINDOW;
        receive_with(
            || deadline.checked_duration_since(Instant::now()),
            |timeout| self.device.read_report(timeout),
        )
    }
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    mut now: impl FnMut() -> Instant,
    mut prove: impl FnMut(&HidInterface) -> bool,
    receive: impl FnOnce(&HidInterface) -> Result<Option<Vec<u8>>, String>,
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
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let started = now();
    let response = receive(interface);
    let measured = now();
    let frame = response.as_ref().ok().and_then(|frame| frame.as_deref());
    let sample = frame
        .and_then(battery)
        .filter(|_| measured.saturating_duration_since(started) < READ_WINDOW);
    trace::record_sample(
        interface,
        BackendId::AulaG9,
        "passive-battery",
        u16::from(REPORT_ID),
        0x86,
        0,
        frame.map_or(0, <[u8]>::len),
        started,
        if sample.is_some() {
            trace::Outcome::Ok
        } else if frame.is_some() {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        },
        sample.as_ref().map(|_| measured),
    );
    let _ = response?;
    let battery = sample.ok_or(UNAVAILABLE)?;
    if !prove(interface) || now().saturating_duration_since(measured) >= SAMPLE_LIFETIME {
        return Err(UNAVAILABLE.into());
    }
    Ok(Snapshot {
        target: target(interface),
        battery_unavailable: battery.percent.is_none() && battery.charging.is_none(),
        battery: Some(battery),
        battery_at: Some(measured),
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for AulaG9 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        read_with(
            original,
            &interfaces,
            Instant::now,
            |interface| proven(api, interface),
            |interface| Ok(Channel::open(interface)?.receive()),
        )
    }
}
