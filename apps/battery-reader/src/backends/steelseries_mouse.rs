//! 赛睿（SteelSeries）无线鼠标电量协议后端（`SteelSeriesMouse`）。
//!
//! 支持 Rival 3 Wireless / Gen 2、Aerox 3/5/9 Wireless 与 Prime / Prime Mini Wireless
//! 的电量读取（2.4 GHz 无线与有线双模）。
//! 协议命令字节参考自 `flozz/rivalcfg`（WTFPL 许可）
//! 及 `s0ng1v/Octans`（GPL-3.0-only），并按 X-Battery 规范以 Rust 独立实现严格通道门禁。
use super::*;
use crate::hid::HidDevice;

pub struct SteelSeriesMouse;

const VID_STEELSERIES: u16 = 0x1038;
const USAGE_PAGE_VENDOR: u16 = 0xffc0;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const QUERY_TIMEOUT_MS: u32 = 450;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    /// Rival 3 Wireless（`0x1830`）：电量 `AA 01`，DPI `20`，回报率 `17`，保存 `09`。
    Rival3,
    /// Rival 3 Wireless Gen 2（`0x1872`）：电量 `AA 01`，DPI `2C`（xxyy 5+5），回报率 `17`，保存 `09`。
    Rival3Gen2,
    /// Aerox 3/5/9 & Prime Wireless：有线命令原样，2.4G 无线按位或 `0x40` 并读回 64 字节。
    AeroxPrime { wireless: bool },
}

#[derive(Clone, Copy, Debug)]
struct Model {
    pid: u16,
    name: &'static str,
    protocol: Protocol,
}

