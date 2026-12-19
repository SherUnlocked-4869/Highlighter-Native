//! SC380 PRO receiver. Other AULA mice and keyboards use different protocols.
//! Model/transport evidence and unverified hardware limits: docs/PROTOCOLS.md.
use super::feature::FeatureChannel;
use super::*;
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
    channel::unique_controls(interfaces, control, management, channel::collection_group)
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
    // Short replies retain the header checksum. Unused trailing bytes are not
    // evidence of freshness or an actual zero battery/offline response.
    (r[1] == p[1]).then_some(&r[8..end])
}
fn battery(value: u8) -> Option<Battery> {
    // A zero payload cannot be distinguished from an echoed query on this path.
    (1..=100)
        .contains(&value)
        .then_some(Battery::reported(value))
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
    fn query(&mut self, command: u8) -> Option<Vec<u8>> {
        let p = request(command)?;
        if Instant::now() >= self.deadline {
            return None;
        }
        self.channel.send(&p).ok()?;
        self.channel.pause(30);
        let r = self.channel.receive().ok()?;
        reply(&r, &p).map(<[u8]>::to_vec)
    }
    fn identify(&mut self) -> Option<()> {
        (self.query(5)? == MODEL).then_some(())
    }
    fn online(&mut self) -> Option<()> {
        (self.query(7)? == [1]).then_some(())
    }
    fn target(&self) -> Target {
        let mut t = candidate(&self.interface);
        t.key = crate::device::stable_key(&format!("{}:model:04000000002e", t.key));
        t.name = "AULA SC380 PRO".into();
        t.verified_identity = true;
        t
    }

    fn snapshot(&mut self) -> Result<Snapshot, String> {
        self.identify().ok_or(UNAVAILABLE)?;
        self.online().ok_or(UNAVAILABLE)?;
        let battery = self.query(9).and_then(|r| battery(r[0]));
        let battery_at = Instant::now();
        self.identify().ok_or(CHANGED)?;
        self.online().ok_or(UNAVAILABLE)?;
        Ok(Snapshot::measured(
            self.target(),
            battery.ok_or(UNAVAILABLE)?,
            battery_at,
        ))
    }
}

fn with_session<T>(
    api: &HidApi,
    target: &Target,
    f: impl FnOnce(&mut Session<Transport>) -> Result<T, String>,
) -> Result<T, String> {
    let i = &target.interface;
    if target.backend != BackendId::Aula || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::new(Transport(FeatureChannel::open(i)?), i))
}
impl DeviceBackend for Aula {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            candidate,
        ))
    }
    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        with_session(api, target, Session::snapshot)
    }
}
