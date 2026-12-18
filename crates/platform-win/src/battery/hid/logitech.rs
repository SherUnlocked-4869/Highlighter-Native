//! Read-only HID++ feature discovery. Each receiver slot has its own feature
//! indices. Never carry an index or a display name over to the next slot.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};

pub(super) fn identify(i: &Interface) -> Option<u8> {
    if i.vid != 0x046d {
        return None;
    }
    match (i.caps.UsagePage, i.caps.Usage) {
        (0xff00, 2) | (0xff43, 0x202) if i.pair(20, 0x11) => Some(0x11),
        (0x0c, 1) if i.pid == 0x0ac4 && i.pair(20, 0x11) => Some(0x11),
        (0xff00, 1) if i.pair(7, 0x10) => Some(0x10),
        _ => None,
    }
}

struct Session<'a> {
    ch: &'a Channel,
    report: u8,
    slot: u8,
}

enum Reply {
    Data(Vec<u8>),
    Error(u8, u8),
}

impl Session<'_> {
    fn request(&self, feature: u8, function: u8, params: &[u8]) -> Option<Reply> {
        static TOKEN: AtomicU8 = AtomicU8::new(0);
        let token = TOKEN.fetch_add(1, Ordering::Relaxed) % 15 + 1;
        let tag = function << 4 | token;
        let mut packet = [0; 7];
        packet[..4].copy_from_slice(&[self.report, self.slot, feature, tag]);
        packet.get_mut(4..4 + params.len())?.copy_from_slice(params);
        self.ch.exchange(&packet, |r| {
            let length = match r[0] {
                0x10 => 7,
                0x11 => 20,
                _ => return None,
            };
            if r.len() < length || r[1] != self.slot {
                return None;
            }
            if r[2..4] == [feature, tag] {
                Some(Reply::Data(r[4..length].to_vec()))
            } else if matches!(r[2], 0x8f | 0xff) && r[3..5] == [feature, tag] {
                Some(Reply::Error(r[2], r[5]))
            } else {
                None
            }
        })
    }

    fn get(&self, feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
        match self.request(feature, function, params)? {
            Reply::Data(data) => Some(data),
            Reply::Error(..) => None,
        }
    }

    fn lookup(&self, id: u16) -> Option<u8> {
        let index = self.get(0, 0, &id.to_be_bytes())?[0];
        // High sub-IDs are reserved for register traffic, not features.
        (1..=0x7f).contains(&index).then_some(index)
    }

    fn gauge(&self) -> Option<Level> {
        let mut coarse = None;
        for (id, function) in [(0x1004, 1), (0x1000, 0)] {
            let Some(data) = self
                .lookup(id)
                .and_then(|index| self.get(index, function, &[]))
            else {
                continue;
            };
            if data[2] > 4 || data[0] > 100 {
                continue;
            }
            if data[0] > 0 {
                return Some(Level::Percent(data[0]));
            }
            // A zero discharge level can mean only a coarse indication is available.
            if data[2] == 3 {
                coarse = Some(Level::Bars(4, 4));
            } else if id == 0x1004 && matches!(data[1], 1 | 2 | 4 | 8) {
                coarse = Some(Level::Bars(data[1].trailing_zeros() as u8 + 1, 4));
            }
        }
        if coarse.is_some() {
            return coarse;
        }
        for id in [0x1001, 0x1f20] {
            let Some(data) = self.lookup(id).and_then(|index| self.get(index, 0, &[])) else {
                continue;
            };
            // The ADC's online bit must be set. A charging cell's voltage
            // cannot be used as an estimate of its remaining capacity.
            if (id == 0x1f20 && data[2] & 3 != 1) || (id == 0x1001 && data[2] & 0x80 != 0) {
                continue;
            }
            if let Some(percent) = estimate(u16::from_be_bytes([data[0], data[1]])) {
                return Some(Level::Estimated(percent));
            }
        }
        None
    }

    fn identity(&self, name: &mut String, kind: &mut Kind) -> Option<()> {
        let feature = self.lookup(5)?;
        if let Some(data) = self.get(feature, 2, &[]) {
            *kind = match data[0] {
                0 | 2 => Kind::Keyboard,
                3..=5 => Kind::Mouse,
                8 => Kind::Headphones,
                12 => Kind::Gamepad,
                _ => *kind,
            };
        }
        let length = usize::from(self.get(feature, 0, &[])?[0]);
        if !(1..=64).contains(&length) {
            return None;
        }
        let mut bytes = Vec::with_capacity(length);
        while bytes.len() < length {
            let part = self.get(feature, 1, &[bytes.len() as u8])?;
            bytes.extend_from_slice(&part[..part.len().min(length - bytes.len())]);
        }
        let model = std::str::from_utf8(&bytes).ok()?.trim_matches('\0').trim();
        if !model.is_empty() && !model.chars().any(char::is_control) {
            *name = model.to_owned();
        }
        Some(())
    }

    fn legacy(&self) -> Option<Level> {
        if self.report != 0x10 {
            return None;
        }
        for register in [0x0d, 7] {
            let value = self
                .ch
                .exchange(&[0x10, self.slot, 0x81, register], |r| {
                    if r.starts_with(&[0x10, self.slot, 0x81, register]) {
                        Some(Some(r[4]))
                    } else if r.starts_with(&[0x10, self.slot, 0x8f, 0x81, register]) {
                        Some(None)
                    } else {
                        None
                    }
                })
                .flatten();
            match (register, value) {
                (0x0d, Some(p @ 0..=100)) => return Some(Level::Percent(p)),
                (7, Some(v @ (1 | 3 | 5 | 7))) => return Some(Level::Bars(v.div_ceil(2), 4)),
                _ => (),
            }
        }
        None
    }

    fn device(&self, mut name: String, mut kind: Kind) -> Option<Device> {
        let level = match self.request(0, 1, &[0, 0, 0x5a])? {
            Reply::Data(pong) if pong[0] >= 2 && pong[2] == 0x5a => {
                let level = self.gauge()?;
                let _ = self.identity(&mut name, &mut kind);
                level
            }
            Reply::Error(0x8f, 1) => self.legacy()?,
            _ => return None,
        };
        Some(Device {
            name,
            kind,
            level,
            container: None,
        })
    }
}