const MODELS: &[Model] = &[
    Model {
        pid: 0x1830,
        name: "SteelSeries Rival 3 Wireless",
        protocol: Protocol::Rival3,
    },
    Model {
        pid: 0x1872,
        name: "SteelSeries Rival 3 Wireless Gen 2",
        protocol: Protocol::Rival3Gen2,
    },
    // Aerox 3 Wireless
    Model {
        pid: 0x1838,
        name: "SteelSeries Aerox 3 Wireless",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x183a,
        name: "SteelSeries Aerox 3 Wireless",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    Model {
        pid: 0x1878,
        name: "SteelSeries Aerox 3 Wireless CS2",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x187a,
        name: "SteelSeries Aerox 3 Wireless CS2",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    // Aerox 5 Wireless
    Model {
        pid: 0x1852,
        name: "SteelSeries Aerox 5 Wireless",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x1854,
        name: "SteelSeries Aerox 5 Wireless",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    Model {
        pid: 0x185c,
        name: "SteelSeries Aerox 5 Wireless Destiny 2",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x185e,
        name: "SteelSeries Aerox 5 Wireless Destiny 2",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    Model {
        pid: 0x1860,
        name: "SteelSeries Aerox 5 Wireless Diablo IV",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x1862,
        name: "SteelSeries Aerox 5 Wireless Diablo IV",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    // Aerox 9 Wireless
    Model {
        pid: 0x1858,
        name: "SteelSeries Aerox 9 Wireless",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x185a,
        name: "SteelSeries Aerox 9 Wireless",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    Model {
        pid: 0x1874,
        name: "SteelSeries Aerox 9 Wireless WOW",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x1876,
        name: "SteelSeries Aerox 9 Wireless WOW",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    // Prime / Prime Mini Wireless
    Model {
        pid: 0x1840,
        name: "SteelSeries Prime Wireless",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x1842,
        name: "SteelSeries Prime Wireless",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
    Model {
        pid: 0x1848,
        name: "SteelSeries Prime Mini Wireless",
        protocol: Protocol::AeroxPrime { wireless: true },
    },
    Model {
        pid: 0x184a,
        name: "SteelSeries Prime Mini Wireless",
        protocol: Protocol::AeroxPrime { wireless: false },
    },
];

fn path_mi(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let hw = lower.split('#').nth(1)?;
    hw.split('&').find_map(|part| {
        part.strip_prefix("mi_")
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
    })
}

fn match_model(i: &HidInterface) -> Option<&'static Model> {
    if i.vendor_id != VID_STEELSERIES
        || i.usage_page != USAGE_PAGE_VENDOR
        || i.output_len < 64
        || i.input_len < 3
    {
        return None;
    }
    // 赛睿鼠标配置接口均位于 MI_03；若测试路径未含 `mi_`，仍允许放行。
    if path_mi(&i.path).is_some_and(|mi| mi != 3) {
        return None;
    }
    MODELS.iter().find(|m| m.pid == i.product_id)
}

fn target_for(i: &HidInterface, model: &Model) -> Target {
    let mut t = Target::new(BackendId::SteelSeriesMouse, i, 0);
    let product = i.product.trim();
    t.name = if product.is_empty() || product.eq_ignore_ascii_case("SteelSeries") {
        model.name.into()
    } else {
        product.into()
    };
    t.family = DeviceFamily::Mouse;
    t
}

fn build_report(payload: &[u8], output_len: u16) -> Vec<u8> {
    let len = usize::from(output_len).clamp(64, 65);
    let mut buf = vec![0u8; len];
    let off = usize::from(len >= 65);
    let copy_len = payload.len().min(len - off);
    buf[off..off + copy_len].copy_from_slice(&payload[..copy_len]);
    buf
}

fn build_battery_request(proto: Protocol, output_len: u16) -> Vec<u8> {
    match proto {
        Protocol::Rival3 | Protocol::Rival3Gen2 => build_report(&[0xaa, 0x01], output_len),
        Protocol::AeroxPrime { wireless: true } => build_report(&[0xd2], output_len),
        Protocol::AeroxPrime { wireless: false } => build_report(&[0x92], output_len),
    }
}

fn parse_battery(proto: Protocol, buf: &[u8]) -> Option<Battery> {
    match proto {
        Protocol::Rival3 | Protocol::Rival3Gen2 => {
            let d = if buf.len() >= 5 && buf[0] == 0x00 && buf[1] == 0xaa {
                &buf[1..]
            } else {
                buf
            };
            if d.len() >= 4 && d[0] == 0xaa && d[1] <= 100 {
                return Some(Battery::reading(Some(d[1]), Some(d[3] != 0)));
            }
            None
        }
        Protocol::AeroxPrime { wireless } => {
            let cmd = if wireless { 0xd2 } else { 0x92 };
            let d = if buf.len() >= 3 && buf[0] == 0x00 && buf[1] == cmd {
                &buf[1..]
            } else {
                buf
            };
            if d.len() < 2 || d[0] != cmd {
                return None;
            }
            let raw = d[1];
            let charging = (raw & 0x80) != 0;
            let v = raw & 0x7f;
            if (1..=21).contains(&v) {
                let pct = (v - 1) * 5;
                let level = match pct {
                    0..=9 => BatteryLevel::Critical,
                    10..=20 => BatteryLevel::Low,
                    21..=50 => BatteryLevel::Medium,
                    51..=99 => BatteryLevel::Good,
                    _ => BatteryLevel::Full,
                };
                Some(Battery {
                    percent: None,
                    estimated_percent: Some(pct),
                    charging: Some(charging),
                    voltage_mv: None,
                    approximate: true,
                    level: Some(level),
                })
            } else if v <= 100 {
                Some(Battery::reading(Some(v), Some(charging)))
            } else {
                None
            }
        }
    }
}

fn read_battery(ch: &mut HidDevice, proto: Protocol, output_len: u16) -> Option<Battery> {
    let req = build_battery_request(proto, output_len);
    let valid = |r: &[u8]| parse_battery(proto, r).is_some();
    let reply = ch
        .transact_control_output(&req, QUERY_TIMEOUT_MS, valid)
        .or_else(|| ch.transact(&req, QUERY_TIMEOUT_MS, valid))?;
    parse_battery(proto, &reply)
}

impl DeviceBackend for SteelSeriesMouse {
    fn discover(&self, _api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for iface in interfaces {
            let Some(model) = match_model(iface) else {
                continue;
            };
            let t = target_for(iface, model);
            if seen.insert(t.key.clone()) {
                out.push(t);
            }
        }
        Ok(out)
    }

    fn read(&self, _api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let iface = &target.interface;
        let model = match_model(iface).ok_or_else(|| "设备通信数据格式异常".to_string())?;
        let lock = channel::lock(&channel::collection_group(iface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut ch = HidDevice::open(iface)?;
        let battery = read_battery(&mut ch, model.protocol, iface.output_len).ok_or(UNAVAILABLE)?;
        Ok(Snapshot::fresh(target.clone(), battery))
    }
}
