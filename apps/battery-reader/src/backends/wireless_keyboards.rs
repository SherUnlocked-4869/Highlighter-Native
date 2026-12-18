//! Exact receiver battery queries for EVO80 and experimental 1A2C:7FFF keyboards.
//! Protocol sources and hardware validation limits are recorded in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct Evo80;
pub struct SemicoKeyboard;

const QUERY_MS: u32 = 600;
const SUCCESS_INTERVAL: Duration = Duration::from_secs(60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(300);
const UNAVAILABLE: &str = "键盘未返回有效电量，请唤醒设备或稍后重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Evo80,
    Semico,
}

impl Kind {
    fn backend(self) -> BackendId {
        match self {
            Self::Evo80 => BackendId::Evo80,
            Self::Semico => BackendId::SemicoKeyboard,
        }
    }

    fn length(self) -> u16 {
        match self {
            Self::Evo80 => 33,
            Self::Semico => 65,
        }
    }
}

fn management(i: &HidInterface, kind: Kind) -> bool {
    match kind {
        Kind::Evo80 => {
            i.vendor_id == 0x36b0
                && i.product_id == 0x3002
                && i.usage_page == 0xff60
                && i.usage == 0x61
        }
        Kind::Semico => {
            i.vendor_id == 0x1a2c
                && i.product_id == 0x7fff
                && i.usage_page == 0xff01
                && i.usage == 1
        }
    }
}

