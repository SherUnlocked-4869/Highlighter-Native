use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

pub struct LangtuT98;

const PRODUCT: &str = "2.4 Wireless Device";
const LENGTH: u16 = 65;
const TIMEOUT_MS: u32 = 7_000;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1a2c
        && interface.product_id == 0x8fff
        && interface.usage_page == 0xff02
        && interface.usage == 2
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
        || parts[3] != "{4d1e55b2-f16f-11cf-88cb-001111000030}"
        || path.contains('\0')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    if !(3..=4).contains(&fields.len()) || fields[..3] != ["vid_1a2c", "pid_8fff", "mi_00"] {
        return None;
    }
    if fields.len() == 3 {
        return Some(path);
    }
    let collection = fields[3].strip_prefix("col")?;
    if collection.len() != 2 || !collection.bytes().all(|byte| byte.is_ascii_hexdigit()) {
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
        fields[..3].join("&"),
        parts[3]
    ))
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && interface.product == PRODUCT
        && interface.input_len == LENGTH
        && interface.output_len == LENGTH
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
                        management(other) && receiver_group(interface) == receiver_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface)
            .is_some_and(|descriptor| descriptor.input_report_ids(interface, LENGTH, &[0]))
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::LangtuT98, interface, 0);
    target.name = "LANGTU T98".into();
    target.family = DeviceFamily::Keyboard;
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

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..6] != [0, 0xaa, 0x55, 0xcc, 0x33, 0x0e]
        || !(1..=100).contains(&frame[6])
        || frame[7] != 1
        || frame[8..].iter().any(|byte| *byte != 0)
    {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(frame[6]),
        approximate: true,
        charging: None,
        voltage_mv: None,
        level: None,
    })
}

fn receive_with(
    mut remaining: impl FnMut() -> Option<Duration>,
    mut read: impl FnMut(u32) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    for _ in 0..MAX_FRAMES {
        let left = remaining()?;
        if left.is_zero() {
            return None;
        }
        let timeout = left.as_millis().min(u128::from(TIMEOUT_MS)).max(1) as u32;
        let frame = read(timeout)?;
        if battery(&frame).is_some() {
            return Some(frame);
        }
    }
    None
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    mut prove: impl FnMut(&HidInterface) -> bool,
    receive: impl FnOnce(&HidInterface) -> Result<Option<Vec<u8>>, String>,
) -> Result<Snapshot, String> {
    let original_interface = original.hid()?;
    if original.backend != BackendId::LangtuT98
        || original.address != 0
        || !control(original_interface)
    {
        return Err(UNAVAILABLE.into());
    }
    let interface = candidates(interfaces)
        .into_iter()
        .find(|candidate| {
            candidate
                .path
                .eq_ignore_ascii_case(&original_interface.path)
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
    let response = receive(interface)?;
    let battery = response.as_deref().and_then(battery);
    let received = Instant::now();
    trace::record(
        interface,
        BackendId::LangtuT98,
        "passive-battery",
        0x0e,
        0,
        0,
        response.as_ref().map_or(0, Vec::len),
        started,
        match (&response, &battery) {
            (_, Some(_)) => trace::Outcome::Ok,
            (Some(_), None) => trace::Outcome::InvalidData,
            (None, None) => trace::Outcome::NoReply,
        },
    );
    let battery = battery.ok_or(UNAVAILABLE)?;
    if !prove(interface) {
        return Err(UNAVAILABLE.into());
    }
    Ok(Snapshot {
        target: target(interface),
        battery: Some(battery),
        battery_at: Some(received),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for LangtuT98 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        if original.backend != BackendId::LangtuT98
            || original.address != 0
            || !control(original.hid()?)
        {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        read_with(
            original,
            &interfaces,
            |interface| proven(api, interface),
            |interface| {
                let mut device = HidDevice::open_read_only(interface)?;
                if device.input_len() != LENGTH || device.output_len() != LENGTH || device.writable
                {
                    return Err(UNAVAILABLE.into());
                }
                let deadline = Instant::now() + Duration::from_millis(u64::from(TIMEOUT_MS));
                Ok(receive_with(
                    || deadline.checked_duration_since(Instant::now()),
                    |timeout| device.read_report(timeout),
                ))
            },
        )
    }
}
