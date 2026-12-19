//! Razer 90-byte protocol over Windows Feature Reports (report ID + payload).
use super::*;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub struct Razer;
const LENGTH: usize = 91;
const TRANSACTIONS: [u8; 4] = [0xff, 0x1f, 0x3f, 0x9f];

fn battery_only_interface(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x1532
        && razer_capabilities::battery_protocol(interface.product_id).is_some()
        && interface.feature_len == 0
        && interface.usage_page == 1
        && interface.usage == 2
        && primary_interface(interface)
}

// Match the reviewed primary USB fallback without accepting malformed IDs.
fn primary_interface(interface: &HidInterface) -> bool {
    let path = interface.path.to_ascii_lowercase();
    let Some(hardware_id) = path.split('#').nth(1) else {
        return false;
    };
    let fields: Vec<_> = hardware_id.split('&').collect();
    [
        ("vid_", format!("vid_{:04x}", interface.vendor_id)),
        ("pid_", format!("pid_{:04x}", interface.product_id)),
        ("mi_", "mi_00".into()),
    ]
    .iter()
    .all(|(prefix, expected)| {
        let actual: Vec<_> = fields
            .iter()
            .copied()
            .filter(|field| field.starts_with(prefix))
            .collect();
        actual == [expected.as_str()]
    })
}

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x1532
        // Mouse Dock Chroma implements the lighting protocol but has no battery.
        && i.product_id != 0x007e
        && (i.feature_len == LENGTH as u16
            || battery_only_interface(i)
            || i.feature_len == 0
                && i.usage_page == 1
                && i.usage == 2
                && (!matches!(i.product_id, 0x00a6 | 0x00b7) || primary_interface(i))
                && razer_capabilities::has_mouse_fallback(i.product_id))
}

// Keep the Windows instance and USB interface; only sibling collection suffixes are removed.
pub(super) fn collection_group(i: &HidInterface) -> String {
    super::channel::collection_group(i)
}

fn packet(tx: u8, class: u8, command: u8, length: u8, data: &[u8]) -> [u8; LENGTH] {
    let mut p = [0; LENGTH];
    p[2] = tx;
    p[6] = length;
    p[7] = class;
    p[8] = command;
    p[9..9 + data.len()].copy_from_slice(data);
    p[89] = checksum(&p);
    p
}
fn checksum(p: &[u8]) -> u8 {
    p[3..89].iter().fold(0, |value, byte| value ^ byte)
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Waiting,
    Rejected(u8),
    Data(Vec<u8>),
}
fn parse(p: &[u8], request: &[u8], minimum: usize) -> Option<Reply> {
    if p.len() != LENGTH
        || p[0] != 0
        || p[2] != request[2]
        || p[3..6] != [0, 0, 0]
        || p[7..9] != request[7..9]
        || p[6] > 80
        || p[89] != checksum(p)
        || p[90] != 0
    {
        return None;
    }
    match p[1] {
        0 | 1 => Some(Reply::Waiting),
        2 if usize::from(p[6]) >= minimum => {
            Some(Reply::Data(p[9..9 + usize::from(p[6])].to_vec()))
        }
        3..=5 => Some(Reply::Rejected(p[1])),
        _ => None,
    }
}

