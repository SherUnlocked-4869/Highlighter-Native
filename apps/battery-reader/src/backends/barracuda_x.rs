//! Macronix Barracuda X receiver: documented Airoha battery reads only.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

pub struct BarracudaX;
const LENGTH: usize = 64;
const REPORT: u8 = 1;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x1532
        && i.product_id == 0x0552
        && i.usage_page == 0xff00
        && i.usage == 0
        && i.input_len == LENGTH as u16
        && i.output_len == LENGTH as u16
        && i.feature_len == 0
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.initialized_input_output_report(i, REPORT, LENGTH as u16))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::BarracudaX, i, 0);
    t.name = "Razer Barracuda X".into();
    t.family = DeviceFamily::Headset;
    t
}

fn discover_with(
    interfaces: &[HidInterface],
    prove: impl Fn(&HidInterface) -> bool,
) -> Vec<Target> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .filter(|i| prove(i))
        .map(target)
        .collect()
}

fn valid_target(t: &Target) -> bool {
    t.backend == BackendId::BarracudaX
        && t.address == 0
        && t.hid().is_ok_and(|i| control(i) && t.key == target(i).key)
}

fn command(group: u8, seq: u8, body: &[u8]) -> [u8; LENGTH] {
    let mut p = [0; LENGTH];
    p[..7].copy_from_slice(&[REPORT, 0x80, (4 + body.len()) as u8, 0x50, 0x41, group, seq]);
    p[7..7 + body.len()].copy_from_slice(body);
    p
}

#[derive(Default)]
struct Frames {
    bytes: Vec<u8>,
}
impl Frames {
    fn feed(&mut self, report: &[u8]) -> Vec<Vec<u8>> {
        if report.len() != LENGTH
            || report[..2] != [REPORT, 0x80]
            || usize::from(report[2]) > LENGTH - 3
        {
            return vec![];
        }
        let size = usize::from(report[2]);
        if self.bytes.len() + size > 256 {
            self.bytes.clear();
            return vec![];
        }
        self.bytes.extend_from_slice(&report[3..3 + size]);
        let mut frames = Vec::new();
        loop {
            let Some(start) = self.bytes.windows(2).position(|w| w == [0x50, 0x49]) else {
                let prefix = self.bytes.last() == Some(&0x50);
                self.bytes.clear();
                if prefix {
                    self.bytes.push(0x50);
                }
                break;
            };
            self.bytes.drain(..start);
            if self.bytes.len() < 10 {
                break;
            }
            let size = usize::from(u16::from_le_bytes([self.bytes[8], self.bytes[9]]));
            if size > 64 {
                self.bytes.drain(..2);
                continue;
            }
            if self.bytes.len() < 10 + size {
                break;
            }
            frames.push(self.bytes.drain(..10 + size).collect());
        }
        frames
    }
}

fn remote_ack(frame: &[u8], seq: u8) -> bool {
    frame.len() == 13
        && frame[..3] == [0x50, 0x49, 1]
        && frame[8..10] == [3, 0]
        && frame[10..] == [0x0e, 0x80 | seq, 0]
}

fn value(frame: &[u8], cmd: u8) -> Option<u8> {
    if frame.len() != 14
        || frame[..3] != [0x50, 0x49, 8]
        || frame[8..10] != [4, 0]
        || frame[10..13] != [cmd, 1, 1]
    {
        return None;
    }
    match (cmd, frame[13]) {
        (0x21, percent @ 0..=100) => Some(percent),
        (0x2a, cable @ 0..=1) => Some(cable),
        _ => None,
    }
}

trait Channel {
    fn send(&mut self, packet: &[u8], timeout: u32) -> bool;
    fn receive(&mut self, timeout: u32) -> Option<Vec<u8>>;
}
impl Channel for HidDevice {
    fn send(&mut self, packet: &[u8], timeout: u32) -> bool {
        self.write_output(packet, timeout)
    }
    fn receive(&mut self, timeout: u32) -> Option<Vec<u8>> {
        self.read_report(timeout)
    }
}

