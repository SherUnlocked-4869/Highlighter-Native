//! FIFINE HT6 status query on the receiver's documented FF90 collection.
//! SoundLink captures distinguish battery, charging, power-off and link loss.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct FifineHt6;

const REPORT: u8 = 0x55;
const LENGTH: u16 = 64;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3142 && i.product_id == 0x00c3 && i.usage_page == 0xff90 && i.usage == 1
}

fn receiver_group(i: &HidInterface) -> Option<String> {
    if !management(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1].contains('\\')
        || parts[2].contains('\\')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for required in ["vid_3142", "pid_00c3", "mi_00"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    for prefix in ["vid_", "pid_", "mi_"] {
        if fields
            .iter()
            .filter(|field| field.starts_with(prefix))
            .count()
            != 1
        {
            return None;
        }
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let instance = match collections.as_slice() {
        [] => parts[2],
        [collection] => {
            if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let (instance, index) = parts[2].rsplit_once('&')?;
            if instance.split('&').count() < 2
                || index.len() != 4
                || !index.starts_with("00")
                || !index.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            instance
        }
        _ => return None,
    };
    let hardware = fields
        .into_iter()
        .filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    // The MI is documented; preserve it and the full Windows instance instead
    // of grouping receivers by their often shared product or serial strings.
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH && receiver_group(i).is_some()
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| management(other) && receiver_group(i) == receiver_group(other))
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, REPORT, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::FifineHt6, i, 0);
    t.name = "FIFINE HT6 Wireless".into();
    t.family = DeviceFamily::Headset;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    r[..4].copy_from_slice(&[REPORT, 0x65, 1, 0]);
    r
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Battery { percent: u8, charging: bool },
    Offline,
}

fn reading(r: &[u8]) -> Option<Reading> {
    if r.len() != usize::from(LENGTH) || r[0] != REPORT {
        return None;
    }
    // 0A is an HT6 power-off notification in the command byte. 1A is a
    // disconnected link in a state reply; RGB replies use other commands.
    if r[1] == 0x0a {
        return Some(Reading::Offline);
    }
    if r[1] != 0x65 {
        return None;
    }
    match r[3] {
        0x1a => Some(Reading::Offline),
        2 | 3 if r[2] <= 100 => Some(Reading::Battery {
            percent: r[2],
            charging: r[3] == 3,
        }),
        _ => None,
    }
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::FifineHt6 || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let r = exchange(&request()).ok_or(UNAVAILABLE)?;
    let reading = reading(&r).ok_or(UNAVAILABLE)?;
    let battery = match reading {
        Reading::Battery { percent, charging } => Some(Battery {
            percent: Some(percent),
            charging: Some(charging),
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        Reading::Offline => None,
    };
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        battery_unavailable: reading == Reading::Offline,
        connected: reading != Reading::Offline,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for FifineHt6 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let original = t.hid()?;
        if t.backend != BackendId::FifineHt6 || !control(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
        let candidates = candidates(&interfaces);
        let i = candidates
            .into_iter()
            .find(|i| i.path.eq_ignore_ascii_case(&original.path))
            .filter(|i| proven(api, i))
            .ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(&target(i), |request| {
            let started = Instant::now();
            let mut remaining = 32;
            let response = device.transact(request, 1_000, |r| {
                remaining -= 1;
                reading(r).is_some() || remaining == 0
            });
            trace::record(
                i,
                BackendId::FifineHt6,
                "query-battery",
                0x65,
                REPORT,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if reading(r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
