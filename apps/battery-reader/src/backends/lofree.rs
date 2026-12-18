//! HYZEN receiver battery transactions, limited to online and battery queries.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct Lofree;

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x388d
        && i.product_id == 0x0025
        && i.usage_page == 0xff1c
        && i.usage == 0x92
        && i.input_len == 32
        && i.output_len == 32
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    // The official driver suppresses receiver queries while a wired HYZEN is
    // present. There is no proven receiver/cable pairing ID, so do not guess it.
    if interfaces
        .iter()
        .any(|i| i.vendor_id == 0x388d && i.product_id == 0x0024)
    {
        return Vec::new();
    }
    interfaces.iter().filter(|i| control(i)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Start,
    Data(u8),
    End,
}

impl Phase {
    fn command(self) -> u8 {
        match self {
            Self::Start => 1,
            Self::End => 2,
            Self::Data(cmd) => cmd,
        }
    }
    fn packet(self) -> [u8; 32] {
        let mut packet = [0; 32];
        packet[0] = 4;
        packet[3] = self.command();
        packet
    }
}

fn reply(frame: &[u8], phase: Phase) -> Option<u8> {
    if frame.len() != 32 || frame[0] != 4 {
        return None;
    }
    match phase {
        Phase::Start | Phase::End => (frame[3] == phase.command()).then_some(0),
        Phase::Data(command) => {
            // Byte 4 is payload size, 5/6 is the offset and data starts at 8.
            // Require actual payload, not the zero-length request echo. Unlike
            // the reference's loose first-byte read, a malformed size is ignored.
            if !matches!(command, 0xaa | 0x1a)
                || ![0, command].contains(&frame[3])
                || !(1..=24).contains(&frame[4])
                || frame[5..7] != [0, 0]
            {
                return None;
            }
            let value = frame[8];
            match command {
                0xaa if value <= 1 => Some(value),
                0x1a if value <= 100 => Some(value),
                _ => None,
            }
        }
    }
}

trait Channel {
    fn exchange(&mut self, phase: Phase, timeout: u32) -> Option<u8>;
}

struct Session<'a> {
    device: HidDevice,
    interface: &'a HidInterface,
}

impl Channel for Session<'_> {
    fn exchange(&mut self, phase: Phase, timeout: u32) -> Option<u8> {
        let started = Instant::now();
        let response = self
            .device
            .transact(&phase.packet(), timeout, |r| reply(r, phase).is_some());
        trace::record(
            self.interface,
            BackendId::Lofree,
            match phase {
                Phase::Start => "start-query",
                Phase::Data(0xaa) => "query-connection",
                Phase::Data(_) => "query-battery",
                Phase::End => "end-query",
            },
            4,
            phase.command(),
            32,
            response.as_ref().map_or(0, Vec::len),
            started,
            if response.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        response.as_deref().and_then(|r| reply(r, phase))
    }
}

fn transaction(channel: &mut impl Channel, command: u8) -> Option<u8> {
    if !matches!(command, 0xaa | 0x1a) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(2700);
    let started = channel.exchange(Phase::Start, 900).is_some();
    let value = if started {
        deadline
            .checked_duration_since(Instant::now())
            .and_then(|left| {
                channel.exchange(Phase::Data(command), left.as_millis().clamp(1, 1800) as u32)
            })
    } else {
        None
    };
    // A delivered START may lose its acknowledgement. Always attempt END, even
    // after timeout, but do not publish data unless both data and END succeed.
    let ended = channel.exchange(Phase::End, 300).is_some();
    ended.then_some(value).flatten()
}

struct Sample {
    connected: bool,
    percent: Option<u8>,
    measured: Option<Instant>,
}

fn sample(channel: &mut impl Channel) -> Option<Sample> {
    let connected = transaction(channel, 0xaa)? == 1;
    let mut sample = Sample {
        connected,
        percent: None,
        measured: None,
    };
    if !connected {
        return Some(sample);
    }
    let Some(percent) = transaction(channel, 0x1a) else {
        return Some(sample);
    };
    let measured = Instant::now();
    match transaction(channel, 0xaa) {
        Some(1) => {
            sample.percent = Some(percent);
            sample.measured = Some(measured);
        }
        Some(0) => sample.connected = false,
        _ => (),
    }
    Some(sample)
}

impl DeviceBackend for Lofree {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .map(|i| {
                let mut target = Target::new(BackendId::Lofree, i, 0);
                target.name = "Lofree HYZEN".into();
                target.family = DeviceFamily::Keyboard;
                target
            })
            .collect())
    }

    fn read(&self, _: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if !control(interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut channel = Session {
            device: HidDevice::open(interface)?,
            interface,
        };
        let sample = sample(&mut channel)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let battery = sample.percent.map(|percent| Battery {
            percent: Some(percent),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        });
        Ok(Snapshot {
            target: target.clone(),
            battery,
            battery_at: sample.measured,
            battery_unavailable: !sample.connected,
            connected: sample.connected,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        })
    }
}
