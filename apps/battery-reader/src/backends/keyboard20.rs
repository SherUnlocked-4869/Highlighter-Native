//! Read-only Report 0x13 keyboard status. Transport evidence is in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct Keyboard20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    SharedReceiver,
    IdentifiedReceiver,
    G98Receiver,
    Z75sCandidate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wire {
    Aula,
    Mchose,
}

#[derive(Clone, Copy)]
struct WireHint {
    wire: Wire,
    seen: Instant,
}

fn wire_hints() -> &'static Mutex<BTreeMap<String, WireHint>> {
    static HINTS: OnceLock<Mutex<BTreeMap<String, WireHint>>> = OnceLock::new();
    HINTS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn wire_key(i: &HidInterface) -> String {
    crate::device::stable_key(&channel::collection_group(i))
}

fn wire_hint(i: &HidInterface) -> Option<Wire> {
    let mut hints = wire_hints().lock().unwrap_or_else(|p| p.into_inner());
    let key = wire_key(i);
    let hint = hints.get(&key).copied();
    if hint.is_some_and(|h| h.seen.elapsed() >= Duration::from_secs(120)) {
        hints.remove(&key);
        return None;
    }
    hint.map(|h| h.wire)
}

fn remember_wire(i: &HidInterface, wire: Wire) {
    wire_hints()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(
            wire_key(i),
            WireHint {
                wire,
                seen: Instant::now(),
            },
        );
}

fn model(i: &HidInterface) -> Option<Model> {
    if !matches!(i.usage_page, 0xff02 | 0xff04)
        || i.usage != 2
        || i.input_len != 20
        || i.output_len != 20
    {
        return None;
    }
    match (i.vendor_id, i.product_id) {
        (0x3554, 0xfa09) => Some(Model::SharedReceiver),
        // G87/BY receivers expose the report-13 control collection on FF02;
        // their FF04 collection may instead be a feature-only 8-byte mailbox.
        (0x41e4, 0x2001) if generic_receiver(&i.product) => Some(Model::IdentifiedReceiver),
        (0x41e4, 0x2004)
            if i.usage_page == 0xff02 && i.feature_len == 0 && generic_receiver(&i.product) =>
        {
            Some(Model::G98Receiver)
        }
        (0x258a, 0x01bb) if i.usage_page == 0xff02 => Some(Model::Z75sCandidate),
        _ => None,
    }
}

fn generic_receiver(name: &str) -> bool {
    matches!(name, "2.4G Wireless Receiver" | "MCHOSE 2.4G Wireless")
}

