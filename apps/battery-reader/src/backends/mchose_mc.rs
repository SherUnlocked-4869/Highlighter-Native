//! MCHOSE V9 Pro 2 receiver battery over the MC report protocol.
//! The battery GET and battery notification layouts come from M HUB's MC codec.
//! This is separate from the older FF90 V9 protocol and sends no settings.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct MchoseMc;

const PRODUCT: &str = "MCHOSE V9 Pro 2";
const REPORT: u8 = 0x55;
const LENGTH: u16 = 64;
const TIMEOUT_MS: u32 = 1_000;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837 && i.product_id == 0x6011 && i.usage_page == 0xff07 && i.usage == 0x0222
}

fn receiver_group(i: &HidInterface) -> Option<String> {
    if !management(i) {
        return None;
    }
    // The documented battery collection is on MI_03. Keep that interface and
    // the full Windows instance; shared serial strings cannot merge receivers.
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
    for required in ["vid_3837", "pid_6011", "mi_03"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    if fields
        .iter()
        .filter(|field| field.starts_with("mi_"))
        .count()
        != 1
    {
        return None;
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let instance = match collections.as_slice() {
        [] => parts[2],
        [collection] => {
            if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let (instance, index) = parts[2].rsplit_once('&')?;
            // Windows collection indices may be zero- or one-based relative
            // to ColNN. Only normalize this documented device/interface.
            if instance.split('&').count() < 2
                || index.len() != 4
                || !index.starts_with("00")
                || !index.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            instance
        }
        _ => return None,
    };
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
            .is_some_and(|d| d.input_output_byte_reports(i, REPORT, LENGTH, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::MchoseMc, i, 0);
    t.name = PRODUCT.into();
    t.family = DeviceFamily::Headset;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    // Report 55; MC start/version; no checksum; length 1; GET type 0001;
    // subcommand 0B; the unchecked frame's checksum byte is still zero.
    r[..9].copy_from_slice(&[REPORT, 0xaa, 1, 0, 1, 0, 1, 0x0b, 0]);
    r
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Battery { percent: u8, charging: bool },
    Sleeping,
}

fn reply(r: &[u8]) -> Option<Reply> {
    if r.len() != usize::from(LENGTH) || r[..3] != [REPORT, 0xaa, 1] || r[3] > 1 || r[4] < 3 {
        return None;
    }
    // The count includes the subcommand and body, not the six-byte MC header.
    let checksum = 7 + usize::from(r[4]);
    if checksum >= r.len() || !matches!(&r[5..8], [0, 1, 0x0b] | [0, 4, 0x22]) {
        return None;
    }
    let expected = if r[3] == 1 {
        r[3..checksum].iter().fold(0, |xor, b| xor ^ b)
    } else {
        0
    };
    if r[checksum] != expected {
        return None;
    }
    if r[8] == 0 {
        return Some(Reply::Sleeping);
    }
    let percent = r[9] & 0x7f;
    (percent <= 100).then_some(Reply::Battery {
        percent,
        charging: r[9] & 0x80 != 0,
    })
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::MchoseMc || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let r = exchange(&request()).ok_or(UNAVAILABLE)?;
    let state = reply(&r).ok_or(UNAVAILABLE)?;
    let battery = match state {
        Reply::Battery { percent, charging } => Some(Battery {
            percent: Some(percent),
            charging: Some(charging),
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        Reply::Sleeping => None,
    };
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        battery_unavailable: state == Reply::Sleeping,
        connected: state != Reply::Sleeping,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for MchoseMc {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::MchoseMc || !proven(api, i) {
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
                reply(r).is_some() || remaining == 0
            });
            trace::record(
                i,
                BackendId::MchoseMc,
                "query-battery",
                0x0b,
                REPORT,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if reply(r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        })
    }
}
