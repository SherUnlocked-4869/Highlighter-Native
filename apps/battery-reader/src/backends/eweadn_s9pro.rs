//! Read-only EWEADN S9 PRO 8K receiver battery query.
//!
//! The receiver is selected only when a runtime descriptor independently proves
//! Feature report `03` is 64 bytes on one of the two reviewed vendor pages.
//! No UUID, wireless-online, reset, settings, pairing or firmware command is
//! reachable from this backend.

use super::*;
use std::time::{Duration, Instant};

pub struct EweadnS9Pro;

const REPORT_ID: u8 = 0x03;
const REPORT_BYTES: usize = 64;
const TRANSFER_TIMEOUT_MS: u32 = 600;
const RECEIVE_DELAY_MS: u64 = 100;

fn supported(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x372e
        && interface.product_id == 0x1026
        && interface.usage == 1
        && matches!(interface.usage_page, 0xff00 | 0xff06)
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    supported(interface)
        && descriptor::Descriptor::open(api, interface)
            .is_some_and(|caps| caps.feature_byte_report(interface, REPORT_ID, REPORT_BYTES as u16))
}

fn candidates<'a>(api: &HidApi, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            proven(api, interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        proven(api, other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn request() -> [u8; REPORT_BYTES] {
    let mut frame = [0; REPORT_BYTES];
    frame[..7].copy_from_slice(&[REPORT_ID, 0x20, 0x50, 0, 0, 0x4f, 0x81]);
    frame
}

fn battery(reply: &[u8]) -> Option<Battery> {
    let (level, charging) = if reply.len() == 16 {
        if reply[0] != REPORT_ID || reply[1] != 0x50 || reply[2] != 0 || reply[5] != 1 {
            return None;
        }
        let level = reply[6] & 0x7f;
        if !(1..=100).contains(&level) {
            return None;
        }
        (level, reply[6] & 0x80 != 0)
    } else if reply.len() == REPORT_BYTES {
        if reply[0] != REPORT_ID
            || reply[2] != 0
            || reply[4] != 0
            || !(7..=REPORT_BYTES as u8 - 6).contains(&reply[3])
        {
            return None;
        }
        let level = reply[6] & 0x7f;
        if level > 100 {
            return None;
        }
        (level, reply[6] & 0x80 != 0)
    } else {
        return None;
    };
    Some(Battery {
        percent: Some(level),
        estimated_percent: None,
        charging: Some(charging),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::EweadnS9Pro, interface, 0);
    target.name = "EWEADN S9 PRO 8K".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u8, u32) -> Result<Vec<u8>, String>,
) -> Result<Snapshot, String> {
    if !supported(target.hid()?) {
        return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
    }
    let reply = exchange(&request(), REPORT_ID, TRANSFER_TIMEOUT_MS)?;
    let battery = battery(&reply).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for EweadnS9Pro {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(api, interfaces)
            .into_iter()
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::EweadnS9Pro || !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        read_with(target, |request, report_id, timeout| {
            let started = Instant::now();
            let result = (|| {
                let mut channel =
                    feature::FeatureChannel::open_with_length(interface, REPORT_BYTES)?;
                channel.send(request, timeout)?;
                std::thread::sleep(Duration::from_millis(RECEIVE_DELAY_MS));
                channel.receive(report_id, timeout)
            })();
            trace::record(
                interface,
                BackendId::EweadnS9Pro,
                "query-battery",
                u16::from(REPORT_ID),
                0x4f,
                REPORT_BYTES,
                result.as_ref().map_or(0, Vec::len),
                started,
                match result.as_deref() {
                    Ok(reply) if battery(reply).is_some() => trace::Outcome::Ok,
                    Ok(_) => trace::Outcome::InvalidData,
                    Err(_) => trace::Outcome::NoReply,
                },
            );
            result
        })
    }
}
