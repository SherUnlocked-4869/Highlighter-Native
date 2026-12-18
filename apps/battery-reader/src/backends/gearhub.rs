//! AJ179 PRO on the GearHub relay. Host VID/PID identifies transport, not model.
use super::feature::FeatureChannel;
use super::*;
use crate::device::{DpiStage, PollingRate, StageContext};
use std::time::{Duration, Instant};

pub struct GearHub;
const LENGTH: u16 = 65;
const AJ179_PRO: u32 = 1851;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const CHANGED: &str = "设备档位或配置已变化，请刷新后重试";
type Block = [u8; 64];

fn wireless(i: &HidInterface) -> bool {
    i.product_id == 0x402d
}
fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3151
        && matches!(i.product_id, 0x4026 | 0x402d)
        && i.usage_page == 0xffff
        && i.usage == 2
}
fn control(i: &HidInterface) -> bool {
    management(i) && i.feature_len == LENGTH
}
fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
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
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.feature_reports(i, LENGTH, &[0], &[0]))
}
fn candidate(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::GearHub, i, 5);
    t.family = DeviceFamily::Mouse;
    t.name = "GearHub Mouse".into();
    t
}

fn checksum(p: &mut Block) {
    p[7] = 0xffu8.wrapping_sub(p[..7].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
}
fn request(command: u8, profile: u8) -> Option<Block> {
    if !matches!(command, 0x8f | 0xd3 | 0xd4) || profile >= 8 || command != 0xd4 && profile != 0 {
        return None;
    }
    let mut p = [0; 64];
    p[0] = command;
    p[1] = profile;
    checksum(&mut p);
    Some(p)
}
fn wire(block: &Block) -> [u8; 65] {
    let mut p = [0; 65];
    p[1..].copy_from_slice(block);
    p
}
fn payload(r: &[u8]) -> Option<Block> {
    // Windows includes the zero report-ID byte; do not shift a raw/short frame.
    if r.len() != 65 || r[0] != 0 {
        return None;
    }
    r[1..].try_into().ok()
}
fn reply(r: Block, p: &Block) -> Option<Block> {
    // Reply byte 7 is not a checksum of the returned data. Do not invent one.
    (r[0] == p[0] && r != *p).then_some(r)
}
fn identity(r: &Block) -> Option<u32> {
    if r[0] != 0x8f {
        return None;
    }
    let id = u32::from_le_bytes(r[1..5].try_into().ok()?);
    (!matches!(id, 0 | u32::MAX)).then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Status {
    online: bool,
    percent: Option<u8>,
    can_read: bool,
    can_send: bool,
}
impl Status {
    fn decode(r: &Block) -> Option<Self> {
        if [0, 3, 4, 5].iter().any(|n| r[*n] > 1) || r[..6].iter().all(|b| *b == 0) {
            return None;
        }
        let online = r[4] == 0;
        if online && r[2] > 100 {
            return None;
        }
        Some(Self {
            online,
            percent: online.then_some(r[2]),
            can_read: r[0] == 1,
            can_send: r[5] == 1,
        })
    }
    fn battery(self) -> Option<Battery> {
        self.percent.map(|percent| Battery {
            percent: Some(percent),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        })
    }
}

fn profile(options: &Block) -> Option<u8> {
    (options[0] == 0xd3 && options[8] < 8).then_some(options[8])
}
fn stages(raw: &Block, id: u32, bank: u8) -> Option<Dpi> {
    if id != AJ179_PRO
        || bank >= 8
        || raw[0] != 0xd4
        || raw[1] != bank
        || !(1..=8).contains(&raw[3])
        || raw[2] >= raw[3]
    {
        return None;
    }
    let mut d = Dpi {
        profile: Some(u16::from(bank)),
        active_stage: Some(raw[2]),
        ..Default::default()
    };
    for n in 0..raw[3] {
        let offset = usize::from(n) * 2;
        let x = u16::from_le_bytes([raw[8 + offset], raw[9 + offset]]);
        let y = u16::from_le_bytes([raw[24 + offset], raw[25 + offset]]);
        // The official layout marks each all-zero pair disabled independently.
        if x == 0 && y == 0 {
            continue;
        }
        if [x, y]
            .iter()
            .any(|v| !(50..=32000).contains(v) || v % 50 != 0)
        {
            return None;
        }
        d.stages.push(DpiStage { index: n, value: x });
        d.stage_y.insert(n, y);
        if n == raw[2] {
            d.current = Some(x);
            d.current_y = Some(y);
        }
    }
    d.current.map(|_| d)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Config {
    id: u32,
    options: Block,
    raw: Block,
}
impl Config {
    fn new(id: u32, options: Block, raw: Block) -> Option<Self> {
        stages(&raw, id, profile(&options)?)?;
        Some(Self { id, options, raw })
    }
    fn token(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in self
            .id
            .to_le_bytes()
            .iter()
            .chain(&self.options)
            .chain(&self.raw)
        {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h
    }
    fn dpi(&self) -> Dpi {
        let mut d = stages(&self.raw, self.id, self.options[8]).unwrap_or_default();
        d.configuration_token = Some(self.token());
        // Current vendor catalog extends to 32000; published hardware write
        // evidence only covers 26000. Preserve higher valid readings as read-only.
        d.stage_writable = self.id == AJ179_PRO
            && d.stages.iter().all(|s| s.value <= 26000)
            && d.stage_y.values().all(|v| *v <= 26000);
        d
    }
    fn rate(&self) -> PollingRate {
        let current = match self.options[9] {
            1 => Some(1000),
            2 => Some(500),
            4 => Some(250),
            8 => Some(125),
            129 => Some(8000),
            130 => Some(4000),
            132 => Some(2000),
            _ => None,
        };
        PollingRate {
            current,
            ..Default::default()
        }
    }
}

trait Channel {
    fn send(&mut self, p: &[u8]) -> Result<(), String>;
    fn receive(&mut self) -> Result<Vec<u8>, String>;
    fn pause(&self, _ms: u64) {}
}
struct Transport(FeatureChannel);
impl Channel for Transport {
    fn send(&mut self, p: &[u8]) -> Result<(), String> {
        self.0.send(p, 150)
    }
    fn receive(&mut self) -> Result<Vec<u8>, String> {
        self.0.receive(0, 150)
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}
struct Session<C> {
    channel: C,
    interface: HidInterface,
    selected: bool,
}
impl<C: Channel> Session<C> {
    fn raw(&mut self, command: u8, argument: u8) -> Result<(), String> {
        let mut p = [0; 64];
        p[0] = command;
        p[1] = argument;
        self.channel.send(&wire(&p))
    }
    fn status(&mut self) -> Option<Status> {
        if !wireless(&self.interface) {
            return None;
        }
        let started = Instant::now();
        let mut bytes = 0;
        let result = (|| {
            self.raw(0xf7, 0).ok()?;
            self.channel.pause(10);
            let r = self.channel.receive().ok()?;
            bytes = r.len();
            Status::decode(&payload(&r)?)
        })();
        trace::record(
            &self.interface,
            BackendId::GearHub,
            "status",
            0,
            0xf7,
            65,
            bytes,
            started,
            if result.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        result
    }
    fn select(&mut self) -> Option<()> {
        if wireless(&self.interface) && !self.selected {
            self.raw(0xf6, 5).ok()?;
            self.channel.pause(50);
            self.selected = true;
        }
        Some(())
    }
    fn ready(&mut self, reading: bool) -> Option<()> {
        if !wireless(&self.interface) {
            return Some(());
        }
        let deadline = Instant::now() + Duration::from_millis(2200);
        for _ in 0..8 {
            if Instant::now() >= deadline {
                break;
            }
            self.channel.pause(100);
            let status = self.status()?;
            if !status.online {
                return None;
            }
            if if reading {
                status.can_read
            } else {
                status.can_send
            } {
                return Some(());
            }
        }
        None
    }
    fn query(&mut self, command: u8, bank: u8) -> Option<Block> {
        let p = request(command, bank)?;
        let started = Instant::now();
        let mut bytes = 0;
        let result = (|| {
            self.select()?;
            self.ready(false)?;
            self.channel.send(&wire(&p)).ok()?;
            self.ready(true)?;
            if wireless(&self.interface) {
                self.raw(0xfc, 0).ok()?;
            }
            self.channel.pause(10);
            let r = self.channel.receive().ok()?;
            bytes = r.len();
            reply(payload(&r)?, &p)
        })();
        trace::record(
            &self.interface,
            BackendId::GearHub,
            "query",
            0,
            command,
            65,
            bytes,
            started,
            if result.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        result
    }
    fn id(&mut self) -> Option<u32> {
        identity(&self.query(0x8f, 0)?)
    }
    fn config(&mut self, id: u32) -> Option<Config> {
        if id != AJ179_PRO {
            return None;
        }
        let options = self.query(0xd3, 0)?;
        let bank = profile(&options)?;
        let config = Config::new(id, options, self.query(0xd4, bank)?)?;
        if self.query(0xd4, bank)? != config.raw || self.query(0xd3, 0)? != options {
            return None;
        }
        Some(config)
    }
    fn target(&self, id: Option<u32>) -> Target {
        let mut t = candidate(&self.interface);
        if let Some(id) = id {
            t.key = crate::device::stable_key(&format!("{}:mouse:{id}", t.key));
            t.verified_identity = true;
            if id == AJ179_PRO {
                t.name = "AJAZZ AJ179 PRO".into();
            }
        }
        t
    }
    fn offline(&self, id: Option<u32>) -> Snapshot {
        Snapshot {
            target: self.target(id),
            connected: false,
            battery: None,
            battery_at: None,
            battery_unavailable: true,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        }
    }

    fn snapshot_with_detail(&mut self, detail: bool) -> Result<Snapshot, String> {
        let is_wireless = wireless(&self.interface);
        if is_wireless && !self.status().ok_or(UNAVAILABLE)?.online {
            return Ok(self.offline(None));
        }
        let id = self.id().ok_or(UNAVAILABLE)?;
        let config = detail.then(|| self.config(id)).flatten();
        if self.id() != Some(id) {
            return Err(CHANGED.into());
        }
        let (battery, battery_at) = if is_wireless {
            let status = self.status().ok_or(UNAVAILABLE)?;
            if !status.online {
                return Ok(self.offline(Some(id)));
            }
            (status.battery(), Some(Instant::now()))
        } else {
            (None, None)
        };
        Ok(Snapshot {
            target: self.target(Some(id)),
            connected: true,
            battery,
            battery_at,
            battery_unavailable: !is_wireless,
            dpi: config.as_ref().map_or_else(Dpi::default, Config::dpi),
            polling_rate: config
                .as_ref()
                .map_or_else(PollingRate::default, Config::rate),
            sensor_mode: Default::default(),
        })
    }
}

fn with_session<T>(
    api: &HidApi,
    target: &Target,
    f: impl FnOnce(&mut Session<Transport>) -> Result<T, String>,
) -> Result<T, String> {
    let i = target.hid()?;
    if target.backend != BackendId::GearHub || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session {
        channel: Transport(FeatureChannel::open(i)?),
        interface: i.clone(),
        selected: false,
    })
}
impl DeviceBackend for GearHub {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(candidate)
            .collect())
    }
    fn read(&self, api: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        with_session(api, target, |s| s.snapshot_with_detail(detail))
    }
}
