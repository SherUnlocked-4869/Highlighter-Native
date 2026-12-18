//! Dareu Jm mice. Shared receiver PIDs do not identify the paired sensor.
//! Protocol evidence and hardware limits are recorded in docs/PROTOCOLS.md.
use super::*;
use crate::{
    device::{DpiStage, StageContext},
    hid::HidDevice,
};
use std::{
    hash::{BuildHasher, Hasher},
    time::{Duration, Instant},
};

pub struct Dareu;
const LENGTH: usize = 17;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const CHANGED: &str = "设备档位或配置已变化，请刷新后重试";

fn management(i: &HidInterface) -> bool {
    // 官方 Jm 控制通道固定为 FF02:0002，不跨 USB 接口借用其他服务集合。
    i.vendor_id == 0x260d
        && matches!(i.product_id, 0x1114 | 0x1117 | 0x1175 | 0x1261)
        && i.usage_page == 0xff02
        && i.usage == 2
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH as u16 && i.output_len == LENGTH as u16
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
            .is_some_and(|caps| caps.only_input_output_report(i, 8, LENGTH as u16))
}

fn candidate(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Dareu, i, 0);
    target.family = DeviceFamily::Mouse;
    target.name = if i.product_id == 0x1117 {
        "DAREU A950 PRO Mg"
    } else {
        "DAREU 2.4G Mouse"
    }
    .into();
    target
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    cid: u8,
    mid: u8,
    kind: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Model {
    name: &'static str,
    min: u16,
    max: u16,
    legacy: bool,
}

fn model(pid: u16, id: Identity) -> Option<Model> {
    let (name, min, max, legacy) = match (pid, id.cid, id.mid) {
        (0x1114, 10, 1) => ("A950 PRO", 100, 26000, true),
        (0x1114 | 0x1117, 10, 3) => ("A950 PRO Mg", 100, 26000, true),
        (0x1114, 10, 4) => ("A950G", 100, 26000, true),
        (0x1114, 10, 39) => ("A950G", 100, 30000, true),
        (0x1175, 10 | 4, 9) => ("A950 AIR", 100, 26000, true),
        (0x1175, 10, 25) => ("A950 GM", 50, 26000, true),
        // PAW3950 / 新高量程传感器采用独立编码，仅开放身份识别与电量读取。
        (0x1175, 10, 37) => ("LM180T", 100, 42000, false),
        (0x1261, 10, 34) => ("Ultra 07", 100, 42000, false),
        (0x1261, 10, 35 | 47) => ("AE6", 100, 50000, false),
        (0x1261, 10, 36) => ("AE6", 100, 42000, false),
        (0x1261, 10, 62) => ("AE6 V2", 100, 42000, false),
        _ => return None,
    };
    Some(Model {
        name,
        min,
        max,
        legacy,
    })
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |s, b| s.wrapping_add(*b))
}
fn pair(value: u8) -> [u8; 2] {
    [value, 0x55u8.wrapping_sub(value)]
}

fn packet(command: u8, address: u16, count: u8, data: &[u8]) -> Option<[u8; LENGTH]> {
    let valid = match command {
        1 => address == 0 && count == 8 && data.len() == 4,
        3 | 4 | 0x0e => address == 0 && count == 0 && data.is_empty(),
        8 => (1..=10).contains(&count) && data.is_empty(),
        // The only write owned by this adapter is the active-stage pair.
        7 => address == 4 && count == 2 && data.len() == 2 && data[0] < 5 && sum(data) == 0x55,
        _ => false,
    };
    if !valid {
        return None;
    }
    let mut p = [0; LENGTH];
    p[0] = 8;
    p[1] = command;
    p[3..5].copy_from_slice(&address.to_be_bytes());
    p[5] = count;
    p[6..6 + data.len()].copy_from_slice(data);
    p[16] = 0x55u8.wrapping_sub(sum(&p[..16]));
    Some(p)
}

