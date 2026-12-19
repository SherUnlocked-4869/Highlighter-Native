//! AJ179 PRO on the GearHub relay. Host VID/PID identifies transport, not model.
use super::feature::FeatureChannel;
use super::*;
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
    channel::unique_controls(interfaces, control, management, channel::collection_group)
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
fn identity_request() -> Block {
    let mut p = [0; 64];
    p[0] = 0x8f;
    checksum(&mut p);
    p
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
        self.percent.map(Battery::reported)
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
        self.raw(0xf7, 0).ok()?;
        self.channel.pause(10);
        let r = self.channel.receive().ok()?;
        Status::decode(&payload(&r)?)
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
    fn id(&mut self) -> Option<u32> {
        let p = identity_request();
        self.select()?;
        self.ready(false)?;
        self.channel.send(&wire(&p)).ok()?;
        self.ready(true)?;
        if wireless(&self.interface) {
            self.raw(0xfc, 0).ok()?;
        }
        self.channel.pause(10);
        let r = self.channel.receive().ok()?;
        identity(&reply(payload(&r)?, &p)?)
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
        }
    }

    fn snapshot(&mut self) -> Result<Snapshot, String> {
        let is_wireless = wireless(&self.interface);
        if is_wireless && !self.status().ok_or(UNAVAILABLE)?.online {
            return Ok(self.offline(None));
        }
        let id = self.id().ok_or(UNAVAILABLE)?;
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
        })
    }
}

fn with_session<T>(
    api: &HidApi,
    target: &Target,
    f: impl FnOnce(&mut Session<Transport>) -> Result<T, String>,
) -> Result<T, String> {
    let i = &target.interface;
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
