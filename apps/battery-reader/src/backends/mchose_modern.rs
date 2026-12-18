//! MCHOSE 4D mouse receiver status, independent of Feature mice and QHW keyboards.
use super::*;
use crate::{hid::HidDevice, win32::to_wide};
use std::{collections::BTreeMap, time::Instant};
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};

pub struct MchoseModern;
const REPORT: u8 = 0x4d;
const LENGTH: u16 = 64;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const V7_PID: u16 = 0x101d;
const V7_NAME: &str = "MCHOSE V7 Pro";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837
        && matches!(
            i.product_id,
            0x1014 | 0x1016 | 0x1018 | 0x101c | V7_PID | 0x102c | 0x102d | 0x4028
        )
        && i.usage_page == 0xff01
        && i.usage == 1
}

fn control(i: &HidInterface) -> bool {
    management(i)
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && (i.product_id != V7_PID || i.product == V7_NAME && v7_instance(i).is_some())
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            i.product_id != V7_PID
                && control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.input_output_byte_reports(i, REPORT, LENGTH, LENGTH)
                || windows_array_variant(i) && d.initialized_input_output_report(i, REPORT, LENGTH)
        })
}

fn windows_array_variant(i: &HidInterface) -> bool {
    control(i)
        && matches!(
            (i.product_id, i.product.trim()),
            (0x1014 | 0x1018, "MCHOSE A7 V3 Ultra+")
                | (0x1018, "MCHOSE A7 V3 Pro" | "MCHOSE K7 V2 Ultra+")
        )
        && i.path
            .to_ascii_lowercase()
            .split('#')
            .nth(1)
            .is_some_and(|hardware| hardware.split('&').any(|field| field == "mi_02"))
}

fn v7_instance(interface: &HidInterface) -> Option<String> {
    if interface.vendor_id != 0x3837 || interface.product_id != V7_PID {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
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
    for (prefix, expected) in [("vid_", "vid_3837"), ("pid_", "pid_101d")] {
        if fields
            .iter()
            .filter(|field| field.starts_with(prefix))
            .count()
            != 1
            || !fields.contains(&expected)
        {
            return None;
        }
    }
    for prefix in ["mi_", "col"] {
        let indices: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        if indices.len() > 1
            || indices.iter().any(|index| {
                index.len() != 2 || !index.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            return None;
        }
    }
    Some(format!("hid\\{}\\{}", parts[1], parts[2]))
}

fn v7_parent_name(name: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() || name.contains('\0') {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&"vid_3837") && fields.contains(&"pid_101d")
}

fn v7_parent(interface: &HidInterface) -> Option<String> {
    let mut instance = to_wide(&v7_instance(interface)?);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, instance.as_mut_ptr(), 0) } != 0 {
        return None;
    }
    for _ in 0..8 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            return None;
        }
        let mut buffer = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(parent, buffer.as_mut_ptr(), buffer.len() as u32, 0) } != 0 {
            return None;
        }
        let length = buffer.iter().position(|unit| *unit == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if v7_parent_name(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}

fn unreadable_v7(skipped: &[crate::hid::Skipped]) -> bool {
    skipped.iter().any(|entry| {
        entry
            .path
            .to_ascii_lowercase()
            .split('#')
            .nth(1)
            .is_some_and(|hardware| {
                let fields: Vec<_> = hardware.split('&').collect();
                fields.contains(&"vid_3837") && fields.contains(&"pid_101d")
            })
    })
}

fn select_v7_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for interface in interfaces
        .iter()
        .filter(|interface| interface.product_id == V7_PID && management(interface))
    {
        if v7_instance(interface).is_none() {
            return Vec::new();
        }
        let Some(parent) = parent(interface)
            .map(|name| name.to_ascii_lowercase())
            .filter(|name| v7_parent_name(name))
        else {
            return Vec::new();
        };
        groups.entry(parent).or_default().push(interface);
    }
    groups
        .into_iter()
        .filter_map(|(parent, members)| {
            let [interface] = members.as_slice() else {
                return None;
            };
            (control(interface) && proof(interface)).then_some((*interface, parent))
        })
        .collect()
}

fn append_v7_targets_with(
    targets: &mut Vec<Target>,
    report: Result<crate::hid::EnumerateReport, String>,
    parent: impl FnMut(&HidInterface) -> Option<String>,
    proof: impl FnMut(&HidInterface) -> bool,
) {
    let Ok(report) = report else {
        return;
    };
    if unreadable_v7(&report.skipped) {
        return;
    }
    targets.extend(
        select_v7_with(&report.interfaces, parent, proof)
            .into_iter()
            .map(|(interface, _)| target(interface, &report.interfaces)),
    );
}

fn target(i: &HidInterface, interfaces: &[HidInterface]) -> Target {
    let mut t = Target::new(BackendId::MchoseModern, i, 0);
    let name = std::iter::once(i)
        .chain(
            interfaces
                .iter()
                .filter(|other| channel::collection_group(i) == channel::collection_group(other)),
        )
        .map(|i| i.product.trim())
        .find(|name| name.to_ascii_uppercase().starts_with("MCHOSE "));
    // Shared receiver and reply PIDs cannot identify the paired retail model.
    t.name = name.unwrap_or("MCHOSE Mouse").into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut p = [0; LENGTH as usize];
    p[..9].copy_from_slice(&[REPORT, 1, 1, 0, 0, 9, 0, 0, 8]);
    p
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Battery { percent: u8, charging: Option<bool> },
    Offline,
}

