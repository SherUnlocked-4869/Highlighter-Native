use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::hid::HidDevice;
use crate::proto::{self, Identity, State};

/// 默认缓存有效期（秒）。可在 `settings.ini` 里用 `cache_ttl_sec` 覆盖。
pub const DEFAULT_TTL_SEC: u64 = 30;

/// 原始帧及部分解析结果；配置操作须通过 `configuration` 检查完整性。
#[derive(Clone, Default)]
pub struct Snapshot {
    /// 抓取时刻（进程内相对时间，用于判断内存缓存是否过期）
    pub taken: Option<Instant>,
    /// 抓取时刻（wall clock，写入磁盘缓存用）
    pub taken_unix: u64,
    /// 原始帧，key 形如 `12:04:00`（idx 跟在 sub 后面）
    pub frames: BTreeMap<String, Vec<u8>>,
    /// 解析后的状态
    pub state: State,
    /// 解析后的身份
    pub identity: Identity,
    /// 链路模式与 report id（缓存跨进程复用时要还原）
    pub link_mode: String,
    pub report_id: u8,
    pub cache_key: Option<String>,
    pub source_usb: Option<(u16, u16)>,
    /// 解析失败的帧（key -> 原因）。不让一帧读失败就整体失败。
    pub failed: BTreeMap<String, String>,
}

impl Snapshot {
    pub fn parsed_frame(&self, key: &str) -> bool {
        self.frames.contains_key(key) && !self.failed.contains_key(key)
    }

    pub fn battery(&self) -> Option<crate::device::Battery> {
        if !self.parsed_frame("12:07:00") || self.state.power > 100 {
            return None;
        }
        // Impact II reports 0..4 battery steps, not a measured percentage.
        if matches!(self.source_usb, Some((0x0b05, 0x1949 | 0x1947))) {
            if self.state.power == 0 && self.state.charging == 0 {
                return None;
            }
            use crate::device::BatteryLevel;
            let level = match self.state.power {
                0 => BatteryLevel::Critical,
                1 => BatteryLevel::Low,
                2 => BatteryLevel::Medium,
                3 => BatteryLevel::Good,
                4 => BatteryLevel::Full,
                _ => return None,
            };
            return Some(crate::device::Battery {
                percent: None,
                estimated_percent: Some(self.state.power * 25),
                charging: Some(self.state.charging != 0),
                voltage_mv: Some(self.state.voltage_mv),
                approximate: true,
                level: Some(level),
            });
        }
        Some(crate::device::Battery {
            estimated_percent: None,
            percent: Some(self.state.power),
            charging: Some(self.state.charging != 0),
            voltage_mv: Some(self.state.voltage_mv),
            approximate: false,
            level: None,
        })
    }

    pub fn age(&self) -> Option<Duration> {
        self.taken.map(|t| t.elapsed())
    }
}

type StateParser = fn(&[u8], &mut State) -> Result<(), String>;
const CONFIGURATION_FRAMES: &[(&str, u8, &[u8], StateParser)] = &[
    ("12:04:00", 0x04, &[0, 0], proto::parse_perf),
    ("12:04:02", 0x04, &[2, 0], proto::parse_dpi),
    ("12:04:03", 0x04, &[3, 0], proto::parse_colors),
    ("12:00:00", 0x00, &[0, 0], proto::parse_profile),
    ("12:07:00", 0x07, &[0, 0], proto::parse_energy),
    ("12:06:00", 0x06, &[0, 0], proto::parse_lod),
    ("12:03:00", 0x03, &[0, 0], proto::parse_light),
    ("12:05:00", 0x05, &[0, 0], proto::parse_buttons),
];
const LIGHT_FRAMES: &[(&str, u8, u8, &[u8])] = &[
    ("12:07:00", 0x12, 0x07, &[0x00, 0x00]), // 电量（+ 休眠/低电量阈值/充满效果，同帧白拿）
];
/// 抓取结果：快照 + 实际耗时。
pub struct FetchOutcome {
    /// 用 `Arc` 而不是值：命中缓存时要交给调用方一份快照，值语义就得整份
    /// 深拷贝（17 帧 `BTreeMap<String, Vec<u8>>` + 两个解析结构），而这份
    /// 数据在多个消费者手里都是只读的。
    pub snapshot: std::sync::Arc<Snapshot>,
    pub elapsed: Duration,
    pub frames_read: usize,
}