fn name(i: &HidInterface) -> String {
    // Product substrings and the shared FA09 ID cannot establish the brand.
    if generic_receiver(&i.product) || i.product.trim().is_empty() {
        format!("2.4G {}", crate::tr!("键盘"))
    } else {
        i.product.clone()
    }
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            model(i).is_some()
                && interfaces
                    .iter()
                    .filter(|other| {
                        other.vendor_id == i.vendor_id
                            && other.product_id == i.product_id
                            && matches!(other.usage_page, 0xff02 | 0xff04)
                            && other.usage == 2
                            && other.input_len == 20
                            && other.output_len == 20
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    model(i).is_some()
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|caps| caps.only_input_output_report(i, 0x13, 20))
}

fn checksum(frame: &[u8]) -> u8 {
    frame.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

pub(super) fn query(command: u8) -> [u8; 20] {
    let mut frame = [0; 20];
    frame[..3].copy_from_slice(&[0x13, command, 1]);
    frame[19] = checksum(&frame[..19]);
    frame
}

fn aula_query(command: u8) -> [u8; 20] {
    let mut frame = [0; 20];
    frame[..3].copy_from_slice(&[0x13, command, 1]);
    if command == 5 {
        // AULA's identity checksum covers the report ID and header but sits
        // before the final padding. Its battery request carries no checksum.
        frame[8] = checksum(&frame[..8]);
    }
    frame
}

fn kzzi_query() -> [u8; 20] {
    let mut frame = query(5);
    frame[4] = 2;
    frame[19] = checksum(&frame[..19]);
    frame
}

/// 仅凭 `13 05 01 00 0A ...` 确认接收器型号但无可靠 `4A` 电量回复的共用 `FA09` 机型。
fn status_only_receiver_model(frame: &[u8]) -> Option<&'static str> {
    if frame.len() != 20
        || frame[..5] != [0x13, 5, 1, 0, 0x0a]
        || frame[11..13] != [0, 1]
        || frame[19] != checksum(&frame[..19])
    {
        return None;
    }
    match frame[5..11] {
        [2, 0, 0, 0, 0, 0x37] => Some("KZZI K75"),
        // 依据 #81 实机 raw.jsonl 抓包：RK R75 对 `13 05` 回复此指纹与校验和，但对 `13 4A` 无回复。
        [3, 0, 0, 0, 0, 0x7f] => Some("RK R75"),
        _ => None,
    }
}

fn status_only_receiver(target: &Target, frame: &[u8]) -> Option<Snapshot> {
    let i = target.hid().ok()?;
    let model_name = status_only_receiver_model(frame)?;
    if target.backend != BackendId::Keyboard20
        || target.address != 0
        || model(i) != Some(Model::SharedReceiver)
    {
        return None;
    }
    let mut target = target.clone();
    target.name = format!(
        "{model_name} · {}",
        if crate::i18n::english() {
            "Receiver"
        } else {
            "接收器"
        }
    );
    target.family = DeviceFamily::Unknown;
    target.verified_identity = true;
    // A status fingerprint proves the receiver model, not a fresh battery or
    // the paired keyboard's presence. Do not publish a made-up percentage.
    Some(Snapshot {
        target,
        battery: None,
        battery_at: None,
        battery_unavailable: true,
        connected: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

fn reply(frame: &[u8], command: u8, length: u8) -> bool {
    frame.len() == 20
        && frame[..5] == [0x13, command, 1, 0, length]
        && frame[19] == checksum(&frame[..19])
}

// Six-byte firmware model identifiers, independently checked against M HUB's
// keyboardPwds table. These are identification data, not authentication keys.
const MODEL_CODES: [([u8; 6], &str); 18] = [
    ([3, 0, 0, 0, 2, 0x1c], "MCHOSE G87"),
    ([3, 0, 0, 0, 0, 0x77], "MCHOSE K99"),
    ([3, 0, 0, 0, 1, 0xdf], "MCHOSE K99 V2"),
    ([3, 0, 0, 0, 1, 0x32], "MCHOSE G98"),
    ([3, 0, 0, 0, 0, 0xd6], "MCHOSE X75"),
    ([10, 0, 0, 0, 0, 3], "MCHOSE G98 Pro"),
    ([3, 0, 0, 0, 1, 0xc6], "MCHOSE X75 V2"),
    ([3, 0, 0, 0, 1, 0x15], "MCHOSE G75 Pro"),
    ([10, 0, 0, 0, 0, 0x18], "MCHOSE G98 V2"),
    ([10, 0, 0, 0, 0, 0x2b], "MCHOSE UT98"),
    ([10, 0, 0, 0, 0, 1], "MCHOSE Z75"),
    ([10, 0, 0, 0, 0, 9], "MCHOSE Z75S"),
    ([3, 0, 0, 0, 1, 0xc7], "MCHOSE KX75"),
    ([3, 0, 0, 0, 1, 0x74], "MCHOSE GX87"),
    ([3, 0, 0, 0, 1, 0xed], "MCHOSE GX87 V2"),
    ([3, 0, 0, 0, 1, 0x35], "MCHOSE K87"),
    ([3, 0, 0, 0, 3, 0x35], "MCHOSE G75 V2"),
    ([10, 0, 0, 0, 0, 0x34], "MCHOSE G87 V2"),
];

const AULA_MODEL_CODES: [([u8; 6], &str); 2] = [
    ([3, 0, 0, 0, 0, 0xcd], "AULA F75"),
    ([3, 0, 0, 0, 3, 0xe3], "AULA F87 PRO"),
];

fn by_reply(frame: &[u8], command: u8) -> bool {
    // M HUB reassembles one packet by total/index and takes bytes 5..19.
    // Byte 4 is packet metadata; neither its length meaning nor a reply checksum
    // is established for shared BY receivers. Keep VGN's strict decoder separate.
    frame.len() == 20 && frame[..4] == [0x13, command, 1, 0] && frame != query(command)
}

fn model_name(frame: &[u8]) -> Option<&'static str> {
    if !by_reply(frame, 5) {
        return None;
    }
    MODEL_CODES
        .iter()
        .find_map(|(code, name)| (frame[5..11] == *code).then_some(*name))
}

fn aula_model_name(frame: &[u8]) -> Option<&'static str> {
    if !by_reply(frame, 5) {
        return None;
    }
    AULA_MODEL_CODES
        .iter()
        .find_map(|(code, name)| (frame[5..11] == *code).then_some(*name))
}

pub(super) fn battery(frame: &[u8]) -> Option<Battery> {
    if !reply(frame, 0x4a, 2) || frame[5] > 100 {
        return None;
    }
    Some(Battery {
        estimated_percent: None,
        percent: Some(frame[5]),
        charging: match frame[6] >> 4 {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn by_battery(frame: &[u8], identified: bool) -> Option<Battery> {
    let (percent, flags) = if by_reply(frame, 0x4a) {
        (frame[5], frame[6])
    } else if identified && frame.len() == 20 && frame[..2] == [0x13, 0x0a] && frame[5] == 5 {
        // M HUB's subscribed battery notification skips bytes 2..4. It is not
        // an answer to the identity query, and must not identify unknown FA09s.
        (frame[6], frame[7])
    } else {
        return None;
    };
    if !(1..=100).contains(&percent) {
        return None;
    }
    let charging = if identified {
        if flags & 15 > 1 || flags >> 4 > 1 {
            return None;
        }
        Some(flags >> 4 == 1 && percent < 100)
    } else {
        None
    };
    Some(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn aula_battery(frame: &[u8]) -> Option<Battery> {
    if !by_reply(frame, 0x4a) {
        return None;
    }
    let percent = frame[5];
    let charging = frame[6] >> 4;
    let full = frame[6] & 15;
    if !(1..=100).contains(&percent) || charging > 1 || full > 1 {
        return None;
    }
    Some(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging: Some(charging == 1),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn keyboard_battery(frame: &[u8], selected: Model, identified: bool) -> Option<Battery> {
    if selected == Model::Z75sCandidate {
        battery(frame).filter(|b| b.percent != Some(0))
    } else {
        by_battery(frame, identified)
    }
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(u8, bool) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    let selected = model(target.hid()?).ok_or_else(fail)?;
    let mut target = target.clone();
    let identify = selected != Model::SharedReceiver
        || generic_receiver(&target.hid()?.product)
        || target.hid()?.product.starts_with("MCHOSE ");
    let identified = if identify {
        exchange(5, false)
            .as_deref()
            .filter(|r| selected != Model::Z75sCandidate || reply(r, 5, 6))
            .and_then(model_name)
    } else {
        None
    };
    match selected {
        Model::Z75sCandidate if identified != Some("MCHOSE Z75S") => return Err(fail()),
        Model::G98Receiver if !matches!(identified, Some("MCHOSE G98 V2" | "MCHOSE G98 Pro")) => {
            return Err(fail())
        }
        Model::IdentifiedReceiver if identified.is_none() => return Err(fail()),
        _ => (),
    }
    target.verified_identity = false;
    if let Some(name) = identified {
        target.name = name.into();
        target.verified_identity = true;
    } else {
        target.name = name(target.hid()?);
    }
    let response = exchange(0x4a, identified.is_some()).ok_or_else(fail)?;
    let battery = keyboard_battery(&response, selected, identified.is_some()).ok_or_else(fail)?;
    let measured = Instant::now();
    // New shared G98 identities must remain the same across the battery query.
    if selected == Model::G98Receiver
        && exchange(5, false).as_deref().and_then(model_name) != identified
    {
        return Err(fail());
    }
    // Some live receivers return zero for an asleep keyboard. This wireless
    // path has no independent zero-battery confirmation. VGN's separate reader
    // keeps its own policy and still uses the shared frame decoder above.
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_unavailable: false,
        battery_at: Some(measured),
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
        connected: true,
    })
}

fn read_aula_with(
    target: &Target,
    first_identity: &[u8],
    mut exchange: impl FnMut(u8) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    let name = aula_model_name(first_identity).ok_or_else(fail)?;
    let battery = exchange(0x4a)
        .and_then(|r| aula_battery(&r))
        .ok_or_else(fail)?;
    let after = exchange(5).ok_or_else(fail)?;
    if aula_model_name(&after) != Some(name) {
        return Err(fail());
    }
    let mut target = target.clone();
    target.name = name.into();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

fn control_query(
    device: &mut HidDevice,
    target: &Target,
    packet: &[u8],
    label: &'static str,
    matches: impl FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let started = Instant::now();
    let response = device.transact_control_output(packet, 2200, matches);
    trace::record(
        target.hid().ok()?,
        BackendId::Keyboard20,
        label,
        0x13,
        packet[1],
        20,
        response.as_ref().map_or(0, Vec::len),
        started,
        if response.is_some() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::NoReply
        },
    );
    response
}

fn read_mchose(
    device: &mut HidDevice,
    target: &Target,
    selected: Model,
) -> Result<Snapshot, String> {
    read_with(target, |command, identified| {
        let started = Instant::now();
        let matches = |r: &[u8]| {
            if command == 5 {
                if selected == Model::Z75sCandidate {
                    reply(r, 5, 6)
                } else {
                    by_reply(r, 5)
                }
            } else {
                keyboard_battery(r, selected, identified).is_some()
            }
        };
        // Keep FA09's captured SET_REPORT transport. Z75S uses interrupt
        // OUT; the new 41E4 path follows the published BY read sequence.
        // Never fall back to ordinary key input or a feature-only sibling.
        let response = match selected {
            Model::SharedReceiver => device.transact_control_output(&query(command), 2200, matches),
            Model::Z75sCandidate | Model::IdentifiedReceiver | Model::G98Receiver => {
                device.transact(&query(command), 2200, matches)
            }
        };
        trace::record(
            target.hid().ok()?,
            BackendId::Keyboard20,
            "query-keyboard",
            0x13,
            command,
            20,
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

impl DeviceBackend for Keyboard20 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(|i| {
                let mut target = Target::new(BackendId::Keyboard20, i, 0);
                target.name = name(i);
                target.family = DeviceFamily::Keyboard;
                target
            })
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        if !proven(api, target.hid()?) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let selected = model(target.hid()?)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let lock = channel::lock(&channel::collection_group(target.hid()?));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(target.hid()?)?;
        if selected != Model::SharedReceiver {
            return read_mchose(&mut device, target, selected);
        }

        let packet = kzzi_query();
        let started = Instant::now();
        let identity = device.transact_control_output(&packet, 400, |frame| {
            status_only_receiver_model(frame).is_some()
        });
        trace::record(
            target.hid()?,
            BackendId::Keyboard20,
            "query-kzzi-identity",
            0x13,
            5,
            packet.len(),
            identity.as_ref().map_or(0, Vec::len),
            started,
            if identity.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        if let Some(snapshot) = identity
            .as_deref()
            .and_then(|frame| status_only_receiver(target, frame))
        {
            return Ok(snapshot);
        }

        let hint = wire_hint(target.hid()?);
        let mut order = [Wire::Aula, Wire::Mchose];
        if hint == Some(Wire::Mchose) {
            order.swap(0, 1);
        }
        let mut last_error =
            crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
        for wire in order {
            if wire == Wire::Mchose {
                match read_mchose(&mut device, target, selected) {
                    Ok(reading) => {
                        remember_wire(target.hid()?, Wire::Mchose);
                        return Ok(reading);
                    }
                    Err(error) => last_error = error,
                }
                continue;
            }

            let identity = control_query(
                &mut device,
                target,
                &aula_query(5),
                "query-aula-identity",
                |r| by_reply(r, 5),
            );
            let Some(identity) = identity.filter(|r| aula_model_name(r).is_some()) else {
                let error =
                    crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
                // Once a definitive AULA model has been seen, a failed wake
                // response must not be reinterpreted by the MCHOSE framing.
                if hint == Some(Wire::Aula) {
                    return Err(error);
                }
                last_error = error;
                continue;
            };
            // A valid six-byte model makes this protocol definitive. If the
            // battery or wake-up read then fails, do not reinterpret it as
            // another brand merely to obtain a number.
            remember_wire(target.hid()?, Wire::Aula);
            return read_aula_with(target, &identity, |command| {
                let packet = aula_query(command);
                control_query(&mut device, target, &packet, "query-aula", |r| {
                    if command == 5 {
                        by_reply(r, 5)
                    } else {
                        aula_battery(r).is_some()
                    }
                })
            });
        }
        Err(last_error)
    }
}
