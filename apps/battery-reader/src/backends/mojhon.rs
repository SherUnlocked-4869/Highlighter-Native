use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

pub struct Mojhon;

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(120);
const LENGTH: u16 = 65;
const WIRE_LENGTH: usize = 64;
const IDENTITY: u8 = 0xe2;
const POWER: u8 = 0x04;
const ROUND_BUDGET: Duration = Duration::from_millis(3200);
const REPLY_TIMEOUT_MS: u32 = 1200;
const MAX_FRAMES: usize = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0xe2b7
        && interface.product_id == 0x122c
        && interface.usage_page == 0xffab
        && interface.usage == 1
}

fn receiver_group(interface: &HidInterface) -> Option<String> {
    if !management(interface) {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].contains(['\\', '/'])
        || parts[2].split('&').any(str::is_empty)
        || parts[3] != "{4d1e55b2-f16f-11cf-88cb-001111000030}"
        || path.contains('\0')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    if !(3..=4).contains(&fields.len()) || fields[..3] != ["vid_e2b7", "pid_122c", "mi_02"] {
        return None;
    }
    if let Some(collection) = fields.get(3) {
        let number = collection.strip_prefix("col")?;
        if number.len() != 2
            || number == "00"
            || !number.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return None;
        }
    }
    let (instance, suffix) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 3
        || suffix.len() != 4
        || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "{}#{}#{instance}#{}",
        parts[0],
        fields[..3].join("&"),
        parts[3]
    ))
}

