//! ZHEN passive report 03; evidence: VigilWatt c97adc389b60b0e945a62cddacbaaace39887723.
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

pub struct Inphic;

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(90);
const LENGTH: u16 = 5;
const REPORT_ID: u8 = 3;
const TIMEOUT_MS: u32 = 5_000;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1d57
        && interface.product_id == 0xfa65
        && interface.usage_page == 0xff00
        && interface.usage == 1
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
    management(interface) && interface.input_len == LENGTH && receiver_group(interface).is_some()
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
    let mut target = Target::new(BackendId::Inphic, interface, 0);
    target.name = "INPHIC ZHEN".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::Inphic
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
        Battery {
            percent: Some(frame[4]),
            estimated_percent: None,
            approximate: false,
            charging: match frame[3] {
                1 => Some(false),
                3 => Some(true),
                _ => None,
            },
            voltage_mv: None,
            level: None,
        },
    ))
}

fn battery(frame: &[u8]) -> Option<Battery> {
    parse_frame(frame).map(|(_, battery)| battery)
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
    mut prove: impl FnMut(&HidInterface) -> bool,
    receive: impl FnOnce(&HidInterface) -> Result<Option<Vec<u8>>, String>,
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
    let started = Instant::now();
    let response = receive(interface);
    let received = Instant::now();
    let frame = response.as_ref().ok().and_then(|frame| frame.as_deref());
    let parsed = frame.and_then(parse_frame);
    trace::record_sample(
        interface,
        BackendId::Inphic,
        "passive-battery",
        u16::from(REPORT_ID),
        0,
        0,
        frame.map_or(0, <[u8]>::len),
        started,
        match (frame, &parsed) {
            (_, Some(_)) => trace::Outcome::Ok,
            (Some(_), None) => trace::Outcome::InvalidData,
            (None, None) => trace::Outcome::NoReply,
        },
        parsed.as_ref().map(|_| received),
    );
    let _ = response?;
    let (name, battery) = parsed.ok_or(UNAVAILABLE)?;
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let mut resolved = target(interface);
    resolved.name = name.into();
    Ok(Snapshot {
        target: resolved,
        battery: Some(battery),
        battery_at: Some(received),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Inphic {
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
            |interface| proven(api, interface),
            |interface| Ok(Channel::open(interface)?.receive()),
        )
    }
}