trait Channel {
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String>;
    fn receive(&mut self, timeout: u32) -> Result<Vec<u8>, String>;
    fn pause(&self, _: u64) {}
}
impl Channel for feature::FeatureChannel {
    fn send(&mut self, p: &[u8], timeout: u32) -> Result<(), String> {
        self.send(p, timeout)
    }
    fn receive(&mut self, timeout: u32) -> Result<Vec<u8>, String> {
        self.receive(0, timeout)
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    NoReply,
    Rejected(u8),
}
struct Session<C> {
    channel: C,
    interface: HidInterface,
    transactions: BTreeMap<(u8, u8), u8>,
}
impl<C: Channel> Session<C> {
    fn new(channel: C, interface: &HidInterface) -> Self {
        Self {
            channel,
            interface: interface.clone(),
            transactions: BTreeMap::new(),
        }
    }
    fn exchange(&mut self, p: &[u8], minimum: usize) -> Result<Vec<u8>, Failure> {
        let started = Instant::now();
        let exact_payload = battery_only_interface(&self.interface);
        // Viper Ultimate shares its Feature mailbox with Synapse. A stale reply
        // can replace our read; reissue only these two idempotent battery queries.
        // Keep settings writes and other models on the existing single-send path.
        let retry_battery = self.interface.vendor_id == 0x1532
            && self.interface.product_id == 0x007b
            && self.interface.feature_len == LENGTH as u16
            && p[7] == 7
            && matches!(p[8], 0x80 | 0x84);
        let result = (|| {
            let mut send = true;
            let mut failure = Failure::NoReply;
            for attempt in 0..if retry_battery { 8 } else { 5 } {
                let Some(left) = Duration::from_millis(600).checked_sub(started.elapsed()) else {
                    break;
                };
                if send {
                    self.channel
                        .send(p, left.as_millis().clamp(1, 150) as u32)
                        .map_err(|_| Failure::NoReply)?;
                }
                send = retry_battery;
                self.channel.pause(if attempt == 0 {
                    if retry_battery { 15 } else { 60 }
                } else {
                    40
                });
                let Some(left) = Duration::from_millis(600).checked_sub(started.elapsed()) else {
                    break;
                };
                let response = match self.channel.receive(left.as_millis().clamp(1, 150) as u32) {
                    Ok(response) => response,
                    Err(_) => continue,
                };
                match parse(&response, p, minimum) {
                    Some(Reply::Data(data)) if !exact_payload || data.len() == minimum => {
                        return Ok(data);
                    }
                    // A matching busy response is still being processed: GET only.
                    Some(Reply::Waiting) if response[1] == 1 => send = false,
                    Some(Reply::Rejected(4)) if retry_battery => failure = Failure::Rejected(4),
                    Some(Reply::Rejected(status)) => return Err(Failure::Rejected(status)),
                    _ => {}
                }
            }
            Err(failure)
        })();
        result
    }
    fn query(
        &mut self,
        class: u8,
        command: u8,
        length: u8,
        data: &[u8],
        minimum: usize,
    ) -> Result<Vec<u8>, Failure> {
        let cached = self.transactions.get(&(class, command)).copied();
        let ids: Vec<_> = cached
            .into_iter()
            .chain(TRANSACTIONS.into_iter().filter(|id| Some(*id) != cached))
            .collect();
        for tx in ids {
            match self.exchange(&packet(tx, class, command, length, data), minimum) {
                Ok(data) => {
                    self.transactions.insert((class, command), tx);
                    return Ok(data);
                }
                Err(Failure::Rejected(5)) => return Err(Failure::Rejected(5)),
                // Failure/timeout does not become a persistent negative capability cache.
                Err(_) => {}
            }
        }
        Err(Failure::NoReply)
    }
    fn battery(&mut self) -> Option<(Battery, Instant)> {
        let data = self.battery_query(0x80).ok()?;
        let measured = Instant::now();
        let charging = if razer_capabilities::battery_protocol(self.interface.product_id)
            .is_some_and(|profile| !profile.charging_query)
        {
            None
        } else {
            self.battery_query(0x84)
                .ok()
                .and_then(|data| match data[1] {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                })
        };
        Some((Battery::reading(Some(percent(data[1])), charging), measured))
    }
    fn battery_query(&mut self, command: u8) -> Result<Vec<u8>, Failure> {
        if let Some(profile) = razer_capabilities::battery_protocol(self.interface.product_id) {
            self.exchange(&packet(profile.transaction_id, 7, command, 2, &[]), 2)
        } else {
            self.query(7, command, 2, &[], 2)
        }
    }
    fn identity(&mut self) -> Option<String> {
        let data = self.query(0, 0x82, 22, &[], 22).ok()?;
        if data.len() != 22 {
            return None;
        }
        let end = data.iter().position(|v| *v == 0).unwrap_or(data.len());
        if data[end..].iter().any(|v| *v != 0) {
            return None;
        }
        let serial = &data[..end];
        if serial.len() < 6
            || !serial
                .iter()
                .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'-' | b'_'))
            || serial.iter().all(|v| *v == serial[0])
        {
            return None;
        }
        let serial = std::str::from_utf8(serial).ok()?;
        if ["unknown", "default", "serial", "1234567890", "000000000000"]
            .iter()
            .any(|v| serial.eq_ignore_ascii_case(v))
        {
            return None;
        }
        Some(crate::device::stable_key(&format!(
            "Razer:{}:{serial}",
            collection_group(&self.interface)
        )))
    }
    fn read_snapshot(&mut self, target: &Target) -> Result<Snapshot, String> {
        let mut target = target.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        if battery_only_interface(&self.interface) {
            let (battery, battery_at) = self
                .battery()
                .ok_or_else(|| crate::i18n::translate("Razer 设备无有效应答").to_owned())?;
            target.family = DeviceFamily::Mouse;
            return Ok(Snapshot::measured(target, battery, battery_at));
        }
        if let Some(key) = self.identity() {
            target.key = key;
            target.verified_identity = true;
        }
        let (battery, measured) = self
            .battery()
            .ok_or_else(|| crate::i18n::translate("Razer 设备无有效应答").to_owned())?;
        if target.verified_identity && self.identity().as_ref() != Some(&target.key) {
            return Err("设备身份已变化，请刷新后重试".into());
        }
        Ok(Snapshot::measured(target, battery, measured))
    }
}
fn percent(raw: u8) -> u8 {
    ((u16::from(raw) * 100 + 127) / 255) as u8
}
fn discover_targets(interfaces: &[HidInterface]) -> Vec<Target> {
    discover_targets_with_parents(interfaces, super::standard::physical_usb_parent)
}