// Piecewise interpolation of the HID++ discharge curve documented by
// Solaar and X-Battery. Millivolts are never displayed as exact percentages.
fn estimate(mv: u16) -> Option<u8> {
    if !(3000..=4500).contains(&mv) {
        return None;
    }
    let mut lower = (3500u16, 0u16);
    if mv <= lower.0 {
        return Some(0);
    }
    for upper in [
        (3579, 2),
        (3646, 5),
        (3671, 10),
        (3717, 20),
        (3751, 30),
        (3778, 40),
        (3811, 50),
        (3859, 60),
        (3922, 70),
        (3989, 80),
        (4067, 90),
        (4186, 100),
    ] {
        if mv <= upper.0 {
            let span = upper.0 - lower.0;
            return Some(
                (lower.1 + ((mv - lower.0) * (upper.1 - lower.1) + span / 2) / span) as u8,
            );
        }
        lower = upper;
    }
    Some(100)
}

pub(super) fn read(
    ch: &mut Channel,
    report: u8,
    pid: u16,
    name: String,
    bluetooth: bool,
    emit: &mut impl FnMut(Device),
) {
    let receiver = !bluetooth && (0xc500..=0xc5ff).contains(&pid);
    let slots = if receiver {
        1..=6
    } else if bluetooth {
        0..=0
    } else {
        0xff..=0xff
    };
    let end = ch.deadline;
    for slot in slots {
        let now = Instant::now();
        if now >= end {
            break;
        }
        // An empty pairing slot must not consume the rest of the scan.
        ch.deadline = if receiver {
            now + (end - now) / u32::from(7u8 - slot)
        } else {
            end.min(now + Duration::from_millis(320))
        };
        let label = if receiver {
            format!("Logitech #{slot}")
        } else if name.is_empty() {
            "Logitech".into()
        } else {
            name.clone()
        };
        let kind = if (0x0a00..=0x0aff).contains(&pid) {
            Kind::Headphones
        } else {
            Kind::Peripheral
        };
        let session = Session { ch, report, slot };
        if let Some(device) = session.device(label, kind) {
            emit(device);
        }
    }
}
