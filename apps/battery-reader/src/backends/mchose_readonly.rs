//! Additional MCHOSE battery-only Feature protocols; no configuration commands.
//! Sources and admitted USB identities are pinned in docs/PROTOCOLS.md.
use super::feature::FeatureChannel;
use super::*;
use std::time::{Duration, Instant};

pub struct MchoseReadonly;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    LegacyA5,
    Realtek,
    Mchose5253,
    A5V2,
    Ultra,
}

// The first A5 Ultra shares a receiver PID with A5 V2, but returns a different
// status identity. Keep the existing notification-gated A5 V2 path disjoint.
pub(super) fn first_a5_ultra(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837
        && i.product_id == 0x100c
        && i.product.trim().eq_ignore_ascii_case("a5 ultra")
}

// Issue #29's AX5 receiver uses the old A5 command on one Feature-only
// collection. Other AX5 identities (including 0BDA:4762) are different paths.
fn ax5_receiver(i: &HidInterface) -> bool {
    if (i.vendor_id, i.product_id, i.usage_page, i.usage) != (0x2023, 0xf024, 0xffff, 0)
        || (i.input_len, i.output_len, i.feature_len) != (0, 0, 65)
        || !i.product.trim().eq_ignore_ascii_case("MCHOSE AX5 2.4G")
    {
        return false;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1].contains('\\')
        || parts[2].contains('\\')
    {
        return false;
    }
    // Match hardware fields, not an MI substring in an instance or class name.
    [("vid_", "vid_2023"), ("pid_", "pid_f024"), ("mi_", "mi_02")]
        .into_iter()
        .all(|(prefix, expected)| {
            let mut fields = parts[1]
                .split('&')
                .filter(|field| field.starts_with(prefix));
            fields.next() == Some(expected) && fields.next().is_none()
        })
}

fn protocol(i: &HidInterface) -> Option<Protocol> {
    match (i.vendor_id, i.product_id) {
        (0x2023, 0xf013 | 0xf015 | 0xf018 | 0xf017 | 0xf019) if i.usage_page == 0xffff => {
            Some(Protocol::LegacyA5)
        }
        _ if ax5_receiver(i) => Some(Protocol::LegacyA5),
        _ if i.usage_page != 0xff01 || i.usage != 1 => None,
        (0x3837, 0x1001 | 0x100a | 0x1012) => Some(Protocol::Realtek),
        (0x5253, 0x1021) => Some(Protocol::Mchose5253),
        (0x41e4, 0x1101 | 0x1102) => Some(Protocol::A5V2),
        _ if first_a5_ultra(i) => Some(Protocol::Ultra),
        (0x0bda, 0x4762)
            if matches!(
                i.product.trim().to_ascii_lowercase().as_str(),
                "a5 ultra" | "mchose a5 ultra" | "g3 mouse 8k"
            ) =>
        {
            Some(Protocol::Ultra)
        }
        _ => None,
    }
}

fn control(i: &HidInterface) -> bool {
    protocol(i).is_some() && i.feature_len == 65
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        other.vendor_id == i.vendor_id
                            && other.product_id == i.product_id
                            && other.usage_page == i.usage_page
                            && other.usage == i.usage
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn reports_with(p: Protocol, mut proven: impl FnMut(u8, u16) -> bool) -> Vec<(u8, u16)> {
    let reports: &[(u8, u16)] = match p {
        Protocol::LegacyA5 => &[(0, 65)],
        Protocol::Ultra => &[(0x11, 21)],
        Protocol::Realtek | Protocol::Mchose5253 | Protocol::A5V2 => &[(0x12, 65), (0x11, 21)],
    };
    reports
        .iter()
        .copied()
        .filter(|&(id, length)| proven(id, length))
        .collect()
}

fn reports(api: &HidApi, i: &HidInterface) -> Vec<(u8, u16)> {
    // The measured A7 Pro has a dedicated link/identity check. Keep the
    // generic 5253 fallback for the other receiver/descriptor variants.
    if !control(i) || mchose_mouse::handles_a7_pro(api, i) {
        return Vec::new();
    }
    let Some(d) = descriptor::Descriptor::open(api, i) else {
        return Vec::new();
    };
    reports_with(protocol(i).unwrap(), |id, length| {
        d.feature_byte_report(i, id, length)
    })
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::MchoseReadonly, i, 0);
    t.family = DeviceFamily::Mouse;
    t.name = match protocol(i) {
        Some(Protocol::LegacyA5) if i.product_id == 0xf024 => i.product.trim().into(),
        Some(Protocol::LegacyA5) => "MCHOSE A5 Pro / Pro Max".into(),
        Some(Protocol::A5V2) => "MCHOSE A5 V2 Ultra".into(),
        _ if !i.product.trim().is_empty() => i.product.trim().into(),
        _ => "MCHOSE Mouse".into(),
    };
    t
}

fn request(p: Protocol, report: u8, length: u16) -> Vec<u8> {
    let mut packet = vec![if p == Protocol::LegacyA5 { 0 } else { 0xff }; usize::from(length)];
    if p == Protocol::LegacyA5 {
        packet[..7].copy_from_slice(&[0, 0, 0, 2, 2, 0, 0x83]);
    } else {
        packet[0] = report;
        packet[1] = 0xf9;
    }
    packet
}

