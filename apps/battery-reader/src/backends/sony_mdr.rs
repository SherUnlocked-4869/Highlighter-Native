//! Battery-only Sony MDR RFCOMM sessions. Protocol evidence: docs/PROTOCOLS.md.
//! The Bluetooth poller owns identity/presence; workers never publish devices.
use super::rfcomm::{Link, Socket};

use crate::device::Battery;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const SAMPLE_LIFETIME: Duration = Duration::from_secs(660);
pub(super) const SERVICES: [u128; 2] = [
    0x96cc203e_5068_46ad_b32d_e316f5e069ba,
    0x956c7b26_d49a_4ba8_b03f_b17d393cb6e2,
];
const MAX_FRAME: usize = 1024;
const MAX_WORKERS: usize = 4;
const MAX_DEVICES: usize = 32;

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub address: u64,
    pub services: Vec<u128>,
    pub earbuds: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Level {
    percent: u8,
    charging: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reading {
    main: Level,
    left: Option<Level>,
    right: Option<Level>,
    case: Option<Level>,
}

impl Reading {
    fn battery(&self) -> Battery {
        Battery {
            percent: Some(self.main.percent),
            charging: self.main.charging,
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }
    }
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
            v.as_ref()
                .map_or_else(|| "unknown".into(), |v| v.percent.to_string())
        };
        format!(
            "{}; age_sec={}; left={}; right={}; case={}",
            self.status,
            sample.measured_at.elapsed().as_secs(),
            level(&sample.reading.left),
            level(&sample.reading.right),
            level(&sample.reading.case)
        )
    }
}

/// Names only choose query order; admission needs a Sony service or vendor evidence.
pub(super) fn earbuds(name: &str) -> bool {
    let name = name.trim().to_ascii_uppercase();
    let name = name.strip_prefix("SONY ").unwrap_or(&name);
    name.starts_with("WF-") || name.starts_with("WF1000") || name.starts_with("LINKBUDS")
}

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    kind: u8,
    sequence: u8,
    payload: Vec<u8>,
}