struct Reading {
    sample: Option<(Battery, Instant)>,
    needs_restore: bool,
}
struct Session<C> {
    channel: C,
    frames: Frames,
}
impl<C: Channel> Session<C> {
    fn exchange(
        &mut self,
        group: u8,
        body: &[u8],
        timeout: u32,
        matches: impl Fn(&[u8], u8) -> bool,
    ) -> Option<Vec<u8>> {
        static SEQ: AtomicU8 = AtomicU8::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed) % 127 + 1;
        self.frames = Frames::default();
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout));
        if !self
            .channel
            .send(&command(group, seq, body), timeout.min(90))
        {
            return None;
        }
        for _ in 0..32 {
            let left = deadline.checked_duration_since(Instant::now())?;
            let report = self.channel.receive(left.as_millis().max(1) as u32)?;
            if let Some(frame) = self
                .frames
                .feed(&report)
                .into_iter()
                .find(|f| matches(f, seq))
            {
                return Some(frame);
            }
        }
        None
    }

    fn handshake(&mut self) -> bool {
        let mut p = [0; LENGTH];
        p[..2].copy_from_slice(&[REPORT, 0x40]);
        let deadline = Instant::now() + Duration::from_millis(150);
        if !self.channel.send(&p, 80) {
            return false;
        }
        for _ in 0..32 {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Some(r) = self.channel.receive(left.as_millis().max(1) as u32) else {
                break;
            };
            if r.len() == LENGTH && r[..4] == [REPORT, 0x40, 1, 1] {
                return true;
            }
        }
        false
    }

    fn remote(&mut self, on: bool) -> bool {
        self.exchange(0x0e, &[2, 0xe1, u8::from(on)], 120, remote_ack)
            .is_some()
    }

    fn restore(&mut self) -> bool {
        // Exiting is idempotent; retry it once, never replay entering or a GET.
        self.remote(false) || self.remote(false)
    }

    fn get(&mut self, cmd: u8) -> Option<u8> {
        self.exchange(8, &[3, cmd, 0, 0], 120, |f, _| value(f, cmd).is_some())
            .and_then(|f| value(&f, cmd))
    }

    fn read(&mut self, restore_first: bool) -> Reading {
        let ready = self.handshake();
        if restore_first && !self.restore() {
            return Reading {
                sample: None,
                needs_restore: true,
            };
        }
        if !ready {
            return Reading {
                sample: None,
                needs_restore: false,
            };
        }
        let sample = (|| {
            if !self.remote(true) {
                return None;
            }
            // Some receivers expose only Octans' RACE voltage response.
            // Share the existing tunnel and always run its restore path below.
            let percent = self.get(0x21);
            let mut voltage_mv = None;
            let mut estimated_percent = None;
            if percent.is_none() {
                let frame = self.exchange(6, &[1, 0, 0x31], 140, |f, seq| {
                    f.len() >= 15 && f[10..13] == [6, 0x80 | seq, 0]
                })?;
                let mv = u16::from_le_bytes([frame[13], frame[14]]);
                extern "C" {
                    fn battery_barracuda_level(mv: u16) -> i32;
                }
                let level = unsafe { battery_barracuda_level(mv) };
                if !(0..=100).contains(&level) {
                    return None;
                }
                voltage_mv = Some(mv);
                estimated_percent = Some(level as u8);
            }
            let measured = Instant::now();
            let charging = None;
            Some((
                Battery {
                    percent,
                    estimated_percent,
                    charging,
                    voltage_mv,
                    approximate: percent.is_none(),
                    level: None,
                },
                measured,
            ))
        })();
        // A timed-out write may still have reached the receiver. Always exit
        // forwarding, and never publish success when the exit is unconfirmed.
        let restored = self.restore();
        Reading {
            sample: if restored { sample } else { None },
            needs_restore: !restored,
        }
    }
}

#[derive(Default)]
struct Gate {
    sample: Option<Snapshot>,
    next: Option<Instant>,
    failures: u8,
    needs_restore: bool,
}
impl Gate {
    fn read_with(
        &mut self,
        t: &Target,
        now: Instant,
        read: impl FnOnce(bool) -> Reading,
    ) -> Result<Snapshot, String> {
        if !valid_target(t) {
            return Err(UNAVAILABLE.into());
        }
        if self.next.is_some_and(|next| now < next) {
            return self.sample.clone().ok_or_else(|| UNAVAILABLE.into());
        }
        let reading = read(self.needs_restore);
        self.needs_restore = reading.needs_restore;
        if let Some((battery, measured)) = reading.sample.filter(|_| !reading.needs_restore) {
            let mut verified = target(t.hid()?);
            verified.verified_identity = true;
            self.sample = Some(Snapshot {
                target: verified,
                battery: Some(battery),
                battery_at: Some(measured),
                connected: true,
                battery_unavailable: false,
                dpi: Dpi::default(),
                polling_rate: Default::default(),
                sensor_mode: Default::default(),
            });
            self.failures = 0;
        } else {
            self.failures = self.failures.saturating_add(1);
        }
        let seconds = if self.needs_restore {
            60
        } else {
            60u64
                .saturating_mul(1 << self.failures.saturating_sub(1).min(4))
                .min(600)
        };
        self.next = Some(now + Duration::from_secs(seconds));
        self.sample.clone().ok_or_else(|| UNAVAILABLE.into())
    }
}

fn gate(path: &str) -> Arc<Mutex<Gate>> {
    static GATES: OnceLock<Mutex<BTreeMap<String, Arc<Mutex<Gate>>>>> = OnceLock::new();
    let mut gates = GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    gates.entry(path.to_ascii_lowercase()).or_default().clone()
}

impl DeviceBackend for BarracudaX {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |i| proven(api, i)))
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        if !valid_target(t) || !proven(api, t.hid()?) {
            return Err(UNAVAILABLE.into());
        }
        let i = t.hid()?;
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let gate = gate(&i.path);
        let mut gate = gate.lock().unwrap_or_else(|p| p.into_inner());
        let started = Instant::now();
        let queried = !gate.next.is_some_and(|next| started < next);
        let result = gate.read_with(t, started, |restore| {
            let Ok(device) = HidDevice::open(i) else {
                return Reading {
                    sample: None,
                    needs_restore: restore,
                };
            };
            Session {
                channel: device,
                frames: Frames::default(),
            }
            .read(restore)
        });
        if queried {
            let measured = result.as_ref().ok().and_then(|s| s.battery_at);
            let fresh = measured.is_some_and(|at| at >= started);
            trace::record_sample(
                i,
                BackendId::BarracudaX,
                if gate.needs_restore {
                    "restore-unconfirmed"
                } else {
                    "query-battery"
                },
                1,
                0x21,
                LENGTH,
                if fresh { LENGTH } else { 0 },
                started,
                if fresh {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
                measured,
            );
        }
        result
    }
}