fn control(interface: &HidInterface) -> bool {
    interface.input_len == LENGTH
        && interface.output_len == LENGTH
        && interface.feature_len == 0
        && receiver_group(interface).is_some()
        && interface
            .path
            .split('#')
            .nth(1)
            .is_some_and(|part| part.eq_ignore_ascii_case("vid_e2b7&pid_122c&mi_02"))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other) && receiver_group(other) == receiver_group(interface)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn descriptor_gate(
    interface: &HidInterface,
    proof: impl FnOnce(u16, u16) -> Option<(u8, u8)>,
) -> bool {
    control(interface) && proof(LENGTH, LENGTH) == Some((0, 0))
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    descriptor_gate(interface, |input, output| {
        descriptor::Descriptor::open(api, interface)?
            .single_input_output_byte_report_ids(interface, input, output)
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Mojhon, interface, 0);
    target.name = if crate::i18n::english() {
        "MOJHON Controller"
    } else {
        "墨将手柄"
    }
    .into();
    target.family = DeviceFamily::Gamepad;
    target.verified_identity = false;
    target
}

fn valid_target(original: &Target) -> bool {
    original.backend == BackendId::Mojhon
        && original.address == 0
        && original
            .hid()
            .is_ok_and(|interface| control(interface) && original.key == target(interface).key)
}

fn discover_with(
    interfaces: &[HidInterface],
    mut prove: impl FnMut(&HidInterface) -> bool,
) -> Vec<Target> {
    candidates(interfaces)
        .into_iter()
        .filter(|interface| prove(interface))
        .map(target)
        .collect()
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn request(register: u8) -> Option<[u8; LENGTH as usize]> {
    if !matches!(register, IDENTITY | POWER) {
        return None;
    }
    let mut packet = [0; LENGTH as usize];
    packet[1..4].copy_from_slice(&[0xa5, 4, register]);
    packet[4] = checksum(&packet[1..4]);
    Some(packet)
}

fn payload(response: &[u8], register: u8) -> Option<&[u8]> {
    let wire = match response.len() {
        WIRE_LENGTH => response,
        length if length == usize::from(LENGTH) && response[0] == 0 => &response[1..],
        _ => return None,
    };
    let length = usize::from(wire[1]);
    if wire[0] != 0xa5
        || !(4..=WIRE_LENGTH).contains(&length)
        || wire[2] != register
        || checksum(&wire[..length - 1]) != wire[length - 1]
    {
        return None;
    }
    Some(&wire[3..length - 1])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Server,
    Dongle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    mark: Mark,
    prefix: [u8; 2],
}

fn identity(response: &[u8]) -> Option<Identity> {
    let payload = payload(response, IDENTITY)?;
    if payload.len() != 12 || payload[2] != 0 {
        return None;
    }
    let mark = match &payload[3..] {
        b"C4_SERVER" => Mark::Server,
        b"C4_DONGLE" => Mark::Dongle,
        _ => return None,
    };
    Some(Identity {
        mark,
        prefix: [payload[0], payload[1]],
    })
}

fn battery(response: &[u8]) -> Option<Battery> {
    let payload = payload(response, POWER)?;
    if payload.len() != 2 || payload[0] > 100 {
        return None;
    }
    Some(Battery {
        percent: Some(payload[0]),
        estimated_percent: None,
        approximate: false,
        charging: match payload[1] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        voltage_mv: None,
        level: None,
    })
}

fn matches_reply(packet: &[u8], response: &[u8]) -> bool {
    let Some(expected) = packet.get(3).and_then(|register| request(*register)) else {
        return false;
    };
    if packet != expected {
        return false;
    }
    match packet[3] {
        IDENTITY => identity(response).is_some(),
        POWER => battery(response).is_some(),
        _ => false,
    }
}

fn remaining(deadline: Instant, now: Instant) -> Option<u32> {
    let millis = deadline
        .checked_duration_since(now)?
        .as_millis()
        .min(u128::from(REPLY_TIMEOUT_MS)) as u32;
    (millis > 0).then_some(millis)
}

trait Transport {
    fn pending(&mut self) -> Option<Vec<u8>>;
    fn exchange(
        &mut self,
        packet: &[u8],
        timeout: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

impl Transport for HidDevice {
    fn pending(&mut self) -> Option<Vec<u8>> {
        self.read_report(0)
    }

    fn exchange(
        &mut self,
        packet: &[u8],
        timeout: u32,
        accept: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        self.transact_with_input_report(packet, 0, timeout, accept)
    }
}

fn exchange_with(
    transport: &mut impl Transport,
    packet: &[u8],
    timeout: u32,
    mut now: impl FnMut() -> Instant,
) -> Option<Vec<u8>> {
    let expected = request(*packet.get(3)?)?;
    if packet != expected || timeout == 0 || timeout > REPLY_TIMEOUT_MS {
        return None;
    }
    let deadline = now() + Duration::from_millis(u64::from(timeout));
    let mut drained = false;
    for _ in 0..MAX_FRAMES {
        remaining(deadline, now())?;
        if transport.pending().is_none() {
            drained = true;
            break;
        }
    }
    if !drained {
        return None;
    }
    let timeout = remaining(deadline, now())?;
    let mut count = 0;
    let mut invalid = None;
    let response = transport.exchange(packet, timeout, &mut |frame| {
        count += 1;
        if matches_reply(packet, frame) {
            return true;
        }
        invalid = Some(frame.to_vec());
        count >= MAX_FRAMES
    });
    if now() >= deadline {
        return response
            .filter(|frame| !matches_reply(packet, frame))
            .or(invalid);
    }
    response.or(invalid)
}

fn outcome(register: u8, response: Option<&[u8]>, valid: bool) -> trace::Outcome {
    if !valid {
        return if response.is_some() {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        };
    }
    if register == IDENTITY
        && response
            .and_then(identity)
            .is_some_and(|identity| identity.mark == Mark::Dongle)
    {
        trace::Outcome::Offline
    } else {
        trace::Outcome::Ok
    }
}

fn snapshot(interface: &HidInterface, sample: Option<(Battery, Instant)>) -> Snapshot {
    let mut target = target(interface);
    target.name = if crate::i18n::english() {
        "MOJHON GALE2"
    } else {
        "墨将烈风2 GALE2"
    }
    .into();
    let connected = sample.is_some();
    let (battery, battery_at) =
        sample.map_or((None, None), |(battery, at)| (Some(battery), Some(at)));
    Snapshot {
        target,
        battery,
        battery_at,
        connected,
        battery_unavailable: !connected,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

fn query_with(
    interface: &HidInterface,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let mut query = |register| -> Result<(Vec<u8>, Instant), String> {
        let packet = request(register).ok_or(UNAVAILABLE)?;
        let started = now();
        let timeout = remaining(deadline, started).ok_or(UNAVAILABLE)?;
        let response = exchange(&packet, timeout);
        let received = now();
        let valid = received < deadline
            && received.saturating_duration_since(started)
                < Duration::from_millis(u64::from(timeout))
            && response
                .as_deref()
                .is_some_and(|response| matches_reply(&packet, response));
        trace::record_sample(
            interface,
            BackendId::Mojhon,
            "query",
            0,
            register,
            packet.len(),
            response.as_ref().map_or(0, Vec::len),
            started,
            outcome(register, response.as_deref(), valid),
            (valid && register == POWER).then_some(received),
        );
        response
            .filter(|_| valid)
            .map(|response| (response, received))
            .ok_or_else(|| UNAVAILABLE.into())
    };
    let before = identity(&query(IDENTITY)?.0).ok_or(UNAVAILABLE)?;
    if before.mark == Mark::Dongle {
        return Ok(snapshot(interface, None));
    }
    let power = query(POWER);
    let after = identity(&query(IDENTITY)?.0).ok_or(UNAVAILABLE)?;
    if after.mark == Mark::Dongle {
        return Ok(snapshot(interface, None));
    }
    if before != after {
        return Err(UNAVAILABLE.into());
    }
    let (response, measured) = power?;
    Ok(snapshot(
        interface,
        Some((battery(&response).ok_or(UNAVAILABLE)?, measured)),
    ))
}

fn read_with(
    original: &Target,
    interfaces: &[HidInterface],
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut prove: impl FnMut(&HidInterface) -> bool,
    query: impl FnOnce(&HidInterface, Instant) -> Result<Snapshot, String>,
) -> Result<Snapshot, String> {
    if !valid_target(original) || remaining(deadline, now()).is_none() {
        return Err(UNAVAILABLE.into());
    }
    let original_interface = original.hid()?;
    let interface = candidates(interfaces)
        .into_iter()
        .find(|interface| {
            interface
                .path
                .eq_ignore_ascii_case(&original_interface.path)
                && interface.serial == original_interface.serial
        })
        .ok_or(UNAVAILABLE)?;
    let lock = channel::lock(&receiver_group(interface).ok_or(UNAVAILABLE)?);
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
    };
    if remaining(deadline, now()).is_none()
        || !prove(interface)
        || remaining(deadline, now()).is_none()
    {
        return Err(UNAVAILABLE.into());
    }
    let snapshot = query(interface, deadline)?;
    if now() >= deadline || !prove(interface) || now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    Ok(snapshot)
}

impl DeviceBackend for Mojhon {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |interface| {
            proven(api, interface)
        }))
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        let deadline = Instant::now() + ROUND_BUDGET;
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        read_with(
            original,
            &interfaces,
            deadline,
            Instant::now,
            |interface| proven(api, interface),
            |interface, deadline| {
                let mut device = HidDevice::open(interface)?;
                if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH
                {
                    return Err(UNAVAILABLE.into());
                }
                query_with(interface, deadline, Instant::now, |packet, timeout| {
                    let timeout = remaining(deadline, Instant::now())?.min(timeout);
                    exchange_with(&mut device, packet, timeout, Instant::now)
                })
            },
        )
    }
}
