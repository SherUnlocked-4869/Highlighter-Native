//! The X87 and M75 can expose the same generic receiver. Discover it once;
//! select one protocol and require downstream identity before naming the keyboard.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct EweadnX87;

const PRODUCT: &str = "2.4G Dongle";
const M75_RELEASE: u16 = 0x0138;
const TIMEOUT_MS: u32 = 600;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x0c45 && i.product_id == 0xfefe && i.usage_page == 0xff60 && i.usage == 0x0061
}

fn control(i: &HidInterface) -> bool {
    if !management(i)
        || i.product != PRODUCT
        || !matches!(i.input_len, 33 | 65)
        || i.output_len != i.input_len
    {
        return false;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    parts.len() == 4
        && parts[0] == r"\\?\hid"
        && !parts[2].is_empty()
        && ["vid_0c45", "pid_fefe", "mi_03"]
            .iter()
            .all(|expected| parts[1].split('&').any(|field| field == *expected))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    Hfd,
    Sonix,
}

fn protocol(api: &HidApi, i: &HidInterface) -> Option<Protocol> {
    if !control(i) {
        return None;
    }
    let d = descriptor::Descriptor::open(api, i)?;
    if !d.only_reports(i, 0, i.input_len, 0, i.output_len) {
        return None;
    }
    route_with(
        i,
        || d.device_version(i),
        || d.single_input_output_byte_report_ids(i, 33, 33),
    )
}

fn route_with(
    i: &HidInterface,
    release: impl FnOnce() -> Option<u16>,
    reports: impl FnOnce() -> Option<(u8, u8)>,
) -> Option<Protocol> {
    // The tested SONiX radio exposes MI_03 as a single collection with no ColXX.
    if i.input_len != 33
        || i.feature_len != 0
        || i.path
            .split('#')
            .nth(1)
            .is_none_or(|hardware| !hardware.eq_ignore_ascii_case("vid_0c45&pid_fefe&mi_03"))
        || release()? != M75_RELEASE
    {
        return Some(Protocol::Hfd);
    }
    (reports() == Some((0, 0))).then_some(Protocol::Sonix)
}

fn target(i: &HidInterface) -> Target {
    // Neither model can be inferred from the receiver's generic product string.
    let mut t = Target::new(BackendId::EweadnX87, i, 0);
    t.family = DeviceFamily::Keyboard;
    t
}

fn request(report_bytes: u16) -> Vec<u8> {
    let mut r = vec![0; usize::from(report_bytes)];
    // Report ID 0, GET_INFO, 24 bytes at address zero, final packet marker.
    r[..9].copy_from_slice(&[0, 0xaa, 0x10, 0x18, 0, 0, 0, 1, 0]);
    r
}

fn percent(r: &[u8], report_bytes: u16) -> Option<u8> {
    if !matches!(report_bytes, 33 | 65)
        || r.len() != usize::from(report_bytes - 1)
        || r[..2] != [0x55, 0x10]
        || r[3..5] != [0, 0]
        || r[20..25] != [2, 0, 5, 0, 2]
        || !(1..=100).contains(&r[25])
    {
        return None;
    }
    // Byte 2 may describe a type rather than a length. Model IDs are little
    // endian at payload offsets 12/14; mode 2 is wireless. Zero is a placeholder.
    Some(r[25])
}

fn sample(i: &HidInterface, name: &str, value: u8, measured: Instant) -> Snapshot {
    let mut target = target(i);
    target.name = name.into();
    target.verified_identity = true;
    Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(value),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(measured),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::EweadnX87 || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request(i.output_len)).ok_or(UNAVAILABLE)?;
    let value = percent(&response, i.input_len).ok_or(UNAVAILABLE)?;
    Ok(sample(i, "EWEADN X87", value, Instant::now()))
}

// DeviceDriver.exe 0x435EB0 reads battery; 0x450360 checks the radio link.
// Only these two fixed, read-only requests are permitted on the M75 channel.
const fn sonix_request(command: u8, operation: u8) -> [u8; 33] {
    let mut frame = [0; 33];
    frame[1] = command;
    frame[2] = operation;
    frame[32] = command.wrapping_add(operation);
    frame
}

const M75_BATTERY: [u8; 33] = sonix_request(0x20, 1);
const M75_IDENTITY: [u8; 33] = sonix_request(2, 0);

fn m75_reply(frame: &[u8], request: &[u8; 33]) -> bool {
    if frame.len() != 32
        || frame[..3] != request[1..4]
        || frame == &request[1..]
        || frame[31] != frame[..31].iter().fold(0u8, |sum, b| sum.wrapping_add(*b))
    {
        return false;
    }
    match *request {
        M75_BATTERY => (1..=100).contains(&frame[3]),
        M75_IDENTITY => frame[7..11] == [0x45, 0x0c, 0x06, 0x80],
        _ => false,
    }
}

fn m75_read(
    i: &HidInterface,
    mut exchange: impl FnMut(&[u8; 33]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let frame = exchange(&M75_BATTERY).ok_or(UNAVAILABLE)?;
    let measured = Instant::now();
    if !m75_reply(&frame, &M75_BATTERY) {
        return Err(UNAVAILABLE.into());
    }
    let id = exchange(&M75_IDENTITY).ok_or(UNAVAILABLE)?;
    // 20 01 is used by several keyboards. Only this radio's device-info
    // response contains the paired M75's wired VID/PID (little endian).
    if !m75_reply(&id, &M75_IDENTITY) {
        return Err(UNAVAILABLE.into());
    }
    let mut result = sample(i, "XINMENG M75", frame[3], measured);
    result.target.key = crate::device::stable_key(&format!("{}:m75", result.target.key));
    Ok(result)
}

impl DeviceBackend for EweadnX87 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| protocol(api, i).is_some())
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::EweadnX87
            || t.address != 0
            || !control(i)
            || t.key != target(i).key
        {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let i = candidates(&interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&i.path)
                    && current.serial == i.serial
                    && current.input_len == i.input_len
                    && current.feature_len == i.feature_len
            })
            .ok_or(UNAVAILABLE)?;
        let route = protocol(api, i).ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(i)?;
        if route == Protocol::Sonix {
            return m75_read(i, |packet| {
                let started = Instant::now();
                let mut remaining = 32;
                let reply = device.transact_with_input_report(packet, 0, TIMEOUT_MS, |r| {
                    remaining -= 1;
                    r.starts_with(&packet[1..4]) || remaining == 0
                });
                let operation = if packet[1] == 2 {
                    "query-identity"
                } else {
                    "query-battery"
                };
                trace::record(
                    i,
                    t.backend,
                    operation,
                    0,
                    packet[1],
                    packet.len(),
                    reply.as_ref().map_or(0, Vec::len),
                    started,
                    match reply.as_deref() {
                        Some(r) if m75_reply(r, packet) => trace::Outcome::Ok,
                        Some(_) => trace::Outcome::InvalidData,
                        None => trace::Outcome::NoReply,
                    },
                );
                reply
            });
        }
        read_with(t, |request| {
            let started = Instant::now();
            let mut remaining = 32;
            let response = device.transact_with_input_report(request, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                percent(r, i.input_len).is_some() || remaining == 0
            });
            trace::record(
                i,
                BackendId::EweadnX87,
                "query-battery",
                0,
                0x10,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if percent(r, i.input_len).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
