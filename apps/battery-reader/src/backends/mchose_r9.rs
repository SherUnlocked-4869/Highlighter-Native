//! MCHOSE R9 receiver battery using M HUB's MC report protocol.
//! The HID interface number is resolved from the live USB tree, not audio IDs.
use super::*;
use crate::{hid::HidDevice, win32::to_wide};
use std::{collections::BTreeMap, time::Instant};
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};

pub struct MchoseR9;

const PRODUCT: &str = "MCHOSE R9";
const REPORT: u8 = 0x55;
const LENGTH: u16 = 64;
const COMMAND: u8 = 0x0b;
const TIMEOUT_MS: u32 = 1_000;
const MAX_READS: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837 && i.product_id == 0x6013 && i.usage_page == 0xff07 && i.usage == 0x0222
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
    for (prefix, expected) in [("vid_", "vid_3837"), ("pid_", "pid_6013")] {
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

fn control(i: &HidInterface) -> bool {
    management(i)
        && i.product.trim().eq_ignore_ascii_case(PRODUCT)
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && device_instance(i).is_some()
}

fn physical_parent_name(name: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() || name.contains('\0') {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&"vid_3837") && fields.contains(&"pid_6013")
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

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.input_output_byte_reports(i, REPORT, LENGTH, LENGTH))
}

fn select_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces.iter().filter(|i| management(i)) {
        // An unresolved sibling could belong to any receiver. It cannot be
        // discarded merely because its product string or report sizes differ.
        let Some(key) = parent(i).filter(|key| physical_parent_name(key)) else {
            return Vec::new();
        };
        groups.entry(key).or_default().push(i);
    }
    let mut selected = Vec::new();
    for (parent, members) in groups {
        let [i] = members.as_slice() else {
            continue;
        };
        if control(i) && proof(i) {
            selected.push((*i, parent));
        }
    }
    selected
}

fn unreadable_receiver(skipped: &[crate::hid::Skipped]) -> bool {
    skipped.iter().any(|entry| {
        let path = entry.path.to_ascii_lowercase();
        // A descriptor that could not be read may conceal another management
        // collection. Be conservative even if the rest of its path is invalid.
        path.contains("vid_3837") && path.contains("pid_6013")
    })
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut target = Target::new(BackendId::MchoseR9, i, 0);
    target.key = crate::device::stable_key(&format!("mchose-r9:{parent}"));
    target.name = PRODUCT.into();
    target.family = DeviceFamily::Headset;
    target
}

fn request() -> [u8; LENGTH as usize] {
    let mut frame = [0; LENGTH as usize];
    // MC GET type 0001; length one contains only subcommand 0B, with no body.
    frame[..9].copy_from_slice(&[REPORT, 0xaa, 1, 0, 1, 0, 1, COMMAND, 0]);
    frame
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Battery { percent: u8, charging: bool },
    Sleeping,
}

fn reply(frame: &[u8]) -> Option<Reply> {
    if frame.len() != usize::from(LENGTH)
        || frame[..3] != [REPORT, 0xaa, 1]
        || frame[3] > 1
        || frame[4] < 3
    {
        return None;
    }
    // The declared length includes the subcommand and body. Accept the GET
    // response and the separately identified MC battery notification only.
    let checksum_at = 7 + usize::from(frame[4]);
    if checksum_at >= frame.len() || !matches!(&frame[5..8], [0, 1, COMMAND] | [0, 4, 0x22]) {
        return None;
    }
    let checksum = if frame[3] == 1 {
        frame[3..checksum_at]
            .iter()
            .fold(0, |value, byte| value ^ byte)
    } else {
        0
    };
    if frame[checksum_at] != checksum {
        return None;
    }
    if frame[8] == 0 {
        return Some(Reply::Sleeping);
    }
    let percent = frame[9] & 0x7f;
    (percent <= 100).then_some(Reply::Battery {
        percent,
        charging: frame[9] & 0x80 != 0,
    })
}

trait Transport {
    fn pending(&mut self) -> Option<Vec<u8>>;
    fn query(
        &mut self,
        request: &[u8],
        timeout_ms: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

impl Transport for HidDevice {
    fn pending(&mut self) -> Option<Vec<u8>> {
        self.read_report(0)
    }

    fn query(
        &mut self,
        packet: &[u8],
        timeout_ms: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        if packet != request() || timeout_ms != TIMEOUT_MS {
            return None;
        }
        self.transact_with_input_report(packet, REPORT, timeout_ms, accept)
    }
}

fn read_with(t: &Target, transport: &mut impl Transport) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::MchoseR9 || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    // Do not turn a queued notification from before this query into a fresh
    // sample. A continuously busy queue is left alone rather than retried.
    let mut drained = false;
    for _ in 0..8 {
        if transport.pending().is_none() {
            drained = true;
            break;
        }
    }
    if !drained {
        return Err(UNAVAILABLE.into());
    }

    let started = Instant::now();
    let mut remaining = MAX_READS;
    let response = transport.query(&request(), TIMEOUT_MS, &mut |frame| {
        remaining = remaining.saturating_sub(1);
        reply(frame).is_some() || remaining == 0
    });
    let state = response.as_deref().and_then(reply);
    trace::record(
        i,
        BackendId::MchoseR9,
        "query-battery",
        COMMAND.into(),
        REPORT,
        usize::from(LENGTH),
        response.as_ref().map_or(0, Vec::len),
        started,
        if state.is_some() {
            trace::Outcome::Ok
        } else if response.is_some() {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        },
    );
    let state = state.ok_or(UNAVAILABLE)?;
    let sleeping = state == Reply::Sleeping;
    let battery = match state {
        Reply::Battery { percent, charging } => Some(Battery {
            percent: Some(percent),
            charging: Some(charging),
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        Reply::Sleeping => None,
    };
    let mut target = t.clone();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        battery_unavailable: sleeping,
        connected: !sleeping,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for MchoseR9 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(select_with(interfaces, usb_parent, |i| proven(api, i))
            .into_iter()
            .map(|(i, parent)| target(i, &parent))
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let original = t.hid()?;
        if t.backend != BackendId::MchoseR9 || !control(original) {
            return Err(UNAVAILABLE.into());
        }
        let original_parent = usb_parent(original).ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&original_parent);
        let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());

        // Re-enumerate while holding the physical receiver lock. Neither an
        // old descriptor nor a missing sibling is enough to authorize a query.
        let enumeration = crate::hid::enumerate_all_report(api)?;
        if unreadable_receiver(&enumeration.skipped) {
            return Err(UNAVAILABLE.into());
        }
        let selected = select_with(&enumeration.interfaces, usb_parent, |i| proven(api, i));
        let (i, parent) = selected
            .into_iter()
            .find(|(i, parent)| {
                parent == &original_parent && i.path.eq_ignore_ascii_case(&original.path)
            })
            .ok_or(UNAVAILABLE)?;
        let current = target(i, &parent);
        if current.key != t.key {
            return Err(UNAVAILABLE.into());
        }
        read_with(&current, &mut HidDevice::open(i)?)
    }
}
