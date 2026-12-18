//! MCHOSE inverted Feature11/12 protocol, separate from QHW and BY keyboards.
use super::feature::FeatureChannel;
use super::*;
use crate::device::{DpiStage, StageContext};
use std::time::{Duration, Instant};

pub struct MchoseMouse;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const CHANGED: &str = "设备档位或配置已变化，请刷新后重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Model {
    name: &'static str,
    max: u16,
}
fn model(pid: u16) -> Option<Model> {
    let (name, max) = match pid {
        0x4018 => ("A7 V2 Pro", 26000),
        0x4023 => ("A7 V2 Pro+", 26000),
        0x4019 => ("A7 V2 Ultra", 42000),
        0x4021 => ("A7 V2 Ultra+", 42000),
        0x4015 => ("L7 Pro+", 26000),
        0x00b0 => ("L7 Pro", 26000),
        0x1011 => ("A7 Ultra", 42000),
        _ => return None,
    };
    Some(Model { name, max })
}
fn a7_receiver(i: &HidInterface) -> bool {
    (i.vendor_id, i.product_id) == (0x5253, 0x1021)
}
fn wireless(i: &HidInterface) -> bool {
    matches!(i.product_id, 0x100b | 0x1020) || a7_receiver(i)
}
fn management(i: &HidInterface) -> bool {
    let product = match i.vendor_id {
        0x3837 => matches!(
            i.product_id,
            0x100b | 0x1020 | 0x4018 | 0x4023 | 0x4019 | 0x4021 | 0x4015
        ),
        0x5253 => matches!(i.product_id, 0x1020 | 0x1021 | 0x1011),
        _ => false,
    };
    product && i.usage_page == 0xff01 && i.usage == 1
}
fn control(i: &HidInterface) -> bool {
    if !management(i) || i.feature_len != LENGTH {
        return false;
    }
    if !a7_receiver(i) {
        return true;
    }
    // 1021 is shared with other mice. The adjacent FF0B collection is for firmware.
    i.product == "MCHOSE A7 Pro"
        && (i.input_len, i.output_len) == (LENGTH, LENGTH)
        && i.path
            .split('#')
            .nth(1)
            .is_some_and(|hw| hw.eq_ignore_ascii_case("vid_5253&pid_1021&mi_02&col02"))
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
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.feature_reports(i, LENGTH, &[0x11, 0x12], &[0x11, 0x12, 0x14])
                && (!a7_receiver(i) || d.feature_byte_report(i, 0x11, 21))
        })
}
pub(super) fn handles_a7_pro(api: &HidApi, i: &HidInterface) -> bool {
    a7_receiver(i) && proven(api, i)
}
fn candidate(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::MchoseMouse, i, 0);
    t.family = DeviceFamily::Mouse;
    if !a7_receiver(i) {
        t.name = "MCHOSE Mouse".into();
    }
    t
}
fn request(command: u8) -> Option<[u8; LENGTH as usize]> {
    let (report, count) = match command {
        3 | 6 => (0x11, 20),
        0x67 => (0x12, 64),
        _ => return None,
    };
    let mut p = [0; LENGTH as usize];
    p[0] = report;
    p[1..=count].fill(0xff);
    p[1] = !command;
    Some(p)
}
fn payload(r: &[u8], command: u8) -> Option<Vec<u8>> {
    let (report, meaningful) = match command {
        3 => (0x11, 7),
        6 => (0x11, 11),
        0x67 => (0x12, 63),
        _ => return None,
    };
    // Report11 may return its 20-byte body or the collection-wide capacity.
    if !(r.len() == 65 || report == 0x11 && r.len() == 21) || r[0] != report || r[1] != !command {
        return None;
    }
    Some(r[2..2 + meaningful].iter().map(|b| !b).collect())
}
fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn link(data: &[u8], i: &HidInterface) -> Option<bool> {
    if data.len() != 7
        || data[0] > 1
        || data[5] > 1
        || word(data, 1) != i.vendor_id
        || word(data, 3) != i.product_id
    {
        return None;
    }
    Some(data[0] == 1 && data[5] == 1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    vid: u16,
    pid: u16,
    firmware: [u8; 4],
    online: bool,
    battery: Option<Battery>,
}
impl State {
    fn decode(data: &[u8], i: &HidInterface) -> Option<Self> {
        if data.len() != 11 {
            return None;
        }
        let vid = word(data, 0);
        let pid = word(data, 2);
        if a7_receiver(i) && (vid, pid) != (0x5253, 0x0010) {
            return None;
        }
        if !matches!(vid, 0x3837 | 0x5253)
            || matches!(pid, 0 | 0xffff | 0x100a | 0x100b | 0x1020 | 0x1021)
            || !wireless(i) && (vid != i.vendor_id || pid != i.product_id)
            || data[9] > 100
        {
            return None;
        }
        // The vendor parser's little-endian bit fields run from bit zero.
        // Public L7 captures use 09 for an online RF link and 00 on cable.
        let mode = data[8] & 7;
        if mode != u8::from(wireless(i)) {
            return None;
        }
        let online = !wireless(i) || data[8] & 8 != 0;
        let battery = (online && (!wireless(i) || data[9] > 0)).then_some(Battery {
            percent: Some(data[9]),
            estimated_percent: None,
            charging: match data[10] {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
            voltage_mv: None,
            approximate: false,
            level: None,
        });
        Some(Self {
            vid,
            pid,
            firmware: data[4..8].try_into().ok()?,
            online,
            battery,
        })
    }
    fn same_device(&self, other: &Self) -> bool {
        self.vid == other.vid && self.pid == other.pid && self.firmware == other.firmware
    }
}

fn dpi(data: &[u8], m: Model, is_wireless: bool) -> Option<Dpi> {
    if data.len() != 63 || data[0] >= 3 || !(1..=6).contains(&data[16]) {
        return None;
    }
    let index = data[if is_wireless { 2 } else { 1 }] & 15;
    if index >= data[16] {
        return None;
    }
    let mut dpi = Dpi {
        active_stage: Some(index),
        profile: Some(u16::from(data[0])),
        ..Default::default()
    };
    for n in 0..data[16] {
        let value = word(data, 4 + usize::from(n) * 2);
        if value < 50 || value > m.max || !value.is_multiple_of(50) {
            return None;
        }
        dpi.stages.push(DpiStage { index: n, value });
        if n == index {
            dpi.current = Some(value);
        }
    }
    Some(dpi)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Config {
    raw: Vec<u8>,
    vid: u16,
    pid: u16,
    firmware: [u8; 4],
    wireless: bool,
}
impl Config {
    fn new(raw: Vec<u8>, state: &State, wireless: bool) -> Option<Self> {
        dpi(&raw, model(state.pid)?, wireless)?;
        Some(Self {
            raw,
            vid: state.vid,
            pid: state.pid,
            firmware: state.firmware,
            wireless,
        })
    }
    fn token(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in self
            .vid
            .to_le_bytes()
            .iter()
            .chain(self.pid.to_le_bytes().iter())
            .chain(&self.firmware)
            .chain([u8::from(self.wireless)].iter())
            .chain(&self.raw)
        {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h
    }
    fn can_switch(&self) -> bool {
        // A7 V2 Ultra+ and L7 Pro+ have published whole-config write evidence.
        matches!(self.pid, 0x4021 | 0x4015)
    }
    fn dpi(&self) -> Dpi {
        let mut d = model(self.pid)
            .and_then(|m| dpi(&self.raw, m, self.wireless))
            .unwrap_or_default();
        d.configuration_token = Some(self.token());
        d.stage_writable = self.can_switch();
        d
    }
}

trait Channel {
    fn send(&mut self, p: &[u8]) -> Result<(), String>;
    fn receive(&mut self, id: u8) -> Result<Vec<u8>, String>;
    fn pause(&self, _: u64) {}
    fn settle(&self) {}
}
struct Transport(FeatureChannel);
impl Channel for Transport {
    fn send(&mut self, p: &[u8]) -> Result<(), String> {
        self.0.send(p, 150)
    }
    fn receive(&mut self, id: u8) -> Result<Vec<u8>, String> {
        self.0.receive(id, 150)
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn settle(&self) {
        std::thread::sleep(Duration::from_millis(400));
    }
}

struct Session<C> {
    channel: C,
    interface: HidInterface,
}
impl<C: Channel> Session<C> {
    fn query(&mut self, command: u8, mut valid: impl FnMut(&[u8]) -> bool) -> Option<Vec<u8>> {
        let p = request(command)?;
        let started = Instant::now();
        let deadline = started + Duration::from_millis(1900);
        let mut reply_bytes = 0;
        let result = (|| {
            self.channel.send(&p).ok()?;
            let mut previous: Option<Vec<u8>> = None;
            // The measured 5253 receiver refreshes command 06 only when it is
            // reissued (HaloBattery). Confirm two independently requested valid
            // states; never replay the configuration write or broaden model gates.
            // A7 V2 Ultra+ alternates an inverted reply with an invalid echo
            // on repeated GETs. Request each battery sample independently.
            let a7_v2 = (self.interface.vendor_id, self.interface.product_id) == (0x3837, 0x100b)
                && self.interface.product.eq_ignore_ascii_case("MCHOSE A7 V2 Ultra+");
            let reask = command == 6
                && (a7_v2 || (self.interface.vendor_id == 0x5253
                    && matches!(self.interface.product_id, 0x1020 | 0x1021)));
            let (attempts, pause_ms) = if a7_v2 {
                (4, 45)
            } else if reask {
                (8, 120)
            } else {
                (20, 90)
            };
            for attempt in 0..attempts {
                if Instant::now() >= deadline {
                    break;
                }
                if reask && attempt > 0 {
                    self.channel.send(&p).ok()?;
                }
                self.channel.pause(pause_ms);
                if Instant::now() >= deadline {
                    break;
                }
                let data = self.channel.receive(p[0]).ok().and_then(|r| {
                    let data = payload(&r, command)?;
                    if !valid(&data) {
                        return None;
                    }
                    reply_bytes = r.len();
                    Some(data)
                });
                if let Some(ref data) = data {
                    if previous.as_ref() == Some(data) {
                        return Some(data.clone());
                    }
                }
                // A gap or another command resets the consecutive-sample proof.
                previous = data;
            }
            None
        })();
        trace::record(
            &self.interface,
            BackendId::MchoseMouse,
            "query",
            u16::from(p[0]),
            command,
            p.len(),
            if result.is_some() { reply_bytes } else { 0 },
            started,
            if result.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        result
    }
    fn link(&mut self) -> Option<bool> {
        let i = self.interface.clone();
        let r = self.query(3, |r| link(r, &i).is_some())?;
        link(&r, &i)
    }
    fn state(&mut self) -> Option<State> {
        let i = self.interface.clone();
        let r = self.query(6, |r| State::decode(r, &i).is_some())?;
        State::decode(&r, &i)
    }
    fn config(&mut self, state: &State) -> Option<Config> {
        if a7_receiver(&self.interface) {
            return None;
        }
        let m = model(state.pid)?;
        let is_wireless = wireless(&self.interface);
        let raw = self.query(0x67, |r| dpi(r, m, is_wireless).is_some())?;
        Config::new(raw, state, is_wireless)
    }

    fn snapshot_with_detail(&mut self, detail: bool) -> Result<Snapshot, String> {
        let is_wireless = wireless(&self.interface);
        if is_wireless {
            match self.link() {
                Some(true) => (),
                Some(false) => return Ok(self.offline(None)),
                None => return Err(UNAVAILABLE.into()),
            }
        }
        let state = self.state().ok_or(UNAVAILABLE)?;
        let battery_at = state.battery.as_ref().map(|_| Instant::now());
        if !state.online {
            return Ok(self.offline(Some(&state)));
        }
        let mut dpi_reading = Dpi::default();
        if let Some(config) = state
            .battery
            .as_ref()
            .filter(|_| detail)
            .and_then(|_| self.config(&state))
        {
            // Alternate Report11 commands before checking the paired identity
            // again. A repeated same-command buffer alone is not freshness.
            if is_wireless {
                match self.link() {
                    Some(true) => (),
                    Some(false) => return Ok(self.offline(Some(&state))),
                    None => return Err(UNAVAILABLE.into()),
                }
            }
            if let Some(after) = self.state() {
                if !state.same_device(&after) {
                    return Err(CHANGED.into());
                }
                if !after.online {
                    return Ok(self.offline(Some(&after)));
                }
                // A profile or table changed while identity was checked.
                if after.battery.is_some() && self.config(&after).as_ref() == Some(&config) {
                    dpi_reading = config.dpi();
                }
            }
        }
        if is_wireless {
            match self.link() {
                Some(true) => (),
                Some(false) => return Ok(self.offline(Some(&state))),
                None => return Err(UNAVAILABLE.into()),
            }
        }
        Ok(Snapshot {
            target: self.target(Some(&state)),
            battery: state.battery,
            battery_at,
            battery_unavailable: false,
            connected: true,
            dpi: dpi_reading,
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        })
    }
    fn target(&self, state: Option<&State>) -> Target {
        let mut t = candidate(&self.interface);
        if let Some(s) = state {
            t.key =
                crate::device::stable_key(&format!("{}:mouse:{:04x}:{:04x}", t.key, s.vid, s.pid));
            t.verified_identity = true;
            if let Some(m) = model(s.pid) {
                t.name = format!("MCHOSE {}", m.name);
            }
        }
        t
    }
    fn offline(&self, state: Option<&State>) -> Snapshot {
        Snapshot {
            target: self.target(state),
            battery: None,
            battery_at: None,
            battery_unavailable: true,
            connected: false,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        }
    }
}

fn with_session<T>(
    api: &HidApi,
    target: &Target,
    f: impl FnOnce(&mut Session<Transport>) -> Result<T, String>,
) -> Result<T, String> {
    let i = target.hid()?;
    if target.backend != BackendId::MchoseMouse || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session {
        channel: Transport(FeatureChannel::open(i)?),
        interface: i.clone(),
    })
}

impl DeviceBackend for MchoseMouse {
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
