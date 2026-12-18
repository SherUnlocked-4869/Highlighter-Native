//! Read-only EWEADN S9 receiver using its isolated M156 output exchange.
//!
//! This is deliberately separate from the 372E:1026 S9 PRO Feature protocol.
//! Only the exact 089D:062F vendor collection and unnumbered bidirectional
//! reports are eligible; the descriptor-proven input capacity controls reads.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct EweadnS9;

const OUTPUT_BYTES: u16 = 33;
const READ_TIMEOUT_MS: u32 = 1_000;

fn identity(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x089d
        && interface.product_id == 0x062f
        && interface.usage_page == 0xff01
        && interface.usage == 0x0010
        && (16..=34).contains(&interface.input_len)
        && interface.output_len == OUTPUT_BYTES
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    identity(interface)
        && descriptor::Descriptor::open(api, interface).and_then(|caps| {
            caps.single_input_output_report_ids(interface, interface.input_len, OUTPUT_BYTES)
        }) == Some((0, 0))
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

fn request() -> [u8; OUTPUT_BYTES as usize] {
    let mut frame = [0; OUTPUT_BYTES as usize];
    frame[1] = 0x30;
    frame
}

fn battery(reply: &[u8]) -> Option<Battery> {
    if !(15..=33).contains(&reply.len())
        || reply[..2] != [0x30, 0]
        || reply[3] < 11
        || usize::from(reply[3]) > reply.len().saturating_sub(4)
        || reply[4..8] != *b"M156"
        || reply[13] > 100
        || reply[14] != 1
    {
        return None;
    }
    Some(Battery {
        percent: Some(reply[13]),
        estimated_percent: None,
        charging: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::EweadnS9, interface, 0);
    target.name = "EWEADN S9".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let reply = exchange(&request(), READ_TIMEOUT_MS).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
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

impl DeviceBackend for EweadnS9 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(api, interfaces)
            .into_iter()
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::EweadnS9 || !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |request, timeout| {
            let started = Instant::now();
            let response = device
                .transact_with_input_report(request, 0, timeout, |reply| battery(reply).is_some());
            trace::record(
                interface,
                BackendId::EweadnS9,
                "query-battery",
                0,
                0x30,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if response.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}