fn encode(kind: u8, sequence: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![kind, sequence];
    body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    body.extend_from_slice(payload);
    body.push(body.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    let mut wire = vec![0x3e];
    for byte in body {
        if (0x3c..=0x3e).contains(&byte) {
            wire.extend_from_slice(&[0x3d, byte & !0x10]);
        } else {
            wire.push(byte);
        }
    }
    wire.push(0x3c);
    wire
}

fn decode(encoded: &[u8]) -> Option<Frame> {
    if encoded.len() > MAX_FRAME {
        return None;
    }
    let mut body = Vec::new();
    let mut bytes = encoded.iter().copied();
    while let Some(byte) = bytes.next() {
        body.push(match byte {
            0x3d => match bytes.next()? {
                b @ 0x2c..=0x2e => b | 0x10,
                _ => return None,
            },
            0x3c | 0x3e => return None,
            b => b,
        });
    }
    if body.len() < 7 || body[1] > 1 {
        return None;
    }
    let len = u32::from_be_bytes(body[2..6].try_into().ok()?) as usize;
    if len != body.len() - 7
        || body[..body.len() - 1]
            .iter()
            .fold(0u8, |s, b| s.wrapping_add(*b))
            != *body.last()?
    {
        return None;
    }
    if body[0] != 0x0c && body[0] != 1 || body[0] == 1 && len != 0 {
        return None;
    }
    Some(Frame {
        kind: body[0],
        sequence: body[1],
        payload: body[6..body.len() - 1].to_vec(),
    })
}

#[derive(Default)]
struct Decoder {
    bytes: Vec<u8>,
}
impl Decoder {
    fn push(&mut self, byte: u8) -> Option<Frame> {
        match byte {
            0x3e => {
                self.bytes.clear();
                self.bytes.push(byte);
            }
            0x3c => {
                let result = self.bytes.strip_prefix(&[0x3e]).and_then(decode);
                self.bytes.clear();
                return result;
            }
            _ if !self.bytes.is_empty() => {
                if self.bytes.len() >= MAX_FRAME {
                    self.bytes.clear();
                } else {
                    self.bytes.push(byte);
                }
            }
            _ => {}
        }
        None
    }
}

fn level(percent: u8, charge: u8, zero_missing: bool) -> Option<Level> {
    if percent > 100 || zero_missing && percent == 0 {
        return None;
    }
    let charging = match charge {
        0 | 3 => Some(false),
        1 => Some(true),
        2 | 0xff => None,
        _ => return None,
    };
    Some(Level { percent, charging })
}

fn parse(payload: &[u8], command: u8, kind: u8) -> Option<Reading> {
    if payload.get(..2)? != [command, kind] {
        return None;
    }
    let dual = kind == 1 || command == 0x23 && kind == 9;
    let base = if dual { 6 } else { 4 };
    let expected = base
        + if command == 0x23 && kind >= 8 {
            if dual {
                2
            } else {
                1
            }
        } else {
            0
        };
    if payload.len() != expected {
        return None;
    }
    if payload[base..].iter().any(|b| *b > 100) {
        return None;
    }
    if dual {
        if [payload[2], payload[4]]
            .iter()
            .any(|b| *b > 100 && *b != 0xff)
            || [payload[3], payload[5]]
                .iter()
                .any(|b| ![0, 1, 2, 3, 0xff].contains(b))
        {
            return None;
        }
        let left = level(payload[2], payload[3], true);
        let right = level(payload[4], payload[5], true);
        // Out-of-range values are missing sides, never clamped percentages.
        let main = match (&left, &right) {
            (Some(l), Some(r)) => {
                if l.percent <= r.percent {
                    l
                } else {
                    r
                }
            }
            (Some(l), None) => l,
            (None, Some(r)) => r,
            _ => return None,
        }
        .clone();
        Some(Reading {
            main,
            left,
            right,
            case: None,
        })
    } else if kind == 0 || command == 0x23 && kind == 8 {
        Some(Reading {
            main: level(payload[2], payload[3], false)?,
            left: None,
            right: None,
            case: None,
        })
    } else {
        None
    }
}

struct Session<L> {
    link: L,
    decoder: Decoder,
    sequence: u8,
    end: Instant,
    healthy: bool,
}
impl<L: Link> Session<L> {
    fn ask(&mut self, request: &[u8], wanted: &[u8], timeout_ms: u64) -> Option<Vec<u8>> {
        if !self.healthy || Instant::now() >= self.end {
            return None;
        }
        let deadline = self
            .end
            .min(Instant::now() + Duration::from_millis(timeout_ms));
        let sent_sequence = self.sequence;
        if !self
            .link
            .send_all(&encode(0x0c, sent_sequence, request), deadline)
        {
            self.healthy = false;
            return None;
        }
        let mut received = 0usize;
        let mut acknowledged = false;
        let mut answer = None;
        // One outstanding request; no retries on an ambiguous timed-out sequence.
        loop {
            if Instant::now() >= deadline || received >= 8192 {
                break;
            }
            let Some(chunk) = self.link.receive(deadline) else {
                break;
            };
            received += chunk.len();
            for byte in chunk {
                let Some(frame) = self.decoder.push(byte) else {
                    continue;
                };
                if frame.kind == 1 {
                    if frame.sequence == (sent_sequence ^ 1) {
                        self.sequence = frame.sequence;
                        acknowledged = true;
                    }
                } else {
                    if !self
                        .link
                        .send_all(&encode(1, frame.sequence ^ 1, &[]), deadline)
                    {
                        self.healthy = false;
                        return None;
                    }
                    if frame.payload.starts_with(wanted) {
                        answer = Some(frame.payload);
                    }
                }
            }
            // Consume the whole chunk, including an ACK following the response.
            if acknowledged && answer.is_some() {
                return answer;
            }
        }
        // Keep a valid battery response, but only an ACK permits a follow-up.
        if !acknowledged {
            self.healthy = false;
        }
        answer
    }
}

fn query_with(
    mut ask: impl FnMut(&[u8], &[u8], u64) -> Option<Vec<u8>>,
    newer: bool,
    buds: bool,
) -> Option<Reading> {
    ask(&[0, 0], &[1], 1200);
    let families: &[u8] = if newer { &[0x22, 0x10] } else { &[0x10] };
    for &command in families {
        let dual_kinds: &[u8] = if command == 0x22 { &[1, 9] } else { &[1] };
        let single_kinds: &[u8] = if command == 0x22 { &[0, 8] } else { &[0] };
        let kinds: Vec<u8> = if buds {
            dual_kinds.iter().chain(single_kinds).copied().collect()
        } else {
            single_kinds.to_vec()
        };
        for kind in kinds {
            let Some(mut reading) = ask(&[command, kind], &[command + 1, kind], 1000)
                .and_then(|payload| parse(&payload, command + 1, kind))
            else {
                continue;
            };
            if reading.left.is_some() || reading.right.is_some() {
                let case_kind = if command == 0x22 && kind == 1 { 2 } else { 10 };
                reading.case =
                    ask(&[command, case_kind], &[command + 1, case_kind], 800).and_then(|p| {
                        let len = if command == 0x22 && case_kind == 10 {
                            5
                        } else {
                            4
                        };
                        (p.len() == len
                            && p[..2] == [command + 1, case_kind]
                            && p[4..].iter().all(|b| *b <= 100))
                        .then(|| level(p[2], p[3], true))
                        .flatten()
                    });
            }
            return Some(reading);
        }
    }
    None
}

fn read(request: &Request) -> Option<Reading> {
    let end = Instant::now() + Duration::from_secs(14);
    for &service in &request.services {
        if !SERVICES.contains(&service) {
            continue;
        }
        let connect_deadline = end.min(Instant::now() + Duration::from_millis(2500));
        let Some(link) = Socket::connect(request.address, service, connect_deadline) else {
            continue;
        };
        let mut session = Session {
            link,
            decoder: Decoder::default(),
            sequence: 0,
            end: end.min(Instant::now() + Duration::from_secs(7)),
            healthy: true,
        };
        if let Some(reading) = query_with(
            |q, want, ms| session.ask(q, want, ms),
            service == SERVICES[1],
            request.earbuds,
        ) {
            return Some(reading);
        }
    }
    None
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
                    "no_reply_backoff"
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

/// Nonblocking to the shared Bluetooth poller. Disconnect removes the slot; a
/// late worker cannot resurrect it or overwrite a later connection generation.
pub(super) fn poll(requests: &[Request]) -> HashMap<u64, Outcome> {
    let jobs = cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .prepare(requests, Instant::now());
    for (request, token) in jobs {
        let address = request.address;
        if std::thread::Builder::new()
            .name("sony-battery".into())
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
