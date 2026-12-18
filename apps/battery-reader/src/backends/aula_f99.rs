//! AULA F99 MAX receiver, using its 48-byte GET_DEVICE_INFO transaction.
//! The shared USB ID is gated by product name, report proof and firmware ID.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct AulaF99;

const PRODUCT: &str = "F99 MAX Dongle";
const REPORT_BYTES: u16 = 33;
const PAYLOAD_BYTES: usize = 32;
const TIMEOUT_MS: u32 = 600;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x05ac && i.product_id == 0x024f && i.usage_page == 0xff60 && i.usage == 0x0061
}

fn control(i: &HidInterface) -> bool {
    if !management(i)
        || i.product != PRODUCT
        || i.input_len != REPORT_BYTES
        || i.output_len != REPORT_BYTES
    {
        return false;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    parts.len() == 4
        && parts[0] == r"\\?\hid"
        && !parts[2].is_empty()
        && ["vid_05ac", "pid_024f", "mi_03"]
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

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, REPORT_BYTES, 0, REPORT_BYTES))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaF99, i, 0);
    t.family = DeviceFamily::Keyboard;
    t
}

fn request(page: u8) -> Option<[u8; REPORT_BYTES as usize]> {
    if !matches!(page, 0 | 0x18) {
        return None;
    }
    let mut r = [0; REPORT_BYTES as usize];
    // Windows' zero ID slot plus a complete 32-byte payload. F99 MAX reads
    // 48 info bytes in two pages, unlike the later 56-byte generic HFD reader.
    r[..9].copy_from_slice(&[0, 0xaa, 0x10, 0x18, page, 0, 0, u8::from(page == 0x18), 0]);
    Some(r)
}

fn page_reply(r: &[u8], page: u8) -> bool {
    r.len() == PAYLOAD_BYTES && r[..8] == [0x55, 0x10, 0x18, page, 0, 0, u8::from(page == 0x18), 0]
}

fn first_percent(r: &[u8]) -> Option<u8> {
    if !page_reply(r, 0)
        || r[12..16] != [0x45, 0x0c, 0x0a, 0x80]
        || r[24] != 2
        || !(1..=100).contains(&r[25])
        || r[26] > 1
    {
        return None;
    }
    Some(r[25])
}

fn read_with(
    t: &Target,
    mut exchange: impl FnMut(&[u8], u8) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::AulaF99 || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let first = exchange(&request(0).unwrap(), 0).ok_or(UNAVAILABLE)?;
    // A foreign or placeholder first page cannot authorize the second write.
    let value = first_percent(&first).ok_or(UNAVAILABLE)?;
    let second = exchange(&request(0x18).unwrap(), 0x18).ok_or(UNAVAILABLE)?;
    if !page_reply(&second, 0x18) {
        return Err(UNAVAILABLE.into());
    }
    let mut target = target(i);
    target.name = "AULA F99 MAX".into();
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

impl DeviceBackend for AulaF99 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::AulaF99 || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(t, |request, page| {
            let started = Instant::now();
            let mut remaining = 32;
            let response = device.transact_with_input_report(request, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                // Stop on the requested info page, even if it reports another
                // model. read_with will reject it without sending the next page.
                (r.len() >= 5 && r[..2] == [0x55, 0x10] && r[3..5] == [page, 0]) || remaining == 0
            });
            let valid = response.as_deref().is_some_and(|r| {
                if page == 0 {
                    first_percent(r).is_some()
                } else {
                    page_reply(r, page)
                }
            });
            trace::record(
                i,
                BackendId::AulaF99,
                "query-battery",
                u16::from(page),
                0x10,
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if valid {
                    trace::Outcome::Ok
                } else if response.is_some() {
                    trace::Outcome::InvalidData
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}
