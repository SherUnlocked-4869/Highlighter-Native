//! AULA V9Pro+ 320F:22BA receiver, FF1C:0092 Output/Input 04 status query.
//! Protocol evidence: MyFinder aa0228abbc850b693620d466147b35dfe50c8dca,
//! engine/providers/aula_mouse.py and engine/upstream-protocols.md. The public
//! 2026-11-18 captures cover 80/82 percent and unplugged/charging/unplugged.
//! Only the battery GET is implemented; no DPI, settings or firmware writes.
use super::*;
use crate::{hid::HidDevice, win32::to_wide};
use std::{collections::BTreeMap, time::Instant};
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};

pub struct AulaV9Pro;

const PRODUCT: &str = "AULA-V9Pro+";
const REPORT: u8 = 0x04;
const LENGTH: u16 = 64;
const COMMAND: u8 = 0x1a;
const TIMEOUT_MS: u32 = 1_000;
const MAX_REPLIES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x320f && i.product_id == 0x22ba && i.usage_page == 0xff1c && i.usage == 0x0092
}

fn has_unresolved_collection(skipped: &[crate::hid::Skipped]) -> bool {
    skipped.iter().any(|entry| {
        let path = entry.path.to_ascii_lowercase();
        path.contains("vid_320f") && path.contains("pid_22ba")
    })
}

fn device_instance(i: &HidInterface) -> Option<String> {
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
    for required in ["vid_320f", "pid_22ba"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    if fields
        .iter()
        .filter(|field| field.starts_with("vid_"))
        .count()
        != 1
        || fields
            .iter()
            .filter(|field| field.starts_with("pid_"))
            .count()
            != 1
    {
        return None;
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

fn eligible(i: &HidInterface) -> bool {
    i.product == PRODUCT
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && device_instance(i).is_some_and(|instance| {
            instance
                .split('\\')
                .nth(1)
                .is_some_and(|fields| fields.split('&').any(|field| field == "mi_01"))
        })
}

fn physical_parent_name(value: &str) -> bool {
    let parts: Vec<_> = value.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&"vid_320f") && fields.contains(&"pid_22ba")
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    let mut instance = to_wide(&device_instance(i)?);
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
        let length = buffer.iter().position(|c| *c == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if physical_parent_name(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}

fn report_proof(api: &HidApi, i: &HidInterface) -> bool {
    eligible(i)
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.only_input_output_report(i, REPORT, LENGTH)
                && d.input_output_byte_reports(i, REPORT, LENGTH, LENGTH)
        })
}

fn select_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces.iter().filter(|i| management(i)) {
        // A second management collection cannot disappear merely because its
        // product string, MI or report size fails the model-specific filter.
        let Some(parent) = parent(i).filter(|parent| physical_parent_name(parent)) else {
            return Vec::new();
        };
        groups.entry(parent).or_default().push(i);
    }
    groups
        .into_iter()
        .filter_map(|(parent, members)| {
            let [i] = members.as_slice() else {
                return None;
            };
            (eligible(i) && proof(i)).then_some((*i, parent))
        })
        .collect()
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut t = Target::new(BackendId::AulaV9Pro, i, 0);
    t.key = crate::device::stable_key(&format!("aula-v9pro:{parent}"));
    t.name = "AULA V9Pro+".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[0] = REPORT;
    packet[3] = COMMAND;
    packet
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..4] != [REPORT, 0, 0, COMMAND]
        || frame[8] > 100
        || frame[9] > 1
    {
        return None;
    }
    // Zero while discharging is identical to the request in all documented
    // status fields. Unknown reserved bytes cannot turn an echo into a sample.
    if frame[8] == 0 && frame[9] == 0 {
        return None;
    }
    // Bytes 4..7 are not a transaction identifier. In the captures the device
    // does not echo the parameter byte; no guessed checksum is imposed.
    Some(Battery {
        percent: Some(frame[8]),
        charging: Some(frame[9] == 1),
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if t.backend != BackendId::AulaV9Pro || !eligible(t.hid()?) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    let mut target = t.clone();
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

impl DeviceBackend for AulaV9Pro {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(
            select_with(interfaces, usb_parent, |i| report_proof(api, i))
                .into_iter()
                .map(|(i, parent)| target(i, &parent))
                .collect(),
        )
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        if t.backend != BackendId::AulaV9Pro {
            return Err(UNAVAILABLE.into());
        }
        let original = t.hid()?;
        if !eligible(original) {
            return Err(UNAVAILABLE.into());
        }
        let locked_parent = usb_parent(original).ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&locked_parent);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        // Prove topology after acquiring the lock. An unreadable sibling may
        // be another management collection, so it cannot prove uniqueness.
        let inventory = crate::hid::enumerate_all_report(api)?;
        if has_unresolved_collection(&inventory.skipped) {
            return Err(UNAVAILABLE.into());
        }
        let selected = select_with(&inventory.interfaces, usb_parent, |i| report_proof(api, i));
        let (i, parent) = selected
            .into_iter()
            .find(|(i, _)| {
                t.hid()
                    .is_ok_and(|original| original.path.eq_ignore_ascii_case(&i.path))
            })
            .ok_or(UNAVAILABLE)?;
        let current = target(i, &parent);
        if parent != locked_parent || current.key != t.key {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open(i)?;
        read_with(&current, |packet| {
            let started = Instant::now();
            let mut remaining = MAX_REPLIES;
            // HidDevice drains queued input before the one battery query. A
            // silent/invalid reply waits for the next poll, never another path.
            let response = device.transact_with_input_report(packet, REPORT, TIMEOUT_MS, |frame| {
                remaining -= 1;
                battery(frame).is_some() || remaining == 0
            });
            trace::record(
                i,
                BackendId::AulaV9Pro,
                "query-battery",
                COMMAND.into(),
                REPORT,
                packet.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(frame) if battery(frame).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
