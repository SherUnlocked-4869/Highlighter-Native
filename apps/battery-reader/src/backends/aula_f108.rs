//! AULA F108 Pro and GANSS GS3104T-Pro receiver battery queries.
//! This is not the HFD info-page protocol used by F99 MAX or F108 Pro V2.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct AulaF108;

const PRODUCT: &str = "F108Pro Dongle";
const GANSS_PRODUCT: &str = "GS3104T-PRO 2.4G";
const REPORT_BYTES: u16 = 33;
const PAYLOAD_BYTES: usize = 32;
const TIMEOUT_MS: u32 = 600;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x05ac && i.product_id == 0x024f && i.usage_page == 0xff60 && i.usage == 0x0061
}

fn receiver_group(i: &HidInterface) -> Option<String> {
    if !management(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for (prefix, expected) in [("vid_", "05ac"), ("pid_", "024f"), ("mi_", "03")] {
        let values: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        if values.as_slice() != [expected] {
            return None;
        }
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    if collections.is_empty() {
        return Some(path);
    }
    let [collection] = collections.as_slice() else {
        return None;
    };
    if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (instance, index) = parts[2].rsplit_once('&')?;
    // Windows can use a zero-based suffix while the collection number is
    // one-based. Remove the suffix only after validating the full path shape.
    if instance.split('&').count() < 2
        || index.len() != 4
        || !index.starts_with("00")
        || !index.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let hardware = fields
        .into_iter()
        .filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn control(i: &HidInterface) -> bool {
    management(i)
        && matches!(i.product.as_str(), PRODUCT | GANSS_PRODUCT)
        && i.input_len == REPORT_BYTES
        && i.output_len == REPORT_BYTES
        && receiver_group(i).is_some()
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| management(other) && receiver_group(i) == receiver_group(other))
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    proven_with(i, || {
        descriptor::Descriptor::open(api, i).and_then(|descriptor| {
            descriptor.single_input_output_report_ids(i, REPORT_BYTES, REPORT_BYTES)
        })
    })
}

fn proven_with(interface: &HidInterface, reports: impl FnOnce() -> Option<(u8, u8)>) -> bool {
    control(interface) && reports() == Some((0, 0))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaF108, i, 0);
    t.name = if i.product == GANSS_PRODUCT {
        "GANSS GS3104T-Pro"
    } else {
        "AULA F108 Pro"
    }
    .into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; REPORT_BYTES as usize] {
    let mut r = [0; REPORT_BYTES as usize];
    // Report ID 0, command 0x20, read operation 1, address 0. The native
    // driver stores the low-byte sum at Windows buffer index 32.
    r[1] = 0x20;
    r[2] = 1;
    r[32] = 0x21;
    r
}

fn percent(r: &[u8]) -> Option<u8> {
    if r.len() != PAYLOAD_BYTES || r[..3] != [0x20, 1, 0] || !(1..=100).contains(&r[3]) {
        return None;
    }
    // The official UI ignores zero and supplies a fixed charging argument;
    // it establishes neither a charging flag nor a response checksum here.
    Some(r[3])
}

fn model_percent(interface: &HidInterface, report: &[u8]) -> Option<u8> {
    let value = percent(report)?;
    if interface.product == GANSS_PRODUCT
        && (value < 2
            || report[PAYLOAD_BYTES - 1]
                != report[..PAYLOAD_BYTES - 1]
                    .iter()
                    .fold(0u8, |sum, byte| sum.wrapping_add(*byte)))
    {
        return None;
    }
    Some(value)
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::AulaF108 || t.address != 0 || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let value = model_percent(i, &response).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(value),
            estimated_percent: None,
            charging: None,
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

impl DeviceBackend for AulaF108 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::AulaF108 || t.address != 0 || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(t, |request| {
            let started = Instant::now();
            let mut remaining = 32;
            let timeout = if i.product == GANSS_PRODUCT {
                750
            } else {
                TIMEOUT_MS
            };
            let response = device.transact_with_input_report(request, 0, timeout, |r| {
                remaining -= 1;
                // A matching zero/invalid value ends the exchange; never wait
                // for an older valid report to substitute for the current one.
                (r.len() >= 3 && r[..3] == [0x20, 1, 0]) || remaining == 0
            });
            trace::record(
                i,
                BackendId::AulaF108,
                "query-battery",
                0,
                0x20,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if model_percent(i, r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
