//! Apple AirPods / Beats 被动 BLE 邻近配对电量解析（0x004C / type 0x07）。
//! 仅被动监听已连接 Apple 音频设备的 BLE 广播，不发送任何数据、不安装内核驱动。
//! 协议依据见 docs/PROTOCOLS.md。
use crate::device::Battery;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Apple Accessory Protocol (AAP) 经典蓝牙服务 UUID。
pub(super) const AAP_SERVICE: u128 = 0x74ec2172_0bad_4d01_8f77_997b2be0722a;
/// Apple BLE 广播电量有效期；超时后不再续期，回退 Windows 电量或未知状态。
pub const SAMPLE_LIFETIME: Duration = Duration::from_secs(300);

const APPLE_COMPANY_ID: u16 = 0x004c;
const SIDE_KEEP_SECS: u64 = 60;
const CACHE_KEEP_SECS: u64 = 600;
const MAX_ADDRESSES: usize = 64;
const MIN_RSSI_DBM: i32 = -90;
const RSSI_SPREAD_DBM: i32 = 15;

pub(super) fn matches_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("airpods") || lower.contains("beats")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub address: u64,
    /// 从 PnP 节点 `VID&0001004C_PID&20xx` 提取的 Apple 音频型号；未知时为 `None`。
    pub pid: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Level {
    percent: u8,
    charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Advert {
    model: u16,
    single: bool,
    left: Option<Level>,
    right: Option<Level>,
    case: Option<Level>,
    rssi: i32,
    at: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reading {
    model: u16,
    single: bool,
    left: Option<Level>,
    right: Option<Level>,
    case: Option<Level>,
}

impl Reading {
    fn main(&self) -> Option<Level> {
        if self.single {
            return self.left;
        }
        match (self.left, self.right) {
            (Some(l), Some(r)) => Some(if l.percent <= r.percent { l } else { r }),
            (Some(l), None) | (None, Some(l)) => Some(l),
            (None, None) => None,
        }
    }

    fn battery(&self) -> Option<Battery> {
        let main = self.main()?;
        Some(Battery {
            percent: Some(main.percent),
            charging: Some(main.charging),
            estimated_percent: None,
            voltage_mv: None,
            // Apple BLE 邻近配对广播以 10% 为步进上报电量。
            approximate: true,
            level: None,
        })
    }
}

#[derive(Clone)]
pub(super) struct Sample {
    reading: Reading,
    pub measured_at: Instant,
}

impl Sample {
    pub fn battery(&self) -> Option<Battery> {
        self.reading.battery()
    }
}

#[derive(Clone, Default)]
pub(super) struct Outcome {
    pub sample: Option<Sample>,
    pub status: &'static str,
}

impl Outcome {
    pub fn detail(&self) -> String {
        let Some(sample) = &self.sample else {
            return format!("status={}", self.status);
        };
        let fmt = |v: Option<Level>| {
            v.map_or_else(
                || "unknown".into(),
                |l| format!("{};charging={}", l.percent, l.charging),
            )
        };
        if sample.reading.single {
            format!(
                "status={}; model={:04x}; main={}",
                self.status,
                sample.reading.model,
                fmt(sample.reading.left)
            )
        } else {
            format!(
                "status={}; model={:04x}; left={}; right={}; case={}",
                self.status,
                sample.reading.model,
                fmt(sample.reading.left),
                fmt(sample.reading.right),
                fmt(sample.reading.case)
            )
        }
    }
}

fn nibble_percent(nibble: u8) -> Option<u8> {
    (nibble <= 10).then(|| nibble * 10)
}

/// 单电池型号（头戴式 AirPods Max 及 Beats 头戴/颈挂耳机）。
fn is_single_battery_model(model: u16) -> bool {
    matches!(
        model,
        0x200a
            | 0x201f
            | 0x202d
            | 0x2003
            | 0x2005
            | 0x2006
            | 0x2009
            | 0x200c
            | 0x200d
            | 0x2010
            | 0x2017
            | 0x2025
    )
}

/// 解析 Apple Continuity 0x07 邻近配对载荷（`[0]=07, [1]=19, [2]=01`）。
fn parse_proximity(data: &[u8], rssi: i32, now: Instant) -> Option<Advert> {
    if data.len() < 27 || data[0] != 0x07 || data[1] != 0x19 || data[2] != 0x01 {
        return None;
    }
    let model = u16::from_le_bytes([data[3], data[4]]);
    if model & 0xff00 != 0x2000 {
        return None;
    }
    let single = is_single_battery_model(model);
    let left_broadcasts = data[5] & 0x20 != 0;
    let cur = data[6] & 0x0f;
    let other = data[6] >> 4;
    let chg = data[7] >> 4;
    if single {
        let (pct, charging) = if cur == 0 && (1..=10).contains(&other) {
            (nibble_percent(other)?, chg & 0x02 != 0)
        } else {
            (nibble_percent(cur)?, chg & 0x01 != 0)
        };
        return Some(Advert {
            model,
            single: true,
            left: Some(Level {
                percent: pct,
                charging,
            }),
            right: None,
            case: None,
            rssi,
            at: now,
        });
    }
    let left_raw = if left_broadcasts { cur } else { other };
    let right_raw = if left_broadcasts { other } else { cur };
    let left_chg = chg & (if left_broadcasts { 0x01 } else { 0x02 }) != 0;
    let right_chg = chg & (if left_broadcasts { 0x02 } else { 0x01 }) != 0;
    let left = nibble_percent(left_raw).map(|percent| Level {
        percent,
        charging: left_chg,
    });
    let right = nibble_percent(right_raw).map(|percent| Level {
        percent,
        charging: right_chg,
    });
    let case = nibble_percent(data[7] & 0x0f).map(|percent| Level {
        percent,
        charging: chg & 0x04 != 0,
    });
    (left.is_some() || right.is_some() || case.is_some()).then_some(Advert {
        model,
        single: false,
        left,
        right,
        case,
        rssi,
        at: now,
    })
}

/// 按 Continuity TLV 序列遍历 Apple 厂商数据，定位 0x07 邻近配对消息。
fn parse_manufacturer_data(buf: &[u8], rssi: i32, now: Instant) -> Option<Advert> {
    let mut i = 0;
    while i + 1 < buf.len() {
        let ty = buf[i];
        let len = usize::from(buf[i + 1]);
        let end = i.checked_add(2)?.checked_add(len)?;
        if end > buf.len() {
            break;
        }
        if ty == 0x07 {
            if let Some(advert) = parse_proximity(&buf[i..end], rssi, now) {
                return Some(advert);
            }
        }
        i = end;
    }
    None
}

fn insert_bounded(map: &mut HashMap<u64, Advert>, addr: u64, advert: Advert, now: Instant) {
    map.insert(addr, advert);
    map.retain(|_, v| now.saturating_duration_since(v.at).as_secs() < CACHE_KEEP_SECS);
    while map.len() > MAX_ADDRESSES {
        let Some(oldest) = map.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| *k) else {
            break;
        };
        map.remove(&oldest);
    }
}

/// 合并同一副耳机近期各侧（左耳/右耳/充电盒）广播，并用 RSSI 过滤较远的其它耳机。
fn combine(adverts: &[Advert], now: Instant) -> Option<Sample> {
    let valid: Vec<&Advert> = adverts
        .iter()
        .filter(|a| now.saturating_duration_since(a.at) < SAMPLE_LIFETIME && a.rssi >= MIN_RSSI_DBM)
        .collect();
    if valid.is_empty() {
        return None;
    }
    let recent: Vec<&Advert> = valid
        .iter()
        .copied()
        .filter(|a| now.saturating_duration_since(a.at).as_secs() <= SIDE_KEEP_SECS)
        .collect();
    let pool = if recent.is_empty() {
        let newest = *valid.iter().max_by_key(|a| a.at)?;
        vec![newest]
    } else {
        let strongest = recent.iter().map(|a| a.rssi).max()?;
        recent
            .into_iter()
            .filter(|a| a.rssi >= strongest - RSSI_SPREAD_DBM)
            .collect()
    };
    let best = *pool.iter().max_by_key(|a| a.at)?;
    if best.single {
        let reading = Reading {
            model: best.model,
            single: true,
            left: best.left,
            right: None,
            case: None,
        };
        return reading.battery().is_some().then_some(Sample {
            reading,
            measured_at: best.at,
        });
    }
    let newest_where = |pred: fn(&Advert) -> bool| {
        pool.iter()
            .copied()
            .filter(|a| !a.single && a.model == best.model && pred(a))
            .max_by_key(|a| a.at)
    };
    let left_adv = newest_where(|a| a.left.is_some());
    let right_adv = newest_where(|a| a.right.is_some());
    let case_adv = newest_where(|a| a.case.is_some());
    let reading = Reading {
        model: best.model,
        single: false,
        left: left_adv.and_then(|a| a.left),
        right: right_adv.and_then(|a| a.right),
        case: case_adv.and_then(|a| a.case),
    };
    reading.battery()?;
    // 主电量取较弱一侧的真实观测时间，不因另一侧或充电盒续期旧电量。
    let measured_at = [
        left_adv.and_then(|a| a.left.map(|l| (l.percent, a.at))),
        right_adv.and_then(|a| a.right.map(|r| (r.percent, a.at))),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|&(percent, _)| percent)
    .map(|(_, at)| at)?;
    Some(Sample {
        reading,
        measured_at,
    })
}

/// 当本机同时连接两台同 PID（或含未知 PID）的 Apple 音频设备时，无法将轮换 MAC 的广播安全归属到具体设备。
fn is_ambiguous(req: &Request, all: &[Request]) -> bool {
    match req.pid {
        Some(pid) => all.iter().filter(|other| other.pid == Some(pid)).count() > 1,
        None => all.len() > 1,
    }
}

fn evaluate(
    requests: &[Request],
    adverts: &HashMap<u64, Advert>,
    now: Instant,
) -> HashMap<u64, Outcome> {
    let mut out = HashMap::new();
    for req in requests {
        if is_ambiguous(req, requests) {
            out.insert(
                req.address,
                Outcome {
                    sample: None,
                    status: "ambiguous_pair",
                },
            );
            continue;
        }
        let matched: Vec<Advert> = adverts
            .values()
            .filter(|a| req.pid.is_none_or(|pid| a.model == pid))
            .copied()
            .collect();
        let outcome = match combine(&matched, now) {
            Some(sample) => Outcome {
                sample: Some(sample),
                status: "sample",
            },
            None => Outcome {
                sample: None,
                status: "listening",
            },
        };
        out.insert(req.address, outcome);
    }
    out
}

fn adverts_cache() -> &'static Mutex<HashMap<u64, Advert>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Advert>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn on_advert(addr: u64, rssi: i32, data: &[u8]) {
    let now = Instant::now();
    let Some(advert) = parse_manufacturer_data(data, rssi, now) else {
        return;
    };
    if let Ok(mut cache) = adverts_cache().lock() {
        insert_bounded(&mut cache, addr, advert, now);
    }
}

