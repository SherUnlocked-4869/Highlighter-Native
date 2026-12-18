//! QMK / VIA 通用无线键盘只读电量后端（标准 Raw HID `FF60:0061` + `id_custom_get_value 0x08 0x00 0x07`）。
//! 仅读取公开的 VIA 自定义通道电池百分比，不写入键位、灯效或配置；严格排除已有专有协议的厂商接收器。
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct ViaKeyboard;

const USAGE_PAGE: u16 = 0xff60;
const USAGE: u16 = 0x0061;
const REPORT_BYTES: u16 = 33;
const PAYLOAD_BYTES: usize = 32;
const CMD_CUSTOM_GET: u8 = 0x08;
const CHANNEL_WIRELESS: u8 = 0x00;
const VALUE_BATTERY: u8 = 0x07;
const CMD_UNHANDLED: u8 = 0xff;
const TIMEOUT_MS: u32 = 400;
const NEGATIVE_BACKOFF: Duration = Duration::from_secs(300);
const UNAVAILABLE: &str = "VIA 键盘未返回有效电量";

/// 排除已知在 `FF60:0061` 上使用非标准 VIA 私有协议的厂商/设备，避免误探测干扰专有驱动或硬件。
fn is_reserved_vendor(i: &HidInterface) -> bool {
    if matches!(
        (i.vendor_id, i.product_id),
        (0x05ac, 0x024f)
            | (0x0c45, 0xfefe)
            | (0x0c45, 0xfefc)
            | (0x0c45, 0x8039)
            | (0x342d, 0xe411)
            | (0x342d, 0xe537)
    ) {
        return true;
    }
    matches!(
        i.vendor_id,
        0x0b05 // ASUS ROG
            | 0x046d // Logitech
            | 0x1532 // Razer
            | 0x24ae // Rapoo
            | 0x258a // Bytech / Sinowealth OEM
            | 0x36b0 // WOB / PMO RDR
            | 0x372e // VGN / AULA / LEOBOG 8K
            | 0x373b // ATK
            | 0x3837 // MCHOSE
            | 0x38a6 // AULA / LEOBOG HFD
            | 0x391d // VGN
    )
}

fn raw_hid_endpoint(i: &HidInterface) -> bool {
    i.usage_page == USAGE_PAGE
        && i.usage == USAGE
        && i.input_len == REPORT_BYTES
        && i.output_len == REPORT_BYTES
        && !is_reserved_vendor(i)
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            raw_hid_endpoint(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        other.usage_page == USAGE_PAGE
                            && other.usage == USAGE
                            && channel::collection_group(other) == channel::collection_group(i)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    proven_with(i, || {
        descriptor::Descriptor::open(api, i)
            .and_then(|d| d.single_input_output_report_ids(i, REPORT_BYTES, REPORT_BYTES))
    })
}

fn proven_with(interface: &HidInterface, reports: impl FnOnce() -> Option<(u8, u8)>) -> bool {
    raw_hid_endpoint(interface) && reports() == Some((0, 0))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::ViaKeyboard, i, 0);
    let trimmed = i.product.trim();
    t.name = if trimmed.is_empty() {
        "VIA Wireless Keyboard".into()
    } else {
        trimmed.into()
    };
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; REPORT_BYTES as usize] {
    let mut buf = [0u8; REPORT_BYTES as usize];
    buf[0] = 0x00;
    buf[1] = CMD_CUSTOM_GET;
    buf[2] = CHANNEL_WIRELESS;
    buf[3] = VALUE_BATTERY;
    buf
}

fn parse_percent(report: &[u8]) -> Option<u8> {
    let payload = if report.len() == REPORT_BYTES as usize && report[0] == 0x00 {
        &report[1..]
    } else if report.len() == PAYLOAD_BYTES {
        report
    } else {
        return None;
    };
    // 严格拒绝 0%（不支持电池查询的 VIA 有线键盘常原样回显 [08, 00, 07, 00]）与越界值。
    if payload[0] != CMD_CUSTOM_GET
        || payload[1] != CHANNEL_WIRELESS
        || payload[2] != VALUE_BATTERY
        || !(1..=100).contains(&payload[3])
    {
        return None;
    }
    Some(payload[3])
}

fn negative_cache() -> &'static Mutex<HashMap<String, Instant>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn prune_negative_cache(interfaces: &[HidInterface], now: Instant) {
    let present: HashSet<String> = interfaces
        .iter()
        .map(|i| i.path.to_ascii_lowercase())
        .collect();
    let mut cache = negative_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|path, until| present.contains(path) && *until > now);
}

fn is_negatively_cached(path: &str, now: Instant) -> bool {
    let key = path.to_ascii_lowercase();
    let cache = negative_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.get(&key).is_some_and(|until| *until > now)
}

fn mark_negative(path: &str, now: Instant) {
    let key = path.to_ascii_lowercase();
    let mut cache = negative_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(key, now + NEGATIVE_BACKOFF);
}

fn clear_negative(path: &str) {
    let key = path.to_ascii_lowercase();
    let mut cache = negative_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.remove(&key);
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::ViaKeyboard || t.address != 0 || !raw_hid_endpoint(i) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let pct = parse_percent(&response).ok_or(UNAVAILABLE)?;
    let mut out = target(i);
    out.verified_identity = true;
    Ok(Snapshot {
        target: out,
        battery: Some(Battery {
            percent: Some(pct),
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

impl DeviceBackend for ViaKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let now = Instant::now();
        prune_negative_cache(interfaces, now);
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| !is_negatively_cached(&i.path, now) && proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::ViaKeyboard || t.address != 0 || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let now = Instant::now();
        if is_negatively_cached(&i.path, now) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        let result = read_with(t, |req| {
            let started = Instant::now();
            let mut remaining = 16usize;
            let response = device.transact_with_input_report(req, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                let matched = (r.len() >= 3
                    && r[0] == CMD_CUSTOM_GET
                    && r[1] == CHANNEL_WIRELESS
                    && r[2] == VALUE_BATTERY)
                    || r.first().copied() == Some(CMD_UNHANDLED);
                matched || remaining == 0
            });
            trace::record(
                i,
                BackendId::ViaKeyboard,
                "query-battery",
                0,
                CMD_CUSTOM_GET,
                req.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                match response.as_deref() {
                    Some(r) if parse_percent(r).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            response
        });
        if result.is_ok() {
            clear_negative(&i.path);
        } else {
            mark_negative(&i.path, Instant::now());
        }
        result
    }
}