fn battery(p: Protocol, report: u8, frame: &[u8]) -> Option<Battery> {
    let (level, charge) = if p == Protocol::LegacyA5 {
        if report != 0 || frame.len() > 65 {
            return None;
        }
        let body = if frame.first() == Some(&0) {
            frame.get(1..)?
        } else {
            frame
        };
        if body.len() < 8 || body[0] != 0xa1 || body[4..6] != [0, 0x83] {
            return None;
        }
        (body[7], body[6])
    } else {
        let length = match report {
            0x11 => 21,
            0x12 if p != Protocol::Ultra => 65,
            _ => return None,
        };
        if !(13..=length).contains(&frame.len()) || frame[..2] != [report, 0xf9] {
            return None;
        }
        let vid = u16::from_le_bytes([!frame[2], !frame[3]]);
        let model = u16::from_le_bytes([!frame[4], !frame[5]]);
        let identity = match p {
            Protocol::Ultra => matches!(vid, 0x0001 | 0x0bda) && model == 0x4762,
            Protocol::A5V2 => {
                matches!(vid, 0x41e4 | 0x3837) && matches!(model, 0x1101 | 0x1102 | 0x100c)
            }
            Protocol::Realtek => matches!(vid, 0x41e4 | 0x3837) && !matches!(model, 0 | 0xffff),
            Protocol::Mchose5253 => matches!(vid, 0x5253 | 0x3837) && !matches!(model, 0 | 0xffff),
            Protocol::LegacyA5 => false,
        };
        if !identity {
            return None;
        }
        (!frame[11], !frame[12])
    };
    // RF zero is an asleep placeholder on these families. Never clamp FF or
    // promote an echoed/all-zero status to a fresh measurement.
    if !(1..=100).contains(&level) {
        return None;
    }
    Some(Battery {
        percent: Some(level),
        charging: match charge {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

trait Transport {
    fn now(&self) -> Instant;
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String>;
    fn receive(&mut self, report: u8, timeout: u32) -> Result<Vec<u8>, String>;
    fn pause(&mut self, duration: Duration);
}

struct Native(FeatureChannel);
impl Transport for Native {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String> {
        self.0.send(packet, timeout)
    }
    fn receive(&mut self, report: u8, timeout: u32) -> Result<Vec<u8>, String> {
        self.0.receive_raw(report, timeout)
    }
    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

fn remaining(deadline: Instant, now: Instant) -> Option<u32> {
    let ms = deadline.checked_duration_since(now)?.as_millis().min(200) as u32;
    (ms > 0).then_some(ms)
}

fn query_with(
    p: Protocol,
    report: u8,
    length: u16,
    deadline: Instant,
    io: &mut impl Transport,
) -> Option<Battery> {
    let packet = request(p, report, length);
    for _ in 0..3 {
        io.send(&packet, remaining(deadline, io.now())?).ok()?;
        let pause = Duration::from_millis(if p == Protocol::LegacyA5 { 34 } else { 120 });
        if deadline.checked_duration_since(io.now())? <= pause {
            return None;
        }
        io.pause(pause);
        let frame = io.receive(report, remaining(deadline, io.now())?).ok();
        if io.now() >= deadline {
            return None;
        }
        if let Some(value) = frame.as_deref().and_then(|r| battery(p, report, r)) {
            return Some(value);
        }
    }
    None
}

fn read_with(
    t: &Target,
    available: &[(u8, u16)],
    mut query: impl FnMut(Protocol, u8, u16) -> Option<Battery>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::MchoseReadonly
        || t.address != 0
        || !control(i)
        || t.key != target(i).key
    {
        return Err(UNAVAILABLE.into());
    }
    let p = protocol(i).ok_or(UNAVAILABLE)?;
    // Intersect with the fixed protocol list: even a bad caller cannot send
    // configuration commands or an unproved report through this reader.
    let battery = reports_with(p, |id, length| available.contains(&(id, length)))
        .into_iter()
        .find_map(|(id, length)| query(p, id, length))
        .ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for MchoseReadonly {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| !reports(api, i).is_empty())
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::MchoseReadonly {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let current = candidates(&interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&i.path)
                    && current.serial == i.serial
                    && protocol(current) == protocol(i)
            })
            .ok_or(UNAVAILABLE)?;
        let available = reports(api, current);
        let deadline = Instant::now() + Duration::from_millis(1800);
        read_with(t, &available, |p, report, length| {
            let started = Instant::now();
            let mut io =
                Native(FeatureChannel::open_with_length(current, usize::from(length)).ok()?);
            let sample = query_with(p, report, length, deadline, &mut io);
            trace::record(
                current,
                BackendId::MchoseReadonly,
                "query-battery",
                u16::from(report),
                if p == Protocol::LegacyA5 { 0x83 } else { 6 },
                usize::from(length),
                0,
                started,
                if sample.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            sample
        })
    }
}
