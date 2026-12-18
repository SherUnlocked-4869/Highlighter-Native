//! DualSense battery input reports. No Output or SetFeature commands are sent.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct DualSense;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Usb,
    Bluetooth,
}

impl Transport {
    fn report_id(self) -> u8 {
        match self {
            Self::Usb => 0x01,
            Self::Bluetooth => 0x31,
        }
    }
    fn length(self) -> usize {
        match self {
            Self::Usb => 64,
            Self::Bluetooth => 78,
        }
    }
}

fn control(i: &HidInterface) -> Option<(&'static str, Transport)> {
    if i.vendor_id != 0x054c || i.usage_page != 1 || i.usage != 5 {
        return None;
    }
    let name = match i.product_id {
        0x0ce6 => "Sony DualSense",
        0x0df2 => "Sony DualSense Edge",
        _ => return None,
    };
    let transport = match i.input_len {
        64 => Transport::Usb,
        78 => Transport::Bluetooth,
        _ => return None,
    };
    Some((name, transport))
}

fn crc32(seed: u8, bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in std::iter::once(&seed).chain(bytes) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn valid_crc(seed: u8, frame: &[u8]) -> bool {
    let Some(offset) = frame.len().checked_sub(4) else {
        return false;
    };
    crc32(seed, &frame[..offset]) == u32::from_le_bytes(frame[offset..].try_into().unwrap())
}

#[derive(Debug, PartialEq, Eq)]
struct Report {
    battery: Option<Battery>,
}

fn status(frame: &[u8], transport: Transport) -> Option<Report> {
    if frame.len() != transport.length() || frame[0] != transport.report_id() {
        return None;
    }
    if transport == Transport::Bluetooth && !valid_crc(0xa1, frame) {
        return None;
    }
    let status = frame[if transport == Transport::Usb { 53 } else { 54 }];
    let raw = status & 0x0f;
    let charging = status >> 4;
    let estimated = match charging {
        0 | 1 if raw <= 10 => (raw * 10 + 5).min(100),
        2 => 100,
        // These report an electrical / temperature / charging fault, not empty charge.
        0xa | 0xb | 0xf => return Some(Report { battery: None }),
        _ => return None,
    };
    let level = match estimated {
        0..=9 => BatteryLevel::Critical,
        10..=20 => BatteryLevel::Low,
        21..=50 => BatteryLevel::Medium,
        51..=99 => BatteryLevel::Good,
        _ => BatteryLevel::Full,
    };
    Some(Report {
        battery: Some(Battery {
            percent: None,
            estimated_percent: Some(estimated),
            charging: Some(charging == 1),
            voltage_mv: None,
            approximate: true,
            level: Some(level),
        }),
    })
}

#[derive(Default)]
struct InputBatch {
    report: Option<Report>,
    bytes: usize,
    minimal: bool,
}

fn receive_status(
    transport: Transport,
    timeout: u32,
    stop_on_minimal: bool,
    mut receive: impl FnMut(u32) -> Option<Vec<u8>>,
) -> InputBatch {
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout));
    let mut batch = InputBatch::default();
    // Bound both elapsed time and a stream of immediately available invalid reports.
    for _ in 0..64 {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let Some(frame) = receive(left.as_millis().max(1) as u32) else {
            break;
        };
        batch.bytes = frame.len();
        if transport == Transport::Bluetooth && frame.first() == Some(&1) {
            // Windows can pad the short Bluetooth control report to the descriptor size.
            // It has no battery field, even when the padded length is 78 bytes.
            batch.minimal = true;
            if stop_on_minimal {
                break;
            }
            continue;
        }
        batch.report = status(&frame, transport);
        if batch.report.is_some() {
            break;
        }
    }
    batch
}

fn calibration_valid(frame: &[u8]) -> bool {
    frame.len() == 41 && frame[0] == 5 && valid_crc(0xa3, frame)
}

fn snapshot(target: &Target, report: Report, received: Instant) -> Snapshot {
    Snapshot {
        target: target.clone(),
        connected: true,
        battery_unavailable: false,
        battery_at: report.battery.as_ref().map(|_| received),
        battery: report.battery,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

impl DeviceBackend for DualSense {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(interfaces
            .iter()
            .filter_map(|i| {
                let (name, _) = control(i)?;
                let mut target = Target::new(BackendId::DualSense, i, 0);
                target.name = name.into();
                target.family = DeviceFamily::Gamepad;
                Some(target)
            })
            .collect())
    }

    fn read(&self, _: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let (_, transport) = control(target.hid()?)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let lock = channel::lock(&target.hid()?.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open_read_only(target.hid()?)?;
        let started = Instant::now();
        let mut batch = receive_status(transport, 300, true, |timeout| device.read_report(timeout));
        if batch.minimal {
            // A GET of calibration data requests extended Bluetooth reports. Do this
            // only after observing minimal mode; never send rumble, LED or setup output.
            let feature_started = Instant::now();
            let calibration = feature::FeatureChannel::open_with_length(target.hid()?, 41)
                .and_then(|mut channel| channel.receive(5, 250));
            trace::record(
                target.hid()?,
                BackendId::DualSense,
                "get-calibration",
                0,
                5,
                41,
                calibration.as_ref().map_or(0, Vec::len),
                feature_started,
                match &calibration {
                    Ok(frame) if calibration_valid(frame) => trace::Outcome::Ok,
                    Ok(_) => trace::Outcome::InvalidData,
                    Err(_) => trace::Outcome::NoReply,
                },
            );
            // Input reports are independently checked even if the feature read fails.
            // Skip queued minimal frames while waiting for the first extended report.
            batch = receive_status(transport, 300, false, |timeout| device.read_report(timeout));
        }
        let outcome = match &batch.report {
            Some(Report { battery: Some(_) }) => trace::Outcome::Ok,
            Some(_) => trace::Outcome::InvalidData,
            None if batch.bytes > 0 => trace::Outcome::InvalidData,
            None => trace::Outcome::NoReply,
        };
        trace::record(
            target.hid()?,
            BackendId::DualSense,
            "input-battery",
            0,
            transport.report_id(),
            0,
            batch.bytes,
            started,
            outcome,
        );
        let report = batch
            .report
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        Ok(snapshot(target, report, Instant::now()))
    }
}
