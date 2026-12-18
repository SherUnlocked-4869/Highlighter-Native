//! SC380 PRO receiver. Other AULA mice and keyboards use different protocols.
//! Model/transport evidence and unverified hardware limits: docs/PROTOCOLS.md.
use super::feature::FeatureChannel;
use super::*;
use crate::device::{DpiStage, PollingRate, StageContext};
use std::time::{Duration, Instant};

pub struct Aula;
const LENGTH: usize = 520;
const MODEL: [u8; 6] = [4, 0, 0, 0, 0, 0x2e];
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const CHANGED: &str = "设备档位或配置已变化，请刷新后重试";
type Packet = [u8; LENGTH];

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x258a && i.product_id == 0x0138 && i.usage_page == 0xff02 && i.usage == 2
}
fn control(i: &HidInterface) -> bool {
    management(i) && i.feature_len == LENGTH as u16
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
            .is_some_and(|d| d.feature_reports(i, LENGTH as u16, &[9], &[9]))
}
fn candidate(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Aula, i, 0);
    t.name = "2.4G Mouse".into();
    t.family = DeviceFamily::Mouse;
    t
}
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |s, b| s.wrapping_add(*b))
}
fn request(command: u8) -> Option<Packet> {
    let (argument, length): (u8, u16) = match command {
        5 => (1, 6),
        7 => (0, 1),
        9 => (1, 1),
        0x44 => (0, 400),
        _ => return None,
    };
    let mut p = [0; LENGTH];
    p[0] = 9;
    p[2] = command;
    p[3] = argument;
    p[4] = 1;
    p[6..8].copy_from_slice(&length.to_le_bytes());
    p[1] = sum(&p[2..]);
    Some(p)
}
fn reply<'a>(r: &'a [u8], p: &Packet) -> Option<&'a [u8]> {
    let end = 8 + usize::from(u16::from_le_bytes([p[6], p[7]]));
    if r.len() != LENGTH || r[0] != 9 || r[2..8] != p[2..8] || r[..end] == p[..end] {
        return None;
    }
    // Short replies retain the query's header checksum; only settings replies
    // include the data in the sum. Unused trailing bytes prove neither freshness
    // nor a real zero battery/offline response.
    let checksum = if p[2] == 0x44 { sum(&r[2..end]) } else { p[1] };
    (r[1] == checksum).then_some(&r[8..end])
}
fn battery(value: u8) -> Option<Battery> {
    // A zero payload cannot be distinguished from an echoed query on this path.
    (1..=100).contains(&value).then_some(Battery {
        percent: Some(value),
        estimated_percent: None,
        charging: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Config([u8; 400]);
impl Config {
    fn decode(data: &[u8]) -> Option<Self> {
        let c = Self(data.try_into().ok()?);
        let count = c.count();
        let active = c.0[3] >> 4;
        if c.0[0] != 0x64
            || c.0[1] & 0x1f != 0x18
            || !(1..=6).contains(&count)
            || active == 0
            || active > count
            || c.rate().current.is_none()
        {
            return None;
        }
        for n in 0..count {
            c.axes(n)?;
        }
        Some(c)
    }
    fn count(&self) -> u8 {
        self.0[3] & 0xf
    }
    fn active(&self) -> u8 {
        (self.0[3] >> 4) - 1
    }
    fn axes(&self, index: u8) -> Option<(u16, u16)> {
        if index >= self.count() {
            return None;
        }
        let read = |base: usize| {
            let offset = base + usize::from(index) * 2;
            let word = u16::from_le_bytes([self.0[offset], self.0[offset + 1]]);
            (word < 120).then(|| (word + 1) * 100)
        };
        Some((read(7)?, read(27)?))
    }
    fn token(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in MODEL.iter().chain(&self.0) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h
    }
    fn dpi(&self) -> Dpi {
        let mut d = Dpi {
            active_stage: Some(self.active()),
            stage_writable: true,
            configuration_token: Some(self.token()),
            ..Default::default()
        };
        for index in 0..self.count() {
            if let Some((x, y)) = self.axes(index) {
                d.stages.push(DpiStage { index, value: x });
                d.stage_y.insert(index, y);
                if index == self.active() {
                    d.current = Some(x);
                    d.current_y = Some(y);
                }
            }
        }
        d
    }
    fn rate(&self) -> PollingRate {
        let current = match self.0[2] & 0xf {
            1 => Some(125),
            2 => Some(250),
            3 => Some(500),
            4 => Some(1000),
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
        self.0.receive(9, 150)
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}
struct Session<C> {
    channel: C,
    interface: HidInterface,
    deadline: Instant,
}
impl<C: Channel> Session<C> {
    fn new(channel: C, i: &HidInterface) -> Self {
        Self {
            channel,
            interface: i.clone(),
            deadline: Instant::now() + Duration::from_millis(3500),
        }
    }
    fn renew(&mut self) {
        self.deadline = Instant::now() + Duration::from_millis(3500);
    }
    fn query(&mut self, command: u8) -> Option<Vec<u8>> {
        let p = request(command)?;
        let started = Instant::now();
        let mut bytes = 0;
        let result = (|| {
            if started >= self.deadline {
                return None;
            }
            self.channel.send(&p).ok()?;
            self.channel.pause(30);
            let r = self.channel.receive().ok()?;
            bytes = r.len();
            reply(&r, &p).map(<[u8]>::to_vec)
        })();
        trace::record(
            &self.interface,
            BackendId::Aula,
            "query",
            9,
            command,
            LENGTH,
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
    fn identify(&mut self) -> Option<()> {
        (self.query(5)? == MODEL).then_some(())
    }
    fn online(&mut self) -> Option<()> {
        (self.query(7)? == [1]).then_some(())
    }
    fn config(&mut self) -> Option<Config> {
        let c = Config::decode(&self.query(0x44)?)?;
        (self.query(0x44)? == c.0).then_some(c)
    }
    fn target(&self) -> Target {
        let mut t = candidate(&self.interface);
        t.key = crate::device::stable_key(&format!("{}:model:04000000002e", t.key));
        t.name = "AULA SC380 PRO".into();
        t.verified_identity = true;
        t
    }

    fn snapshot_with_detail(&mut self, detail: bool) -> Result<Snapshot, String> {
        self.identify().ok_or(UNAVAILABLE)?;
        self.online().ok_or(UNAVAILABLE)?;
        let battery = self.query(9).and_then(|r| battery(r[0]));
        let battery_at = battery.as_ref().map(|_| Instant::now());
        let config = detail.then(|| self.config()).flatten();
        self.identify().ok_or(CHANGED)?;
        self.online().ok_or(UNAVAILABLE)?;
        if battery.is_none() && config.is_none() {
            return Err(UNAVAILABLE.into());
        }
        Ok(Snapshot {
            target: self.target(),
            battery,
            battery_at,
            battery_unavailable: false,
            connected: true,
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
    if target.backend != BackendId::Aula || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::new(Transport(FeatureChannel::open(i)?), i))
}
impl DeviceBackend for Aula {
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
