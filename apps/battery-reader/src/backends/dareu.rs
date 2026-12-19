//! Dareu Jm mice. Shared receiver PIDs do not identify the paired sensor.
//! Protocol evidence and hardware limits are recorded in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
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
    channel::unique_controls(interfaces, control, management, channel::collection_group)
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

fn model(pid: u16, id: Identity) -> Option<&'static str> {
    let name = match (pid, id.cid, id.mid) {
        (0x1114, 10, 1) => "A950 PRO",
        (0x1114 | 0x1117, 10, 3) => "A950 PRO Mg",
        (0x1114, 10, 4) => "A950G",
        (0x1114, 10, 39) => "A950G",
        (0x1175, 10 | 4, 9) => "A950 AIR",
        (0x1175, 10, 25) => "A950 GM",
        // PAW3950 / 新高量程传感器采用独立编码，仅开放身份识别与电量读取。
        (0x1175, 10, 37) => "LM180T",
        (0x1261, 10, 34) => "Ultra 07",
        (0x1261, 10, 35 | 47) => "AE6",
        (0x1261, 10, 36) => "AE6",
        (0x1261, 10, 62) => "AE6 V2",
        _ => return None,
    };
    Some(name)
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |s, b| s.wrapping_add(*b))
}
fn packet(command: u8, address: u16, count: u8, data: &[u8]) -> Option<[u8; LENGTH]> {
    let valid = match command {
        1 => address == 0 && count == 8 && data.len() == 4,
        3 | 4 => address == 0 && count == 0 && data.is_empty(),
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
    if r == p {
        return false;
    }
    match p[1] {
        1 => !matches!(r[10], 0 | 255) && !matches!(r[11], 0 | 255),
        3 => r[6] == 1,
        4 => r[5] == 2 && r[6] <= 100,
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
    Some(Battery::reading(Some(r[6]), charging))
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
    fn target(&self, id: Option<Identity>) -> Target {
        let mut target = candidate(&self.interface);
        if let Some(id) = id {
            target.key =
                crate::device::stable_key(&format!("{}:cidmid:{}:{}", target.key, id.cid, id.mid));
            target.verified_identity = true;
            if let Some(m) = model(self.interface.product_id, id) {
                target.name = format!("DAREU {m}");
            }
        }
        target
    }

    fn snapshot(&mut self) -> Result<Snapshot, String> {
        self.active()?;
        let mut identity = self.identify().ok();
        let battery = self.query(4, 0, 0, &[]).ok().and_then(|r| battery(&r));
        let battery_at = Instant::now();
        if let Some(before) = identity {
            match self.identify() {
                Ok(after) if after != before => return Err(CHANGED.into()),
                Err(_) => identity = None,
                _ => (),
            }
        }
        Ok(Snapshot::measured(
            self.target(identity),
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
    if target.backend != BackendId::Dareu || !proven(api, i) {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::new(Transport(HidDevice::open(i)?), i))
}

impl DeviceBackend for Dareu {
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