fn discover_targets_with_parents(
    interfaces: &[HidInterface],
    mut physical_parent: impl FnMut(&HidInterface) -> Option<String>,
) -> Vec<Target> {
    let candidates: Vec<_> = interfaces.iter().filter(|i| control(i)).collect();
    let advertised_parents: std::collections::BTreeSet<_> = if candidates
        .iter()
        .any(|i| matches!(i.product_id, 0x00a6 | 0x00b7) && i.feature_len == 0)
    {
        candidates
            .iter()
            .filter(|i| matches!(i.product_id, 0x00a6 | 0x00b7) && i.feature_len == LENGTH as u16)
            .filter_map(|i| physical_parent(i).map(|parent| (i.product_id, parent)))
            .collect()
    } else {
        Default::default()
    };
    // Probe all matching collections; a silent collection cannot permanently hide its sibling.
    let mut targets: Vec<_> = candidates
        .into_iter()
        // Viper V2 Pro (#40) 与 DeathAdder V3 Pro (#85) 的普通鼠标输入接口无 91 字节 Feature 能力，
        // 若同一物理 USB 父设备已声明 91 字节 Feature 集合则过滤掉该冗余鼠标集合。
        .filter(|i| {
            !matches!(i.product_id, 0x00a6 | 0x00b7)
                || i.feature_len != 0
                || advertised_parents.is_empty()
                || physical_parent(i)
                    .is_none_or(|parent| !advertised_parents.contains(&(i.product_id, parent)))
        })
        .map(|i| {
            let mut target = Target::new(BackendId::Razer, i, 0);
            if battery_only_interface(i) {
                target.family = DeviceFamily::Mouse;
                if target.name.is_empty() {
                    target.name = razer_capabilities::battery_protocol(i.product_id)
                        .unwrap()
                        .name
                        .into();
                }
            } else {
                target.family = crate::device::family_of(&i.product);
                if target.name.is_empty() {
                    target.name = "Razer".into();
                }
            }
            target
        })
        .collect();
    // A descriptor-backed channel wins over an unadvertised sibling. Existing
    // same_channel handling still retries a sibling if that channel fails.
    targets.sort_by_key(|target| target.interface.feature_len == 0);
    targets
}

impl DeviceBackend for Razer {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_targets(interfaces))
    }
    fn read(&self, _: &HidApi, target: &Target) -> Result<Snapshot, String> {
        if !control(&target.interface) {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let lock = channel::lock(&collection_group(&target.interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session::new(
            feature::FeatureChannel::open_with_length(&target.interface, LENGTH)?,
            &target.interface,
        );
        s.read_snapshot(target)
    }
}
