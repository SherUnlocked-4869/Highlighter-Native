//! Read-only MCHOSE G87 V2 / G75 V2 GLW configuration battery queries.
//!
//! The PID is shared with other keyboards, so the exact product name, vendor
//! collection, 65-byte capacities and sole descriptor report IDs are mandatory.
//! Only base/profile reads are reachable; reset, repair and write commands are
//! deliberately absent.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct MchoseGlw;

const PRODUCT: &str = "MCHOSE G87 V2 2.4G";
const G75_PRODUCT: &str = "MCHOSE G75 V2 2.4G";
const REPORT_BYTES: u16 = 65;
const PAYLOAD_BYTES: usize = 64;
const READ_TIMEOUT_MS: u32 = 1_000;

fn identity(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x3837
        && interface.product_id == 0x3033
        && matches!(interface.product.as_str(), PRODUCT | G75_PRODUCT)
        && interface.usage_page == 1
        && interface.usage == 0
        && interface.input_len == REPORT_BYTES
        && interface.output_len == REPORT_BYTES
        && (interface.product != G75_PRODUCT || interface.feature_len == 0)
}

fn input_report_id(api: &HidApi, interface: &HidInterface) -> Option<u8> {
    if !identity(interface) {
        return None;
    }
    let (input, output) = descriptor::Descriptor::open(api, interface)?
        .single_input_output_report_ids(interface, REPORT_BYTES, REPORT_BYTES)?;
    (output == 0 && (interface.product != G75_PRODUCT || input == 0)).then_some(input)
}

fn candidates<'a>(api: &HidApi, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            input_report_id(api, interface).is_some()
                && interfaces
                    .iter()
                    .filter(|other| {
                        input_report_id(api, other).is_some()
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn payload(command: u8, offset: u16, length: u8) -> [u8; PAYLOAD_BYTES] {
    let mut frame = [0; PAYLOAD_BYTES];
    frame[0] = 0x55;
    frame[1] = command;
    frame[4] = length;
    frame[5..7].copy_from_slice(&offset.to_le_bytes());
    frame[3] = frame[4..]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame
}

fn request(command: u8, offset: u16, length: u8) -> [u8; REPORT_BYTES as usize] {
    let mut frame = [0; REPORT_BYTES as usize];
    frame[1..].copy_from_slice(&payload(command, offset, length));
    frame
}

fn response_payload(frame: &[u8], input_report_id: u8) -> Option<&[u8]> {
    if input_report_id == 0 {
        (frame.len() == PAYLOAD_BYTES).then_some(frame)
    } else {
        if frame.len() != REPORT_BYTES as usize || frame.first() != Some(&input_report_id) {
            return None;
        }
        frame.get(1..)
    }
}

fn response(
    frame: &[u8],
    input_report_id: u8,
    command: u8,
    offset: u16,
    length: u8,
) -> Option<Vec<u8>> {
    let reply = response_payload(frame, input_report_id)?;
    if reply.len() != PAYLOAD_BYTES
        || reply[0] != 0xaa
        || reply[1] != command
        || reply[4] != length
        || reply[5..7] != offset.to_le_bytes()
        || usize::from(length) > PAYLOAD_BYTES - 8
        || reply[4..8 + usize::from(length)]
            .iter()
            .fold(0u8, |sum, b| sum.wrapping_add(*b))
            != reply[3]
    {
        return None;
    }
    Some(reply[8..8 + usize::from(length)].to_vec())
}

fn active_profile(base: &[u8]) -> Option<usize> {
    if base.len() != 56 || base[0] > 3 {
        return None;
    }
    let index = usize::from(base[0]);
    let slots = &base[2..6];
    let mut sorted = [0; 4];
    sorted.copy_from_slice(slots);
    sorted.sort_unstable();
    if sorted == [0, 1, 2, 3] {
        Some(usize::from(slots[index]))
    } else {
        Some(index)
    }
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::MchoseGlw, interface, 0);
    target.name = interface.product.clone();
    target.family = DeviceFamily::Keyboard;
    target.verified_identity = true;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u8, u16, u8) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    if target.backend != BackendId::MchoseGlw
        || target.address != 0
        || !identity(target.hid()?)
        || target.key != self::target(target.hid()?).key
    {
        return Err(fail());
    }
    // G75 V2 uses the single offset-zero function-config query documented by
    // M HUB / BatteryHub, not the G87 active-profile traversal.
    let g75 = target.hid()?.product == G75_PRODUCT;
    let config = if g75 {
        exchange(&request(5, 0, 56), 5, 0, 56).ok_or_else(fail)?
    } else {
        let base = exchange(&request(4, 0, 56), 4, 0, 56).ok_or_else(fail)?;
        let profile = active_profile(&base).ok_or_else(fail)?;
        let offset = (profile * 64) as u16;
        let first = exchange(&request(5, offset, 56), 5, offset, 56).ok_or_else(fail)?;
        let tail = exchange(&request(5, offset + 56, 8), 5, offset + 56, 8).ok_or_else(fail)?;
        let mut config = first;
        config.extend(tail);
        config
    };
    if config.len() != if g75 { 56 } else { 64 } {
        return Err(fail());
    }
    let raw = config[32];
    let level = raw & 0x7f;
    if level > 100 {
        return Err(fail());
    }
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(Battery {
            percent: Some(level),
            estimated_percent: None,
            charging: Some(raw & 0x80 != 0),
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

fn query(
    device: &mut HidDevice,
    interface: &HidInterface,
    input_id: u8,
    packet: [u8; REPORT_BYTES as usize],
    command: u8,
    offset: u16,
    length: u8,
) -> Option<Vec<u8>> {
    let started = Instant::now();
    let frame = device.transact_with_input_report(&packet, input_id, READ_TIMEOUT_MS, |frame| {
        response(frame, input_id, command, offset, length).is_some()
    })?;
    let data = response(&frame, input_id, command, offset, length);
    trace::record(
        interface,
        BackendId::MchoseGlw,
        if command == 4 {
            "query-base"
        } else {
            "query-profile"
        },
        u16::from(input_id),
        command,
        REPORT_BYTES as usize,
        frame.len(),
        started,
        if data.is_some() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::InvalidData
        },
    );
    data
}

impl DeviceBackend for MchoseGlw {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(api, interfaces)
            .into_iter()
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::MchoseGlw {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let input_id = input_report_id(api, interface).ok_or_else(|| {
            crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
        })?;
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |packet, command, offset, length| {
            query(
                &mut device,
                interface,
                input_id,
                packet.try_into().ok()?,
                command,
                offset,
                length,
            )
        })
    }
}
