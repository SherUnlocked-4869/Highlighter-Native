//! XIBERIA K06S receiver battery on the documented FF90 command collection.
//! Only the read-only 55:65 battery request is sent; FF82 is never queried.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Xiberia;

const PRODUCT: &str = "XIBERIA K06S Wireless";
const REPORT: u8 = 0x55;
const LENGTH: u16 = 64;
const TIMEOUT_MS: u32 = 800;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x36f9 && i.product_id == 0xf002 && i.usage_page == 0xff90 && i.usage == 1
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
    for required in ["vid_36f9", "pid_f002"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    let interfaces: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("mi_"))
        .collect();
    let [interface] = interfaces.as_slice() else {
        return None;
    };
    if interface.len() != 2 || !interface.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let [collection] = collections.as_slice() else {
        return None;
    };
    if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (instance, index) = parts[2].rsplit_once('&')?;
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
        && i.product.trim().eq_ignore_ascii_case(PRODUCT)
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && receiver_group(i).is_some()
        && i.path
            .to_ascii_lowercase()
            .split('#')
            .nth(1)
            .is_some_and(|hardware| hardware.split('&').any(|field| field == "col03"))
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
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, REPORT, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Xiberia, i, 0);
    t.name = PRODUCT.into();
    t.family = DeviceFamily::Headset;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    r[..4].copy_from_slice(&[REPORT, 0x65, 0, 0]);
    r
}

fn percent(r: &[u8]) -> Option<u8> {
    // A zero-percent layout is identical to the request. No protocol field
    // distinguishes a genuine zero from an echo, so it cannot be published.
    (r.len() == usize::from(LENGTH) && r[..3] == [REPORT, 0x65, 0] && (1..=100).contains(&r[3]))
        .then(|| r[3])
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::Xiberia || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let r = exchange(&request()).ok_or(UNAVAILABLE)?;
    let percent = percent(&r).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(percent),
            charging: None,
            estimated_percent: None,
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

impl DeviceBackend for Xiberia {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::Xiberia || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(t, |request| {
            let started = Instant::now();
            let mut remaining = 32;
            let response = device.transact(request, TIMEOUT_MS, |r| {
                remaining -= 1;
                percent(r).is_some() || remaining == 0
            });
            trace::record(
                i,
                BackendId::Xiberia,
                "query-battery",
                0x65,
                REPORT,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if percent(r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
