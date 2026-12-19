//! K99 V3 receiver battery query, separate from the shared-PID G87 V2 protocol.
//! GLW command 05 function config: BatteryHub 7f78da5 / FerrisPulse 457be39.
//! Command 03 byte 8 is not a live battery field. See docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct MchoseK99;

const PRODUCT: &str = "MCHOSE K99 V3 2.4G";
const REPORT_BYTES: u16 = 65;
const PAYLOAD_BYTES: usize = 64;
const TIMEOUT_MS: u32 = 1_000;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837 && i.product_id == 0x3033 && i.usage_page == 1 && i.usage == 0
}

fn control(i: &HidInterface) -> bool {
    if !management(i)
        || i.product != PRODUCT
        || i.input_len != REPORT_BYTES
        || i.output_len != REPORT_BYTES
        || i.feature_len != 0
    {
        return false;
    }
    let path = i.path.to_ascii_lowercase();
    path.split('#')
        .nth(1)
        .is_some_and(|hardware| hardware.split('&').any(|field| field == "mi_01"))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, REPORT_BYTES, 0, REPORT_BYTES))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::MchoseK99, i, 0);
    t.name = PRODUCT.into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; REPORT_BYTES as usize] {
    let mut r = [0; REPORT_BYTES as usize];
    // Windows supplies the zero Report ID slot; the capture is a 64-byte payload.
    r[..6].copy_from_slice(&[0, 0x55, 5, 0, 0x38, 0x38]);
    r
}

fn battery(r: &[u8]) -> Option<Battery> {
    if r.len() != PAYLOAD_BYTES
        || r[..3] != [0xaa, 5, 0]
        || r[4..8] != [56, 0, 0, 0]
        || r[4..].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != r[3]
        || r[40] & 0x7f > 100
    {
        return None;
    }
    let external_power = r[40] & 0x80 != 0;
    // K99 freezes the lower bits on external power. The high bit does not prove
    // active charging or completion, so publish neither a stale number nor a guessed charge state.
    Some(Battery::reading(
        (!external_power).then_some(r[40] & 0x7f),
        None,
    ))
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if t.backend != BackendId::MchoseK99
        || t.address != 0
        || !control(&t.interface)
        || t.key != target(&t.interface).key
    {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    let mut target = target(&t.interface);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery_unavailable: battery.percent.is_none(),
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
    })
}

impl DeviceBackend for MchoseK99 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            target,
        ))
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::MchoseK99 || !control(i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let current = candidates(&interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&i.path)
                    && current.serial == i.serial
                    && proven(api, current)
            })
            .ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(current)?;
        read_with(t, |request| {
            let mut remaining = 32;
            device.transact_with_input_report(request, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                battery(r).is_some() || remaining == 0
            })
        })
    }
}