mod watcher {
    use super::{on_advert, APPLE_COMPANY_ID};
    use std::sync::{Mutex, OnceLock};
    use windows::Devices::Bluetooth::Advertisement::{
        BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementWatcherStatus, BluetoothLEScanningMode,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::{DataReader, IBuffer};

    fn slot() -> &'static Mutex<Option<BluetoothLEAdvertisementWatcher>> {
        static SLOT: OnceLock<Mutex<Option<BluetoothLEAdvertisementWatcher>>> = OnceLock::new();
        SLOT.get_or_init(|| Mutex::new(None))
    }

    fn buffer_bytes(buf: &IBuffer) -> Option<Vec<u8>> {
        let len = buf.Length().ok()? as usize;
        if len == 0 || len > 256 {
            return None;
        }
        let reader = DataReader::FromBuffer(buf).ok()?;
        let mut bytes = vec![0u8; len];
        reader.ReadBytes(&mut bytes).ok()?;
        Some(bytes)
    }

    fn handle_received(
        args: &BluetoothLEAdvertisementReceivedEventArgs,
    ) -> windows::core::Result<()> {
        let adv = args.Advertisement()?;
        let addr = args.BluetoothAddress()?;
        let rssi = i32::from(args.RawSignalStrengthInDBm()?);
        let list = adv.GetManufacturerDataByCompanyId(APPLE_COMPANY_ID)?;
        for idx in 0..list.Size()? {
            if let Ok(item) = list.GetAt(idx) {
                if let Ok(data) = item.Data() {
                    if let Some(bytes) = buffer_bytes(&data) {
                        on_advert(addr, rssi, &bytes);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn ensure_started() -> bool {
        let Ok(mut guard) = slot().lock() else {
            return false;
        };
        if let Some(watcher) = guard.as_ref() {
            let status = watcher
                .Status()
                .unwrap_or(BluetoothLEAdvertisementWatcherStatus::Aborted);
            if matches!(
                status,
                BluetoothLEAdvertisementWatcherStatus::Started
                    | BluetoothLEAdvertisementWatcherStatus::Stopping
            ) {
                return status == BluetoothLEAdvertisementWatcherStatus::Started;
            }
            if matches!(
                status,
                BluetoothLEAdvertisementWatcherStatus::Stopped
                    | BluetoothLEAdvertisementWatcherStatus::Aborted
                    | BluetoothLEAdvertisementWatcherStatus::Created
            ) && watcher.Start().is_ok()
            {
                return true;
            }
            *guard = None;
        }
        let created = (|| -> windows::core::Result<BluetoothLEAdvertisementWatcher> {
            let watcher = BluetoothLEAdvertisementWatcher::new()?;
            watcher.SetScanningMode(BluetoothLEScanningMode::Passive)?;
            watcher.Received(&TypedEventHandler::new(
                |_, args: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
                    if let Some(args) = args.as_ref() {
                        let _ = handle_received(args);
                    }
                    Ok(())
                },
            ))?;
            watcher.Start()?;
            Ok(watcher)
        })();
        match created {
            Ok(watcher) => {
                *guard = Some(watcher);
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn stop() {
        let Ok(mut guard) = slot().lock() else {
            return;
        };
        if let Some(watcher) = guard.take() {
            let _ = watcher.Stop();
        }
    }
}

pub(super) fn poll(requests: &[Request]) -> HashMap<u64, Outcome> {
    if requests.is_empty() {
        watcher::stop();
        if let Ok(mut cache) = adverts_cache().lock() {
            cache.clear();
        }
        return HashMap::new();
    }
    if !watcher::ensure_started() {
        return requests
            .iter()
            .map(|r| {
                (
                    r.address,
                    Outcome {
                        sample: None,
                        status: "watcher_unavailable",
                    },
                )
            })
            .collect();
    }
    let now = Instant::now();
    let Ok(mut cache) = adverts_cache().lock() else {
        return HashMap::new();
    };
    cache.retain(|_, v| now.saturating_duration_since(v.at).as_secs() < CACHE_KEEP_SECS);
    evaluate(requests, &cache, now)
}