/// 识别 `36B0:3002` 共享接收器上已确认支持 VIA/PMO 电量协议的精确产品名，并返回显示名与优先探测协议。
fn evo_dongle_model(product: &str) -> Option<(&'static str, EvoProtocol)> {
    let trimmed = product.trim();
    if trimmed.eq_ignore_ascii_case("EVO80 2.4G") || trimmed.eq_ignore_ascii_case("EVO80") {
        Some(("EVO80", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("EVO75 2.4G")
        || trimmed.eq_ignore_ascii_case("EVO75-2.4G")
        || trimmed.eq_ignore_ascii_case("EVO75")
    {
        Some(("EVO75", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("VTER 2.4G")
        || trimmed.eq_ignore_ascii_case("VTER-2.4G")
        || trimmed.eq_ignore_ascii_case("VTER")
    {
        Some(("VTER 2.4G", EvoProtocol::Via))
    } else if trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .eq_ignore_ascii_case("URX Core75 Wireless")
    {
        Some(("URX Core75", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("Aurora80 RGB") {
        Some(("PMO Aurora80", EvoProtocol::Pmo))
    } else if trimmed.eq_ignore_ascii_case("WAVE75-2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE75 2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE 75 2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE 75-2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE75")
        || trimmed.eq_ignore_ascii_case("WAVE 75")
    {
        Some(("WAVE 75", EvoProtocol::Pmo))
    } else {
        None
    }
}

fn control(i: &HidInterface, kind: Kind) -> bool {
    management(i, kind)
        && i.input_len == kind.length()
        && i.output_len == kind.length()
        && i.feature_len == 0
        && (kind != Kind::Evo80
            || (evo_dongle_model(&i.product).is_some()
                && i.path
                    .to_ascii_lowercase()
                    .split('#')
                    .nth(1)
                    .is_some_and(|part| part.split('&').any(|field| field == "mi_01"))))
}

fn candidates(interfaces: &[HidInterface], kind: Kind) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i, kind)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other, kind)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface, kind: Kind) -> bool {
    control(i, kind)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, kind.length(), 0, kind.length()))
}

fn target(i: &HidInterface, kind: Kind) -> Target {
    let mut t = Target::new(kind.backend(), i, 0);
    t.name = match kind {
        Kind::Evo80 => evo_dongle_model(&i.product)
            .map(|(name, _)| name)
            .unwrap_or("EVO80")
            .into(),
        Kind::Semico => "Semico 2.4G Keyboard".into(),
    };
    t.family = DeviceFamily::Keyboard;
    t
}

fn frame(kind: Kind, bytes: &[u8]) -> Vec<u8> {
    let mut packet = vec![0; usize::from(kind.length())];
    packet[1..1 + bytes.len()].copy_from_slice(bytes);
    packet
}

fn reading(percent: u8) -> Battery {
    Battery {
        percent: Some(percent),
        charging: None,
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    }
}

fn via_percent(payload: &[u8]) -> Option<u8> {
    if !(4..=32).contains(&payload.len()) || payload[..3] != [8, 0, 7] {
        return None;
    }
    let percent = payload[3];
    (1..=100).contains(&percent).then_some(percent)
}

fn pmo_ok(payload: &[u8], command: u8) -> bool {
    (8..=32).contains(&payload.len()) && payload[..4] == [0xaa, command, 0, 0] && payload[7] == 0x55
}

fn pmo_percent(payload: &[u8]) -> Option<u8> {
    if !pmo_ok(payload, 0x30) {
        return None;
    }
    let percent = *payload.get(8)?;
    (1..=100).contains(&percent).then_some(percent)
}

fn semico_percent(payload: &[u8]) -> Option<u8> {
    if !(7..=64).contains(&payload.len())
        || payload[..5] != [0xaa, 0x55, 0xcc, 0x33, 0x0e]
        || !(1..=3).contains(&payload[6])
    {
        return None;
    }
    let percent = payload[5];
    (1..=100).contains(&percent).then_some(percent)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvoProtocol {
    Via,
    Pmo,
}

// `wait=false` is a best-effort PMO session exit. A successful send is represented
// by an empty vector; it never substitutes for a validated exit acknowledgement.
fn query_via(transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>) -> Option<u8> {
    let request = frame(Kind::Evo80, &[8, 0, 7]);
    for _ in 0..2 {
        if let Some(reply) = transfer(&request, 8, true) {
            if let Some(percent) = via_percent(&reply) {
                return Some(percent);
            }
            if reply.first() == Some(&0xff) {
                break;
            }
        }
    }
    None
}

fn query_pmo(transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>) -> Option<u8> {
    let start = frame(Kind::Evo80, &[0xaa, 0x10, 0, 0, 0x18]);
    let stop = frame(Kind::Evo80, &[0xaa, 0x11, 0, 0, 0x18]);
    let mut started = false;
    for _ in 0..2 {
        if transfer(&start, 0x10, true).is_some_and(|reply| pmo_ok(&reply, 0x10)) {
            started = true;
            break;
        }
    }
    let percent = if started {
        transfer(&frame(Kind::Evo80, &[0xaa, 0x30, 0, 0, 0x18]), 0x30, true)
            .as_deref()
            .and_then(pmo_percent)
    } else {
        None
    };
    // Even an unanswered START may have opened a session on the device.
    if !transfer(&stop, 0x11, true).is_some_and(|reply| pmo_ok(&reply, 0x11)) {
        let _ = transfer(&stop, 0x11, false);
        return None;
    }
    percent
}

fn query_evo(
    preferred: Option<EvoProtocol>,
    default_first: EvoProtocol,
    transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>,
) -> Option<(u8, EvoProtocol)> {
    match preferred {
        Some(EvoProtocol::Via) => query_via(transfer).map(|p| (p, EvoProtocol::Via)),
        Some(EvoProtocol::Pmo) => query_pmo(transfer).map(|p| (p, EvoProtocol::Pmo)),
        None => match default_first {
            EvoProtocol::Via => query_via(transfer)
                .map(|p| (p, EvoProtocol::Via))
                .or_else(|| query_pmo(transfer).map(|p| (p, EvoProtocol::Pmo))),
            EvoProtocol::Pmo => query_pmo(transfer)
                .map(|p| (p, EvoProtocol::Pmo))
                .or_else(|| query_via(transfer).map(|p| (p, EvoProtocol::Via))),
        },
    }
}

fn read_with(
    t: &Target,
    kind: Kind,
    preferred: Option<EvoProtocol>,
    mut transfer: impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>,
) -> Result<(Snapshot, Option<EvoProtocol>), String> {
    let i = t.hid()?;
    if t.backend != kind.backend()
        || t.address != 0
        || !control(i, kind)
        || t.key != target(i, kind).key
    {
        return Err(UNAVAILABLE.into());
    }
    let default_first = evo_dongle_model(&i.product)
        .map(|(_, proto)| proto)
        .unwrap_or(EvoProtocol::Via);
    let (percent, protocol) = match kind {
        Kind::Evo80 => {
            query_evo(preferred, default_first, &mut transfer).map(|(p, proto)| (p, Some(proto)))
        }
        Kind::Semico => transfer(&frame(kind, &[0xaa, 0x55, 0xcc, 0x33, 0x0e]), 0x0e, true)
            .as_deref()
            .and_then(semico_percent)
            .map(|p| (p, None)),
    }
    .ok_or(UNAVAILABLE)?;
    let mut target = target(i, kind);
    target.verified_identity = true;
    Ok((
        Snapshot {
            target,
            battery: Some(reading(percent)),
            battery_at: Some(Instant::now()),
            battery_unavailable: false,
            connected: true,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        },
        protocol,
    ))
}

type CacheKey = (Kind, String, String);

fn cache_key(i: &HidInterface, kind: Kind) -> CacheKey {
    (kind, i.path.to_ascii_lowercase(), i.serial.clone())
}

struct Retry {
    next: Instant,
    protocol: Option<EvoProtocol>,
}

#[derive(Default)]
struct QueryCache {
    entries: BTreeMap<CacheKey, Retry>,
}

impl QueryCache {
    fn preferred(&self, key: &CacheKey, now: Instant) -> Result<Option<EvoProtocol>, String> {
        match self.entries.get(key) {
            Some(entry) if now < entry.next => Err(UNAVAILABLE.into()),
            entry => Ok(entry.and_then(|entry| entry.protocol)),
        }
    }

    fn finish(&mut self, key: CacheKey, now: Instant, result: Option<Option<EvoProtocol>>) {
        self.entries.insert(
            key,
            Retry {
                next: now
                    + if result.is_some() {
                        SUCCESS_INTERVAL
                    } else {
                        FAILURE_BACKOFF
                    },
                protocol: result.flatten(),
            },
        );
    }

    fn prune(&mut self, interfaces: &[HidInterface], kind: Kind) {
        let present: std::collections::BTreeSet<_> = interfaces
            .iter()
            .filter(|i| control(i, kind))
            .map(|i| cache_key(i, kind))
            .collect();
        self.entries
            .retain(|key, _| key.0 != kind || present.contains(key));
    }
}

fn cache() -> &'static Mutex<QueryCache> {
    static CACHE: OnceLock<Mutex<QueryCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn discover(api: &HidApi, interfaces: &[HidInterface], kind: Kind) -> Vec<Target> {
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .prune(interfaces, kind);
    candidates(interfaces, kind)
        .into_iter()
        .filter(|i| proven(api, i, kind))
        .map(|i| target(i, kind))
        .collect()
}

fn reply_matches(kind: Kind, command: u8, reply: &[u8]) -> bool {
    match kind {
        Kind::Semico => reply.len() >= 5 && reply[..5] == [0xaa, 0x55, 0xcc, 0x33, 0x0e],
        Kind::Evo80 if command == 8 => {
            reply.starts_with(&[8, 0, 7]) || reply.first() == Some(&0xff)
        }
        Kind::Evo80 => reply.starts_with(&[0xaa, command, 0, 0]),
    }
}

fn read(api: &HidApi, t: &Target, kind: Kind) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != kind.backend()
        || t.address != 0
        || !control(i, kind)
        || t.key != target(i, kind).key
    {
        return Err(UNAVAILABLE.into());
    }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let interfaces = enumeration::scan(api)?.interfaces;
    let current = candidates(&interfaces, kind)
        .into_iter()
        .find(|current| {
            current.path.eq_ignore_ascii_case(&i.path)
                && current.serial == i.serial
                && current.product == i.product
                && proven(api, current, kind)
        })
        .ok_or(UNAVAILABLE)?;
    let key = cache_key(current, kind);
    let preferred = cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .preferred(&key, Instant::now())?;
    let mut device = HidDevice::open(current)?;
    let result = read_with(t, kind, preferred, |packet, command, wait| {
        let started = Instant::now();
        let reply = if wait {
            let mut remaining = 16u8;
            device.transact_with_input_report(packet, 0, QUERY_MS, |reply| {
                remaining = remaining.saturating_sub(1);
                // Do not mistake the transmitted query's zero padding for a reply.
                (reply_matches(kind, command, reply) && reply != &packet[1..]) || remaining == 0
            })
        } else {
            device.write_output(packet, QUERY_MS).then(Vec::new)
        };
        let valid = reply.as_deref().is_some_and(|reply| match (kind, command) {
            (Kind::Semico, _) => semico_percent(reply).is_some(),
            (Kind::Evo80, 8) => via_percent(reply).is_some(),
            (Kind::Evo80, 0x30) => pmo_percent(reply).is_some(),
            (Kind::Evo80, _) => pmo_ok(reply, command),
        });
        trace::record(
            current,
            kind.backend(),
            if wait {
                "query-battery"
            } else {
                "session-exit"
            },
            0,
            command,
            packet.len(),
            reply.as_ref().map_or(0, Vec::len),
            started,
            if valid || (!wait && reply.is_some()) {
                trace::Outcome::Ok
            } else if reply.is_some() {
                trace::Outcome::InvalidData
            } else {
                trace::Outcome::NoReply
            },
        );
        reply
    });
    cache().lock().unwrap_or_else(|p| p.into_inner()).finish(
        key,
        Instant::now(),
        result.as_ref().ok().map(|(_, protocol)| *protocol),
    );
    result.map(|(snapshot, _)| snapshot)
}

impl DeviceBackend for Evo80 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover(api, interfaces, Kind::Evo80))
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        read(api, target, Kind::Evo80)
    }
}

impl DeviceBackend for SemicoKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover(api, interfaces, Kind::Semico))
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        read(api, target, Kind::Semico)
    }
}
