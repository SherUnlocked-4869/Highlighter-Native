//! ML903 NearLink Se 369B:0234 receiver battery query only.
//! Protocol and fixture: VigilWatt c97adc389b60b0e945a62cddacbaaace39887723, KNA7022 (MIT).
use super::*;
use crate::hid::HidDevice;
use std::{sync::TryLockError, time::Instant};

pub struct Thunderobot;

const LENGTH: u16 = 64;
const INPUT_REPORT: u8 = 0xa1;
const OUTPUT_REPORT: u8 = 0xa0;
const TIMEOUT_MS: u32 = 1_500;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(interface: &HidInterface) -> bool {
    if interface.vendor_id != 0x369b
        || interface.product_id != 0x0234
        || interface.usage_page != 0xffa0
        || interface.usage != 2
        || interface.input_len != LENGTH
        || interface.output_len != LENGTH
    {
        return false;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    parts.len() == 4
        && parts[0] == r"\\?\hid"
        && {
            let fields: Vec<_> = parts[1].split('&').collect();
            (2..=4).contains(&fields.len())
                && fields[..2] == ["vid_369b", "pid_0234"]
                && fields.get(2).is_none_or(|field| {
                    field.strip_prefix("mi_").is_some_and(|value| {
                        value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                })
                && fields.get(3).is_none_or(|field| {
                    field.strip_prefix("col").is_some_and(|value| {
                        value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                })
        }
        && !parts[2].is_empty()
        && !parts[2].contains(['\\', '/'])
        && parts[3] == "{4d1e55b2-f16f-11cf-88cb-001111000030}"
        && !path.contains('\0')
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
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
            descriptor.single_input_output_report_ids(interface, LENGTH, LENGTH)
                == Some((INPUT_REPORT, OUTPUT_REPORT))
        })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Thunderobot, interface, 0);
    target.name = "THUNDEROBOT ML903 NearLink Se".into();
    target.family = DeviceFamily::Mouse;
    target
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
    let mut frame = [0; LENGTH as usize];
    frame[..2].copy_from_slice(&[OUTPUT_REPORT, 2]);
    frame
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH) || frame[0] != INPUT_REPORT {
        return None;
    }
    let mut offset = 1;
    let mut percent = None;
    let mut seen = std::collections::BTreeSet::new();
    while offset < frame.len() && frame[offset] != 0 {
        let header = frame.get(offset..offset + 2)?;
        let tag = u16::from_be_bytes([header[0], header[1]]);
        let length = match tag {
            0x0204 => 2,
            0x0211 => 4,
            0x0213 => 6,
            0x0225 | 0x0226 => 1,
            _ => return None,
        };
        if !seen.insert(tag) {
            return None;
        }
        let payload = frame.get(offset + 2..offset + 2 + length)?;
        if tag == 0x0225 {
            if payload[0] > 100 {
                return None;
            }
            percent = Some(payload[0]);
        }
        offset += 2 + length;
    }
    if frame[offset..].iter().any(|byte| *byte != 0) {
        return None;
    }
    Some(Battery {
        percent: Some(percent?),
        estimated_percent: None,
        charging: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    original: &Target,
    prove: impl FnOnce(&HidInterface) -> bool,
    exchange: impl FnOnce(
        &HidInterface,
        &[u8],
        u32,
        &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<Option<Vec<u8>>, String>,
) -> Result<Snapshot, String> {
    let interface = original.hid()?;
    if original.backend != BackendId::Thunderobot || original.address != 0 || !control(interface) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&interface.path);
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    let started = Instant::now();
    let mut frames = 0;
    let response = exchange(interface, &request(), TIMEOUT_MS, &mut |frame| {
        frames += 1;
        frame.first() == Some(&INPUT_REPORT) || frames >= MAX_FRAMES
    })?;
    let battery = response.as_deref().and_then(battery);
    trace::record(
        interface,
        BackendId::Thunderobot,
        "query-battery",
        0x0225,
        2,
        usize::from(LENGTH),
        response.as_ref().map_or(0, Vec::len),
        started,
        match (&response, &battery) {
            (_, Some(_)) => trace::Outcome::Ok,
            (Some(_), None) => trace::Outcome::InvalidData,
            (None, None) => trace::Outcome::NoReply,
        },
    );
    let battery = battery.ok_or(UNAVAILABLE)?;
    let mut target = target(interface);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Thunderobot {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = original.hid()?;
        if original.backend != BackendId::Thunderobot
            || original.address != 0
            || !control(interface)
        {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        let current = candidates(&interfaces)
            .into_iter()
            .find(|candidate| candidate.path.eq_ignore_ascii_case(&interface.path))
            .ok_or(UNAVAILABLE)?;
        read_with(
            &target(current),
            |interface| proven(api, interface),
            |interface, request, timeout, matches| {
                let mut device = HidDevice::open(interface)?;
                if device.input_len() != LENGTH || device.output_len() != LENGTH || !device.writable
                {
                    return Err(UNAVAILABLE.into());
                }
                Ok(device.transact(request, timeout, matches))
            },
        )
    }
}