pub fn fetch_light(dev: &mut HidDevice, report_id: u8, link_mode: &str) -> FetchOutcome {
    let mut outcome = fetch_light_with(report_id, link_mode, |rid, cmd, sub, tail| {
        dev.xfer(rid, cmd, sub, tail, crate::hid::DEFAULT_TIMEOUT_MS)
    });
    std::sync::Arc::make_mut(&mut outcome.snapshot).source_usb = Some(dev.usb_id());
    outcome
}

pub fn fetch_light_with<F>(report_id: u8, link_mode: &str, mut ask: F) -> FetchOutcome
where
    F: FnMut(u8, u8, u8, &[u8]) -> Option<Vec<u8>>,
{
    let started = Instant::now();
    let mut snap = Snapshot {
        link_mode: link_mode.to_string(),
        report_id,
        ..Default::default()
    };

    let mut frames_read = 0usize;
    for (i, (key, cmd, sub, tail)) in LIGHT_FRAMES.iter().enumerate() {
        match ask(report_id, *cmd, *sub, tail) {
            Some(m) if !crate::hid::is_nak(&m) => {
                snap.frames.insert((*key).to_string(), m);
                frames_read += 1;
            }
            Some(m) => {
                snap.failed
                    .insert((*key).to_string(), format!("设备 NAK（{} 字节）", m.len()));
            }
            None => {
                snap.failed
                    .insert((*key).to_string(), "无应答（鼠标休眠中？）".to_string());
                // 第一帧就没应答 = 鼠标睡了（或链路断了）。别再花两次超时去确认。
                if i == 0 {
                    snap.taken = Some(Instant::now());
                    snap.taken_unix = unix_now();
                    parse_all(&mut snap);
                    return FetchOutcome {
                        snapshot: std::sync::Arc::new(snap),
                        elapsed: started.elapsed(),
                        frames_read,
                    };
                }
            }
        }
    }

    snap.taken = Some(Instant::now());
    snap.taken_unix = unix_now();
    parse_all(&mut snap);

    FetchOutcome {
        snapshot: std::sync::Arc::new(snap),
        elapsed: started.elapsed(),
        frames_read,
    }
}

fn parse_all(snap: &mut Snapshot) {
    let mut st = State::default();
    let mut id = Identity::default();

    // 一个帧解析失败不影响其它帧
    type FrameParser = dyn Fn(&[u8], &mut State) -> Result<(), String>;
    let mut try_parse = |key: &str, f: &FrameParser| {
        if let Some(bytes) = snap.frames.get(key) {
            let bytes = bytes.clone();
            if let Err(e) = f(&bytes, &mut st) {
                snap.failed.insert(key.to_string(), e);
            }
        }
    };

    for &(key, _, _, parse) in CONFIGURATION_FRAMES {
        try_parse(key, &parse);
    }

    // 身份字段：逐帧取，缺哪帧就留空，不算失败
    if let Some(m) = snap.frames.get("7D:02:01") {
        id.model_name = proto::parse_model_name(m);
    }
    if let Some(m) = snap.frames.get("7D:02:00") {
        id.wired_pid = proto::parse_pid_at5(m);
    }
    if let Some(m) = snap.frames.get("7D:20:02") {
        id.booster = proto::parse_booster(m);
    }
    if let Some(m) = snap.frames.get("FB:02:00") {
        id.mouse_mac = proto::parse_mac(m);
    }
    if let Some(m) = snap.frames.get("FB:02:01") {
        id.dongle_mac = proto::parse_mac(m);
    }
    if let Some(m) = snap.frames.get("FB:02:02") {
        id.wireless_pid = proto::parse_pid_at5(m);
    }
    if let Some(m) = snap.frames.get("12:12:02") {
        id.mouse_sn = proto::parse_sn(m);
    }
    if let Some(m) = snap.frames.get("A1:00") {
        id.dongle_sn = proto::parse_dongle_sn(m);
    }
    if let Some(m) = snap.frames.get("A1:01") {
        id.dongle_firmware = proto::parse_dongle_fw(m);
    }

    snap.state = st;
    snap.identity = id;
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
