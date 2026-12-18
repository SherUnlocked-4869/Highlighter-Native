//! Liberty 4 NC (A3947), battery-only RFCOMM. Pinned evidence: docs/PROTOCOLS.md.
//! Connection admission belongs to the Bluetooth poller; workers only cache samples.
use super::rfcomm::{Link, Socket};
use crate::device::Battery;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const SAMPLE_LIFETIME: Duration = Duration::from_secs(660);
pub(super) const SPP: u128 = 0x00001101_0000_1000_8000_00805f9b34fb;
const STATE: [u8; 2] = [1, 1];
const MAX_FRAME: usize = 1024;
const MAX_WORKERS: usize = 2;
const MAX_DEVICES: usize = 16;

pub(super) fn vendor_service(service: u128) -> bool {
    service & !0xf_ffff == 0x0cf12d31_fac3_4553_bd80_d6832e700000
}

pub(super) fn matches(name: &str) -> bool {
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    matches!(
        name.as_str(),
        "soundcoreliberty4nc"
            | "liberty4nc"
            | "ankersoundcoreliberty4nc"
            | "soundcorea3947"
            | "a3947"
    )
}

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub address: u64,
    pub services: Vec<u128>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Level {
    percent: u8,
    charging: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reading {
    left: Option<Level>,
    right: Option<Level>,
    case: Option<u8>,
}
impl Reading {
    fn main(&self) -> &Level {
        match (&self.left, &self.right) {
            (Some(l), Some(r)) => {
                if l.percent <= r.percent {
                    l
                } else {
                    r
                }
            }
            (Some(l), None) | (None, Some(l)) => l,
            _ => unreachable!("parser requires at least one present bud"),
        }
    }
    fn battery(&self) -> Battery {
        let main = self.main();
        Battery {
            percent: Some(main.percent),
            charging: main.charging,
            approximate: true,
            estimated_percent: None,
            voltage_mv: None,
            level: None,
        }
    }
}

fn percent(raw: u8) -> Option<u8> {
    (raw <= 5).then(|| raw * 20)
}
fn level(raw: u8, charge: u8) -> Option<Level> {
    Some(Level {
        percent: percent(raw)?,
        charging: match charge {
            0 => Some(false),
            1 => Some(true),
            0xff => None,
            _ => return None,
        },
    })
}

fn parse(body: &[u8]) -> Option<Reading> {
    // A3947's state prefix: host, TWS-connected, L/R levels, L/R charging,
    // two five-byte firmware versions, then a sixteen-byte serial number.
    if body.len() < 159 || body.len() > MAX_FRAME - 10 || body[0] > 1 || body[1] > 1 {
        return None;
    }
    let serial = body.get(16..32)?;
    if !serial.starts_with(b"3947")
        || !serial
            .iter()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    {
        return None;
    }
    if body[2..4].iter().any(|b| *b > 5 && *b != 0xff)
        || body[4..6].iter().any(|b| ![0, 1, 0xff].contains(b))
    {
        return None;
    }
    let mut left = level(body[2], body[4]);
    let mut right = level(body[3], body[5]);
    if body[1] == 0 {
        if body[0] == 0 {
            right = None;
        } else {
            left = None;
        }
    }
    if left.is_none() && right.is_none() {
        return None;
    }
    // The complete published 159-byte layout puts the case after EQ, HearID,
    // eight button settings and sound modes. Unknown layouts omit the case.
    let case = if body.len() == 159 {
        percent(body[139])
    } else {
        None
    };
    Some(Reading { left, right, case })
}

fn request() -> [u8; 10] {
    let mut bytes = [0x08, 0xee, 0, 0, 0, STATE[0], STATE[1], 10, 0, 0];
    bytes[9] = bytes[..9].iter().fold(0u8, |s, b| s.wrapping_add(*b));
    bytes
}

fn packet(stream: &[u8]) -> Option<&[u8]> {
    (0..stream.len()).find_map(|at| {
        let frame = &stream[at..];
        if frame.get(..7)? != [9, 0xff, 0, 0, 1, STATE[0], STATE[1]] {
            return None;
        }
        let len = usize::from(u16::from_le_bytes([*frame.get(7)?, *frame.get(8)?]));
        if !(10..=MAX_FRAME).contains(&len) {
            return None;
        }
        let frame = frame.get(..len)?;
        (frame[..len - 1].iter().fold(0u8, |s, b| s.wrapping_add(*b)) == frame[len - 1])
            .then(|| &frame[9..len - 1])
    })
}

fn query(link: &mut impl Link, deadline: Instant) -> Option<Reading> {
    if Instant::now() >= deadline || !link.send_all(&request(), deadline) {
        return None;
    }
    let mut bytes = Vec::new();
    while Instant::now() < deadline {
        let chunk = link.receive(deadline)?;
        if chunk.is_empty() || bytes.len() + chunk.len() > 8192 {
            return None;
        }
        bytes.extend(chunk);
        if let Some(body) = packet(&bytes) {
            return parse(body);
        }
    }
    None
}

fn read(request: &Request) -> Option<Reading> {
    let end = Instant::now() + Duration::from_secs(10);
    for &service in request.services.iter().take(3) {
        if !vendor_service(service) && service != SPP {
            continue;
        }
        let connect_deadline = end.min(Instant::now() + Duration::from_millis(2500));
        let Some(mut link) = Socket::connect(request.address, service, connect_deadline) else {
            continue;
        };
        if let Some(reading) = query(&mut link, end.min(Instant::now() + Duration::from_secs(2))) {
            return Some(reading);
        }
    }
    None
}

#[derive(Clone)]
pub(super) struct Sample {
    reading: Reading,
    pub measured_at: Instant,
}
impl Sample {
    pub fn battery(&self) -> Battery {
        self.reading.battery()
    }
}
#[derive(Clone, Default)]
pub(super) struct Outcome {
    pub sample: Option<Sample>,
    pub status: &'static str,
}
impl Outcome {
    pub fn detail(&self) -> String {
        let Some(sample) = &self.sample else {
            return self.status.into();
        };
        let level = |v: &Option<Level>| {
            v.as_ref().map_or_else(
                || "unknown".into(),
                |v| format!("{};charging={:?}", v.percent, v.charging),
            )
        };
        format!(
            "{}; model=A3947; approximate=true; age_sec={}; left={}; right={}; case={:?}",
            self.status,
            sample.measured_at.elapsed().as_secs(),
            level(&sample.reading.left),
            level(&sample.reading.right),
            sample.reading.case
        )
    }
}

#[derive(Default)]
struct Slot {
    token: u64,
    running: bool,
    attempted: Option<Instant>,
    failures: u32,
    last: Option<Sample>,
}
#[derive(Default)]
struct Cache {
    slots: HashMap<u64, Slot>,
    active: HashMap<u64, u64>,
    next_token: u64,
}
fn delay(failures: u32) -> Duration {
    Duration::from_secs((300u64 << failures.saturating_sub(1).min(3)).min(1800))
}
impl Cache {
    fn prepare(&mut self, requests: &[Request], now: Instant) -> Vec<(Request, u64)> {
        self.slots.retain(|address, _| {
            requests
                .iter()
                .take(MAX_DEVICES)
                .any(|r| r.address == *address)
        });
        let mut jobs = Vec::new();
        for request in requests.iter().take(MAX_DEVICES) {
            let slot = self.slots.entry(request.address).or_default();
            if slot.running
                || self.active.len() >= MAX_WORKERS
                || self.active.contains_key(&request.address)
                || slot
                    .attempted
                    .is_some_and(|at| now.saturating_duration_since(at) < delay(slot.failures))
            {
                continue;
            }
            self.next_token = self.next_token.wrapping_add(1);
            slot.token = self.next_token;
            slot.running = true;
            slot.attempted = Some(now);
            self.active.insert(request.address, slot.token);
            jobs.push((request.clone(), slot.token));
        }
        jobs
    }
    fn complete(&mut self, address: u64, token: u64, reading: Option<Reading>, now: Instant) {
        if self.active.get(&address) != Some(&token) {
            return;
        }
        self.active.remove(&address);
        let Some(slot) = self
            .slots
            .get_mut(&address)
            .filter(|s| s.token == token && s.running)
        else {
            return;
        };
        slot.running = false;
        if let Some(reading) = reading {
            slot.last = Some(Sample {
                reading,
                measured_at: now,
            });
            slot.failures = 0;
        } else {
            slot.failures = slot.failures.saturating_add(1);
        }
    }
    fn outcomes(&self, now: Instant) -> HashMap<u64, Outcome> {
        self.slots
            .iter()
            .map(|(&address, slot)| {
                let sample = slot
                    .last
                    .clone()
                    .filter(|s| now.saturating_duration_since(s.measured_at) < SAMPLE_LIFETIME);
                let status = if slot.running {
                    "querying"
                } else if sample.is_some() {
                    "sample"
                } else if slot.failures > 0 {
                    "no_valid_a3947_reply_backoff"
                } else {
                    "queued"
                };
                (address, Outcome { sample, status })
            })
            .collect()
    }
}
fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}
pub(super) fn poll(requests: &[Request]) -> HashMap<u64, Outcome> {
    let jobs = cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .prepare(requests, Instant::now());
    for (request, token) in jobs {
        let address = request.address;
        if std::thread::Builder::new()
            .name("soundcore-battery".into())
            .spawn(move || {
                let result = read(&request);
                cache().lock().unwrap_or_else(|p| p.into_inner()).complete(
                    address,
                    token,
                    result,
                    Instant::now(),
                );
            })
            .is_err()
        {
            cache().lock().unwrap_or_else(|p| p.into_inner()).complete(
                address,
                token,
                None,
                Instant::now(),
            );
        }
    }
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .outcomes(Instant::now())
}