fn response_data(r: &[u8]) -> Option<&[u8]> {
    if r.len() != usize::from(LENGTH)
        || r[..2] != [REPORT, 1]
        || r[2] > 1
        || r[4..8] != [0, 9, 0, 0]
    {
        return None;
    }
    let length = usize::from(r[3]);
    let end = 8 + length;
    if length == 0 || end + usize::from(r[2] == 1) > r.len() {
        return None;
    }
    if r[2] == 1 && r[end] != r[2..end].iter().fold(0, |xor, b| xor ^ b) {
        return None;
    }
    Some(&r[8..end])
}

fn reply(r: &[u8]) -> Option<Reply> {
    let data = response_data(r)?;
    if data.len() < 14 || data[..2] != [0x37, 0x38] || data[12] > 100 {
        return None;
    }
    match data[10] {
        0 => Some(Reply::Offline),
        1 | 2 => Some(Reply::Battery {
            percent: data[12],
            charging: match data[11] {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Invalid,
    Busy,
    Unavailable,
}

impl Failure {
    fn message(self) -> &'static str {
        match self {
            Self::Invalid => "设备状态回复无效",
            Self::Busy => "设备忙，请稍后重试",
            Self::Unavailable => UNAVAILABLE,
        }
    }
    fn outcome(self) -> trace::Outcome {
        match self {
            Self::Invalid => trace::Outcome::InvalidData,
            Self::Busy => trace::Outcome::Rejected(0xff),
            Self::Unavailable => trace::Outcome::Rejected(0),
        }
    }
}

fn receiver_reply(interface: &HidInterface, frame: &[u8]) -> Result<Reply, Failure> {
    if response_data(frame) == Some(&[0xff][..]) {
        return Err(Failure::Busy);
    }
    let state = reply(frame).ok_or(Failure::Invalid)?;
    if interface.product_id == V7_PID {
        match state {
            Reply::Battery { charging: None, .. } => return Err(Failure::Invalid),
            Reply::Battery { percent: 0, .. } => return Err(Failure::Unavailable),
            _ => (),
        }
    }
    Ok(state)
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if t.backend != BackendId::MchoseModern || !control(t.hid()?) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let state = receiver_reply(t.hid()?, &response).map_err(Failure::message)?;
    let battery = match state {
        Reply::Battery { percent, charging } => Some(Battery {
            percent: Some(percent),
            charging,
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        Reply::Offline => None,
    };
    let mut target = t.clone();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        battery_unavailable: state == Reply::Offline,
        connected: state != Reply::Offline,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

fn query_with(
    interface: &HidInterface,
    mut exchange: impl FnMut(&[u8], u32, &mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let started = Instant::now();
    let mut remaining = 32usize;
    let mut last_failure = None;
    let mut received = 0;
    let response = exchange(&request(), 1500, &mut |frame| {
        remaining = remaining.saturating_sub(1);
        received = frame.len();
        match receiver_reply(interface, frame) {
            Ok(_) => true,
            Err(failure) => {
                last_failure = Some(failure);
                interface.product_id == V7_PID && failure != Failure::Invalid || remaining == 0
            }
        }
    });
    let result = response
        .as_deref()
        .map(|frame| receiver_reply(interface, frame));
    let failure = match result {
        Some(Err(failure)) => Some(failure),
        _ => last_failure,
    };
    let outcome = match result {
        Some(Ok(Reply::Offline)) => trace::Outcome::Offline,
        Some(Ok(_)) => trace::Outcome::Ok,
        _ => failure.map_or(trace::Outcome::NoReply, Failure::outcome),
    };
    trace::record(
        interface,
        BackendId::MchoseModern,
        "query-battery",
        0x0900,
        REPORT,
        usize::from(LENGTH),
        received,
        started,
        outcome,
    );
    if matches!(result, Some(Ok(_))) {
        response.ok_or_else(|| UNAVAILABLE.into())
    } else {
        Err(failure.map_or(UNAVAILABLE, Failure::message).into())
    }
}

fn read_channel(interface: &HidInterface, target: &Target) -> Result<Snapshot, String> {
    let mut device = HidDevice::open(interface)?;
    let response = query_with(interface, |packet, timeout, accept| {
        device.transact(packet, timeout, accept)
    })?;
    read_with(target, |_| Some(response))
}

impl DeviceBackend for MchoseModern {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets: Vec<_> = candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(|i| target(i, interfaces))
            .collect();
        if interfaces
            .iter()
            .any(|interface| interface.product_id == V7_PID && management(interface))
        {
            append_v7_targets_with(
                &mut targets,
                crate::hid::enumerate_all_report(api),
                v7_parent,
                |interface| proven(api, interface),
            );
        }
        Ok(targets)
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::MchoseModern || !control(i) {
            return Err(UNAVAILABLE.into());
        }
        if i.product_id == V7_PID {
            let parent = v7_parent(i).ok_or(UNAVAILABLE)?;
            let lock = channel::lock(&parent);
            let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            let report = crate::hid::enumerate_all_report(api)?;
            if unreadable_v7(&report.skipped) {
                return Err(UNAVAILABLE.into());
            }
            let selected = select_v7_with(&report.interfaces, v7_parent, |interface| {
                proven(api, interface)
            });
            let (current, _) = selected
                .into_iter()
                .find(|(interface, current_parent)| {
                    current_parent == &parent && interface.path.eq_ignore_ascii_case(&i.path)
                })
                .ok_or(UNAVAILABLE)?;
            let current_target = target(current, &report.interfaces);
            if current_target.key != t.key {
                return Err(UNAVAILABLE.into());
            }
            return read_channel(current, &current_target);
        }
        if !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        read_channel(i, t)
    }
}
