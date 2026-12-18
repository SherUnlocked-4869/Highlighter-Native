//! Razer 90-byte protocol over Windows Feature Reports (report ID + payload).
//! Capability data, live unit identity and complete readback gate settings writes.
use super::razer_capabilities::{self, Capabilities, RateEncoding};
use super::*;
use crate::device::{DpiStage, PollingRate, StageContext};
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
                && razer_capabilities::for_product(i.product_id).is_some())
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
                    if retry_battery {
                        15
                    } else {
                        60
                    }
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
        trace::record(
            &self.interface,
            BackendId::Razer,
            if p[8] & 0x80 != 0 { "query" } else { "set" },
            u16::from(p[7]),
            p[8],
            LENGTH,
            if result.is_ok() { LENGTH } else { 0 },
            started,
            match &result {
                Ok(_) => trace::Outcome::Ok,
                Err(Failure::NoReply) => trace::Outcome::NoReply,
                Err(Failure::Rejected(status)) => trace::Outcome::Rejected(u32::from(*status)),
            },
        );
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
        Some((
            Battery {
                estimated_percent: None,
                percent: Some(percent(data[1])),
                charging,
                voltage_mv: None,
                approximate: false,
                level: None,
            },
            measured,
        ))
    }
    fn battery_query(&mut self, command: u8) -> Result<Vec<u8>, Failure> {
        if let Some(profile) = razer_capabilities::battery_protocol(self.interface.product_id) {
            self.exchange(&packet(profile.transaction_id, 7, command, 2, &[]), 2)
        } else {
            self.query(7, command, 2, &[], 2)
        }
    }
    fn dpi(&mut self) -> Dpi {
        let mut dpi = Dpi::default();
        let caps = razer_capabilities::for_product(self.interface.product_id);
        let storage = caps.map_or(0, |c| c.dpi_storage);
        if let Some(r) = self.current_dpi(storage) {
            if let Some((x, y)) = axes(&r[1..5]) {
                dpi.current = Some(x);
                dpi.current_y = Some(y);
            }
        }
        // Only a confirmed mouse DPI reply authorizes a stage-table query.
        if dpi.current.is_some() {
            if let Some(table) = self.table(caps.map_or(1, |c| c.stage_storage)) {
                table.populate(&mut dpi);
            }
        }
        dpi
    }
    fn current_dpi(&mut self, storage: u8) -> Option<Vec<u8>> {
        self.query(4, 0x85, 7, &[storage], 7)
            .ok()
            .filter(|r| r.len() == 7 && r[0] <= 1 && axes(&r[1..5]).is_some())
            .map(|mut r| {
                r[0] = storage;
                r
            })
    }
    fn table(&mut self, storage: u8) -> Option<StageTable> {
        StageTable::decode(self.query(4, 0x86, 38, &[storage], 38).ok()?, storage)
    }
    fn rate(&mut self) -> PollingRate {
        let known = razer_capabilities::for_product(self.interface.product_id);
        let current = if let Some(caps) = known {
            self.rate_value(caps.rate)
        } else {
            match self.query(0, 0xc0, 2, &[0], 2) {
                Ok(r) => decode_rate(RateEncoding::Extended { commit: false }, &r),
                Err(Failure::Rejected(5)) => self
                    .query(0, 0x85, 1, &[], 1)
                    .ok()
                    .and_then(|r| decode_rate(RateEncoding::Legacy, &r)),
                _ => None,
            }
        };
        // A current-rate code is not a capability list; keep settings unavailable.
        PollingRate {
            current,
            ..Default::default()
        }
    }
    fn rate_value(&mut self, encoding: RateEncoding) -> Option<u16> {
        let (cmd, len) = match encoding {
            RateEncoding::Legacy => (0x85, 1),
            _ => (0xc0, 2),
        };
        self.query(0, cmd, len, &[], usize::from(len))
            .ok()
            .and_then(|r| decode_rate(encoding, &r))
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
    fn normal_mode(&mut self) -> bool {
        self.query(0, 0x84, 2, &[], 2).is_ok_and(|r| r == [0, 0])
    }

    fn read_snapshot_with_detail(
        &mut self,
        target: &Target,
        detail: bool,
    ) -> Result<Snapshot, String> {
        let mut target = target.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        if battery_only_interface(&self.interface) {
            let (battery, battery_at) = self
                .battery()
                .ok_or_else(|| crate::i18n::translate("Razer 设备无有效应答").to_owned())?;
            target.family = DeviceFamily::Mouse;
            return Ok(Snapshot {
                target,
                battery: Some(battery),
                battery_unavailable: false,
                battery_at: Some(battery_at),
                dpi: Dpi::default(),
                polling_rate: PollingRate::default(),
                sensor_mode: Default::default(),
                connected: true,
            });
        }
        if let Some(key) = self.identity() {
            target.key = key;
            target.verified_identity = true;
        }
        let (battery, battery_at) = match self.battery() {
            Some((battery, at)) => (Some(battery), Some(at)),
            None => (None, None),
        };
        let mut dpi = if detail { self.dpi() } else { Dpi::default() };
        let mut polling_rate = if dpi.current.is_some() {
            target.family = DeviceFamily::Mouse;
            self.rate()
        } else {
            PollingRate::default()
        };
        if battery.is_none() && dpi.current.is_none() {
            return Err(crate::i18n::translate("Razer 设备无有效应答").into());
        }
        if target.verified_identity {
            if let Some(caps) = razer_capabilities::for_product(target.hid()?.product_id)
                .filter(|_| detail && self.normal_mode())
            {
                dpi.values = (100..=caps.max_dpi).collect();
                dpi.write_effect = Some(if caps.dpi_storage == 0 {
                    crate::device::DpiWriteEffect::Current
                } else {
                    crate::device::DpiWriteEffect::Stored
                });
                dpi.writable = dpi.current.is_some() && dpi.current == dpi.current_y;
                dpi.stage_editable = !dpi.stages.is_empty()
                    && dpi.stages.iter().all(|stage| {
                        (100..=caps.max_dpi).contains(&stage.value)
                            && dpi
                                .stage_y
                                .get(&stage.index)
                                .is_some_and(|y| (100..=caps.max_dpi).contains(y))
                    });
                dpi.stage_writable = dpi.stage_editable;
                if polling_rate
                    .current
                    .is_some_and(|hz| caps.rates.contains(&hz))
                {
                    polling_rate.values = caps.rates.to_vec();
                    polling_rate.writable = true;
                }
            }
            if self.identity().as_ref() != Some(&target.key) {
                return Err("设备身份已变化，请刷新后重试".into());
            }
        }
        Ok(Snapshot {
            target,
            battery,
            battery_unavailable: false,
            battery_at,
            dpi,
            polling_rate,
            sensor_mode: Default::default(),
            connected: true,
        })
    }
}
fn percent(raw: u8) -> u8 {
    ((u16::from(raw) * 100 + 127) / 255) as u8
}
fn axes(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() != 4 {
        return None;
    }
    let x = u16::from_be_bytes([bytes[0], bytes[1]]);
    let y = u16::from_be_bytes([bytes[2], bytes[3]]);
    (x != 0 && y != 0 && x != u16::MAX && y != u16::MAX).then_some((x, y))
}
fn decode_rate(encoding: RateEncoding, r: &[u8]) -> Option<u16> {
    match encoding {
        RateEncoding::Legacy if r.len() == 1 => match r[0] {
            1 => Some(1000),
            2 => Some(500),
            8 => Some(125),
            _ => None,
        },
        RateEncoding::Extended { .. } if r.len() == 2 && r[0] <= 1 => match r[1] {
            1 => Some(8000),
            2 => Some(4000),
            4 => Some(2000),
            8 => Some(1000),
            16 => Some(500),
            32 => Some(250),
            64 => Some(125),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StageTable {
    raw: Vec<u8>,
    storage: u8,
}
impl StageTable {
    fn decode(raw: Vec<u8>, storage: u8) -> Option<Self> {
        // Real captures return 0 here even when the caller selected persistent storage.
        // Keep the request selector separately; this field is not a profile identity.
        if raw.len() != 38
            || raw[0] > 1
            || storage > 1
            || !(1..=5).contains(&raw[2])
            || !(1..=raw[2]).contains(&raw[1])
        {
            return None;
        }
        let base = raw[3];
        if base > 1 {
            return None;
        }
        for (index, row) in raw[3..3 + usize::from(raw[2]) * 7]
            .as_chunks::<7>()
            .0
            .iter()
            .enumerate()
        {
            if row[0] != index as u8 + base || axes(&row[1..5]).is_none() {
                return None;
            }
        }
        Some(Self { raw, storage })
    }
    fn axes(&self, index: u8) -> Option<(u16, u16)> {
        if index >= self.raw[2] {
            return None;
        }
        let offset = 4 + usize::from(index) * 7;
        axes(&self.raw[offset..offset + 4])
    }
    fn stages(&self) -> Vec<DpiStage> {
        (0..self.raw[2])
            .map(|index| DpiStage {
                index,
                value: self.axes(index).unwrap().0,
            })
            .collect()
    }
    fn token(&self) -> u64 {
        std::iter::once(&self.storage)
            .chain(self.raw.iter())
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
            })
    }

    fn populate(&self, dpi: &mut Dpi) {
        dpi.stages = self.stages();
        dpi.active_stage = Some(self.raw[1] - 1);
        dpi.stage_y = (0..self.raw[2])
            .map(|i| (i, self.axes(i).unwrap().1))
            .collect();
        dpi.configuration_token = Some(self.token());
    }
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
    targets.sort_by_key(|target| target.hid().map_or(true, |i| i.feature_len == 0));
    targets
}

impl DeviceBackend for Razer {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_targets(interfaces))
    }
    fn read(&self, _: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        if !control(target.hid()?) {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let lock = channel::lock(&collection_group(target.hid()?));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session::new(
            feature::FeatureChannel::open_with_length(target.hid()?, LENGTH)?,
            target.hid()?,
        );
        s.read_snapshot_with_detail(target, detail)
    }
}

fn with_session(
    target: &Target,
    f: impl FnOnce(&mut Session<feature::FeatureChannel>) -> Result<(), String>,
) -> Result<(), String> {
    if !control(target.hid()?) {
        return Err(crate::tr!("设备通信数据格式异常").into());
    }
    let lock = channel::lock(&collection_group(target.hid()?));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::new(
        feature::FeatureChannel::open_with_length(target.hid()?, LENGTH)?,
        target.hid()?,
    ))
}
