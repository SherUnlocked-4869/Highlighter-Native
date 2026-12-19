//! ATK 8K Nano 373B:1178 receiver: Holtek GetConfigData on FF10:0001.
//! Feature report zero requests eight bytes; the reply arrives on Input zero.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct AtkHoltek;
const INPUT_LENGTH: u16 = 65;
const FEATURE_LENGTH: u16 = 9;
const COMMAND: u8 = 0x82;
const MAX_READS: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x373b && i.product_id == 0x1178 && i.usage_page == 0xff10 && i.usage == 1
}

fn capacities(i: &HidInterface) -> bool {
    management(i)
        && i.input_len == INPUT_LENGTH
        && i.output_len == INPUT_LENGTH
        && i.feature_len == FEATURE_LENGTH
}

fn device_instance(i: &HidInterface) -> Option<String> {
    parent_control::instance(i, management, |fields| {
        parent_control::standard_fields(fields, "vid_373b", "pid_1178")
    })
}

fn physical_parent_name(name: &str) -> bool {
    parent_control::physical_parent(name, "vid_373b", "pid_1178")
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    channel::usb_parent(&device_instance(i)?, physical_parent_name)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    if !capacities(i) || device_instance(i).is_none() {
        return false;
    }
    descriptor::Descriptor::open(api, i).is_some_and(|d| {
        d.single_input_output_byte_report_ids(i, INPUT_LENGTH, INPUT_LENGTH) == Some((0, 0))
            && d.feature_reports(i, FEATURE_LENGTH, &[0], &[0])
            && d.feature_byte_report(i, 0, FEATURE_LENGTH)
    })
}

fn select_with(
    interfaces: &[HidInterface],
    parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    parent_control::select(
        interfaces,
        management,
        parent,
        physical_parent_name,
        |i, parent| {
            (capacities(i) && device_instance(i).is_some() && proof(i)).then_some((i, parent))
        },
    )
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut t = Target::new(BackendId::AtkHoltek, i, 0);
    t.key = crate::device::stable_key(&format!("atk-holtek:{parent}"));
    // This receiver is shared; it does not prove the paired mouse's model.
    t.name = "ATK 8K Nano".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; FEATURE_LENGTH as usize] {
    [0, COMMAND, 0, 0, 0, 0, 0, 0, 0]
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Battery { percent: u8, charging: bool },
    NoLink,
}

fn reply(r: &[u8]) -> Option<Reply> {
    // Native ReadFile retains the zero ID slot. All offsets below include it;
    // the official WebHID codec uses payload offsets 8 (battery) and 9 (link).
    if r.len() != usize::from(INPUT_LENGTH) || r[..2] != [0, COMMAND] {
        return None;
    }
    if r[10] == 0 {
        return Some(Reply::NoLink);
    }
    let percent = r[9] & 0x7f;
    if !(1..=100).contains(&percent) {
        return None;
    }
    Some(Reply::Battery {
        percent,
        charging: r[9] & 0x80 != 0,
    })
}

trait Transport {
    fn send(&mut self, request: &[u8]) -> Result<(), String>;
    fn receive(&mut self, timeout_ms: u32) -> Option<Vec<u8>>;
}

struct NativeTransport {
    input: HidDevice,
    feature: feature::FeatureChannel,
}

impl NativeTransport {
    fn open(i: &HidInterface) -> Result<Self, String> {
        // Open Input before the query so an immediate interrupt reply is queued.
        let input = HidDevice::open_read_only(i)?;
        let feature = feature::FeatureChannel::open(i)?;
        Ok(Self { input, feature })
    }
}

impl Transport for NativeTransport {
    fn send(&mut self, packet: &[u8]) -> Result<(), String> {
        if packet != request() {
            return Err(UNAVAILABLE.into());
        }
        self.feature.send(packet, 250)
    }

    fn receive(&mut self, timeout_ms: u32) -> Option<Vec<u8>> {
        self.input.read_report(timeout_ms)
    }
}

fn read_with(t: &Target, transport: &mut impl Transport) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::AtkHoltek || !capacities(i) || device_instance(i).is_none() {
        return Err(UNAVAILABLE.into());
    }
    // A bounded pre-query drain keeps already queued status/config replies from
    // becoming this query's result. If the queue stays busy, send nothing.
    let mut drained = false;
    for _ in 0..8 {
        if transport.receive(0).is_none() {
            drained = true;
            break;
        }
    }
    if !drained {
        return Err(UNAVAILABLE.into());
    }
    if let Err(error) = transport.send(&request()) {
        return Err(error);
    }
    let deadline = Instant::now() + Duration::from_millis(900);
    for _ in 0..MAX_READS {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let Some(frame) = transport.receive(left.as_millis().max(1) as u32) else {
            break;
        };
        let Some(state) = reply(&frame) else {
            continue;
        };
        let battery = match state {
            Reply::Battery { percent, charging } => {
                Some(Battery::reading(Some(percent), Some(charging)))
            }
            Reply::NoLink => None,
        };
        let mut target = t.clone();
        target.verified_identity = true;
        return Ok(Snapshot {
            target,
            battery_at: battery.as_ref().map(|_| Instant::now()),
            battery,
            battery_unavailable: state == Reply::NoLink,
            connected: state != Reply::NoLink,
        });
    }
    Err(UNAVAILABLE.into())
}

impl DeviceBackend for AtkHoltek {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(select_with(interfaces, usb_parent, |i| proven(api, i))
            .into_iter()
            .map(|(i, parent)| target(i, &parent))
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        if t.backend != BackendId::AtkHoltek {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
        let candidates = select_with(&interfaces, usb_parent, |i| proven(api, i));
        let (i, parent) = candidates
            .into_iter()
            .find(|(i, _)| i.path.eq_ignore_ascii_case(&t.interface.path))
            .ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&parent);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let current = target(i, &parent);
        if current.key != t.key {
            return Err(UNAVAILABLE.into());
        }
        read_with(&current, &mut NativeTransport::open(i)?)
    }
}