fn matches_reply(p: &[u8], r: &[u8]) -> bool {
    if p.len() != LENGTH || r.len() != LENGTH || r[0] != 8 || r[1] != p[1] {
        return false;
    }
    // Incoming checksums and identity challenge echo are not documented.
    // A write echo is only a transport hint; fresh config readback is mandatory.
    if r == p && p[1] != 7 {
        return false;
    }
    match p[1] {
        1 => !matches!(r[10], 0 | 255) && !matches!(r[11], 0 | 255),
        3 => r[6] == 1,
        4 => r[5] == 2 && r[6] <= 100,
        0x0e => r[6] < 4,
        7 | 8 => p[3..6] == r[3..6],
        _ => false,
    }
}

fn battery(r: &[u8]) -> Option<Battery> {
    let request = packet(4, 0, 0, &[])?;
    if !matches_reply(&request, r) {
        return None;
    }
    // The current official Jm energy pages display both 1 and 2 as charging.
    // Keep enum 2 unknown: another published driver describes it as full.
    let charging = match r[7] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    Some(Battery {
        percent: Some(r[6]),
        estimated_percent: None,
        charging,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn challenge() -> [u8; 4] {
    // A fresh vendor-defined challenge, not a response transaction identifier.
    let mut hash = std::collections::hash_map::RandomState::new().build_hasher();
    hash.write_u32(std::process::id());
    (hash.finish() as u32).to_le_bytes()
}

trait Channel {
    fn exchange(
        &mut self,
        p: &[u8],
        timeout: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}
struct Transport(HidDevice);
impl Channel for Transport {
    fn exchange(
        &mut self,
        p: &[u8],
        timeout: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        self.0.transact(p, timeout, accept)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Config {
    identity: Identity,
    profile: u8,
    header: [u8; 4],
    records: Vec<[u8; 4]>,
    model: Model,
}
impl Config {
    fn axis(&self, low: u8, high: u8) -> Option<u16> {
        let offset = match high {
            0 => 0,
            0x44 => 256,
            0x88 => 512,
            _ => return None,
        };
        let dpi = (offset + u16::from(low) + 1) * 50;
        (self.model.min..=self.model.max)
            .contains(&dpi)
            .then_some(dpi)
    }
    fn axes(&self, index: usize) -> Option<(u16, u16)> {
        let r = self.records.get(index)?;
        (sum(r) == 0x55).then_some(())?;
        Some((self.axis(r[0], r[2])?, self.axis(r[1], r[2])?))
    }
    fn valid(&self) -> bool {
        self.model.legacy
            && self.profile < 4
            && (1..=5).contains(&self.header[0])
            && self.header[2] < self.header[0]
            && sum(&self.header[..2]) == 0x55
            && sum(&self.header[2..]) == 0x55
            && self.records.len() == usize::from(self.header[0])
            && (0..self.records.len()).all(|n| self.axes(n).is_some())
    }
    fn token(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in [
            self.identity.cid,
            self.identity.mid,
            self.identity.kind,
            self.profile,
        ]
        .iter()
        .chain(&self.header)
        .chain(self.records.iter().flatten())
        {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h
    }
    fn dpi(&self) -> Dpi {
        let mut dpi = Dpi {
            active_stage: Some(self.header[2]),
            profile: Some(u16::from(self.profile)),
            configuration_token: Some(self.token()),
            stage_writable: true,
            ..Default::default()
        };
        for index in 0..self.records.len() {
            if let Some((x, y)) = self.axes(index) {
                dpi.stages.push(DpiStage {
                    index: index as u8,
                    value: x,
                });
                dpi.stage_y.insert(index as u8, y);
                if index == usize::from(self.header[2]) {
                    dpi.current = Some(x);
                    dpi.current_y = Some(y);
                }
            }
        }
        dpi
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
    fn query(
        &mut self,
        command: u8,
        address: u16,
        count: u8,
        data: &[u8],
    ) -> Result<Vec<u8>, String> {
        let p = packet(command, address, count, data).ok_or(UNAVAILABLE)?;
        let started = Instant::now();
        let remaining = self
            .deadline
            .checked_duration_since(started)
            .ok_or(UNAVAILABLE)?;
        let timeout = remaining.as_millis().min(800) as u32;
        if timeout == 0 {
            return Err(UNAVAILABLE.into());
        }
        let response = self
            .channel
            .exchange(&p, timeout, &mut |r| matches_reply(&p, r))
            .filter(|r| matches_reply(&p, r));
        trace::record(
            &self.interface,
            BackendId::Dareu,
            if command == 7 { "set-stage" } else { "query" },
            address,
            command,
            p.len(),
            response.as_ref().map_or(0, Vec::len),
            started,
            if response.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        response.ok_or_else(|| UNAVAILABLE.into())
    }
    fn active(&mut self) -> Result<(), String> {
        self.query(3, 0, 0, &[]).map(|_| ())
    }
    fn identify(&mut self) -> Result<Identity, String> {
        let r = self.query(1, 0, 8, &challenge())?;
        Ok(Identity {
            cid: r[10],
            mid: r[11],
            kind: r[12],
        })
    }
    fn profile(&mut self) -> Result<u8, String> {
        self.query(0x0e, 0, 0, &[]).map(|r| r[6])
    }
    fn read(&mut self, address: u16, count: u8) -> Result<Vec<u8>, String> {
        self.query(8, address, count, &[])
            .map(|r| r[6..6 + usize::from(count)].to_vec())
    }
    fn config(&mut self, expected: Identity) -> Result<Config, String> {
        let model = model(self.interface.product_id, expected)
            .filter(|m| m.legacy)
            .ok_or(CHANGED)?;
        if self.identify()? != expected {
            return Err(CHANGED.into());
        }
        let profile = self.profile()?;
        let header: [u8; 4] = self.read(2, 4)?.try_into().map_err(|_| UNAVAILABLE)?;
        if !(1..=5).contains(&header[0])
            || header[2] >= header[0]
            || sum(&header[..2]) != 0x55
            || sum(&header[2..]) != 0x55
        {
            return Err(UNAVAILABLE.into());
        }
        let mut records = Vec::new();
        for n in 0..header[0] {
            records.push(
                self.read(12 + u16::from(n) * 4, 4)?
                    .try_into()
                    .map_err(|_| UNAVAILABLE)?,
            );
        }
        let config = Config {
            identity: expected,
            profile,
            header,
            records,
            model,
        };
        if !config.valid() {
            return Err(UNAVAILABLE.into());
        }
        // Verify the whole table in reverse order, not just the active value.
        for n in (0..header[0]).rev() {
            if self.read(12 + u16::from(n) * 4, 4)? != config.records[usize::from(n)] {
                return Err(CHANGED.into());
            }
        }
        if self.read(2, 4)? != header || self.profile()? != profile || self.identify()? != expected
        {
            return Err(CHANGED.into());
        }
        Ok(config)
    }
    fn target(&self, id: Option<Identity>) -> Target {
        let mut target = candidate(&self.interface);
        if let Some(id) = id {
            target.key =
                crate::device::stable_key(&format!("{}:cidmid:{}:{}", target.key, id.cid, id.mid));
            target.verified_identity = true;
            if let Some(m) = model(self.interface.product_id, id) {
                target.name = format!("DAREU {}", m.name);
            }
        }
        target
    }

    fn snapshot_with_detail(&mut self, detail: bool) -> Result<Snapshot, String> {
        self.active()?;
        let mut identity = self.identify().ok();
        let battery = self.query(4, 0, 0, &[]).ok().and_then(|r| battery(&r));
        let battery_at = battery.as_ref().map(|_| Instant::now());
        if let Some(before) = identity {
            match self.identify() {
                Ok(after) if after != before => return Err(CHANGED.into()),
                Err(_) => identity = None,
                _ => (),
            }
        }
        let dpi = if detail {
            self.renew();
            identity
                .and_then(|id| self.config(id).ok())
                .map(|c| c.dpi())
                .unwrap_or_default()
        } else {
            Dpi::default()
        };
        if battery.is_none() && dpi.current.is_none() {
            return Err(UNAVAILABLE.into());
        }
        Ok(Snapshot {
            target: self.target(identity),
            battery,
            battery_at,
            battery_unavailable: false,
            connected: true,
            dpi,
            polling_rate: Default::default(),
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
    if target.backend != BackendId::Dareu || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::new(Transport(HidDevice::open(i)?), i))
}

impl DeviceBackend for Dareu {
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
