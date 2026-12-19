//! GM01 Pro receiver battery, through its descriptor-proven Report 4B collection.
//! The read command has no charging field or device-setting side effects.
use super::*;
use crate::hid::HidDevice;
use std::collections::BTreeMap;

pub struct Moondrop;
const REPORT: u8 = 0x4b;
const MAX_LENGTH: u16 = 4096;
const TIMEOUT_MS: u32 = 800;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn priority(i: &HidInterface) -> Option<u8> {
    match (i.usage_page, i.usage) {
        (0xff02, 2) => Some(0),
        (0x000c, 1) => Some(1),
        _ => None,
    }
}

fn receiver_group(i: &HidInterface) -> Option<String> {
    if i.vendor_id != 0x35d8 || i.product_id != 0x0133 || priority(i).is_none() {
        return None;
    }
    // The hardware record places all four receiver collections on MI_03.
    // Restrict grouping to that interface until another layout has evidence.
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for required in ["vid_35d8", "pid_0133", "mi_03"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    if fields
        .iter()
        .filter(|field| field.starts_with("mi_"))
        .count()
        != 1
    {
        return None;
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let [collection] = collections.as_slice() else {
        return None;
    };
    if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // HID's trailing collection index may be zero- or one-based relative to ColNN.
    // Preserve the preceding instance and MI_03, rather than requiring equality.
    let (instance, index) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 2
        || index.len() != 4
        || !index.starts_with("00")
        || !index.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let hardware = fields
        .into_iter()
        .filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn capacities(i: &HidInterface) -> bool {
    (10..=MAX_LENGTH).contains(&i.input_len) && (4..=MAX_LENGTH).contains(&i.output_len)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    receiver_group(i).is_some()
        && capacities(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.input_output_byte_reports(i, REPORT, i.input_len, i.output_len))
}

fn select_with(
    interfaces: &[HidInterface],
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<&HidInterface> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces {
        if let Some(group) = receiver_group(i) {
            groups.entry(group).or_default().push(i);
        }
    }
    let mut selected = Vec::new();
    for members in groups.values() {
        // Duplicate raw vendor collections are ambiguous even if one fails proof.
        if members.iter().filter(|i| priority(i) == Some(0)).count() > 1 {
            continue;
        }
        for rank in [0, 1] {
            let eligible: Vec<_> = members
                .iter()
                .copied()
                .filter(|i| priority(i) == Some(rank) && capacities(i) && proof(i))
                .collect();
            if eligible.len() == 1 {
                selected.push(eligible[0]);
                break;
            }
            if eligible.len() > 1 {
                break;
            }
        }
    }
    selected
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Moondrop, i, 0);
    // Same receiver stays one device when its selected collection changes.
    let group = receiver_group(i).unwrap_or_else(|| i.path.to_ascii_lowercase());
    t.key = crate::device::stable_key(&format!("moondrop:{group}"));
    t.name = "MOONDROP GM01 Pro".into();
    t.family = DeviceFamily::Headset;
    t
}

fn request(length: u16) -> Option<Vec<u8>> {
    if !(4..=MAX_LENGTH).contains(&length) {
        return None;
    }
    let mut r = vec![0; usize::from(length)];
    r[..4].copy_from_slice(&[REPORT, 0x80, 0x27, 0]);
    Some(r)
}

fn battery_frame(r: &[u8], input_len: u16) -> bool {
    r.len() == usize::from(input_len)
        && (10..=MAX_LENGTH).contains(&input_len)
        && r[0] == REPORT
        && r[2] == 0x27
        && usize::from(r[3]) >= 6
        && usize::from(r[3]) <= r.len() - 4
}

fn battery(r: &[u8], input_len: u16) -> Option<Battery> {
    if !battery_frame(r, input_len) || r[8] == 0 || r[9] > 100 {
        return None;
    }
    Some(Battery::reported(r[9]))
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::Moondrop || receiver_group(i).is_none() || !capacities(i) {
        return Err(UNAVAILABLE.into());
    }
    let r = exchange(&request(i.output_len).ok_or(UNAVAILABLE)?).ok_or(UNAVAILABLE)?;
    let battery = battery(&r, i.input_len).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, battery))
}

impl DeviceBackend for Moondrop {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(select_with(interfaces, |i| proven(api, i))
            .into_iter()
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::Moondrop || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(t, |request| {
            let mut remaining = 32;
            device.transact(request, TIMEOUT_MS, |r| {
                remaining -= 1;
                // A correlated validity-zero reply is unknown, not a fresh 0%.
                battery_frame(r, i.input_len) || remaining == 0
            })
        })
    }
}
