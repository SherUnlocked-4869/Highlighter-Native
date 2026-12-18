//! 设备族。
//!
//! 现在的界面文案一律说「鼠标」，但同一套 HID 协议下还有耳机、键盘、手柄。
//! 提示语按设备族说话，才不至于对着耳机说「鼠标电量低」。判据用型号名里的
//! 关键字 —— 这是唯一在所有设备上都拿得到的稳定信息（PID 每个型号都不同）。

/// 设备族。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DeviceFamily {
    Mouse,
    Headset,
    Keyboard,
    Gamepad,
    /// 没认出来，或者根本没读到身份。
    #[default]
    Unknown,
}

/// 从型号名判设备族。
///
/// 大小写不敏感：设备回报的型号既有全大写（`ROG HARPE ACE MINI`）也有混合。
pub fn family_of(model_name: &str) -> DeviceFamily {
    let m = model_name.to_ascii_uppercase();
    const HEADSET: [&str; 14] = [
        "HEADSET",
        "HEADPHONE",
        "HEADPHONES",
        "EARPHONE",
        "EARBUDS",
        "BUDS",
        "AIRPODS",
        "SPEAKER",
        "SOUNDBAR",
        "DELTA",
        "HATSU",
        "耳机",
        "降临",
        "棱镜",
    ];
    const KEYBOARD: [&str; 8] = [
        "KEYBOARD",
        "AZOTH",
        "FLARE",
        "STRIX SCOPE",
        "FALCHION",
        "键盘",
        "龙骑士",
        "夜魔",
    ];
    const GAMEPAD: [&str; 4] = ["GAMEPAD", "RAIKIRI", "手柄", "雷切"];
    const MOUSE: [&str; 8] = [
        "MOUSE", "HARPE", "GLADIUS", "KERIS", "鼠标", "龙鳞", "战刃", "月刃",
    ];
    if HEADSET.iter().any(|k| m.contains(k)) {
        return DeviceFamily::Headset;
    }
    if KEYBOARD.iter().any(|k| m.contains(k)) {
        return DeviceFamily::Keyboard;
    }
    if GAMEPAD.iter().any(|k| m.contains(k)) {
        return DeviceFamily::Gamepad;
    }
    if MOUSE.iter().any(|k| m.contains(k)) {
        return DeviceFamily::Mouse;
    }
    DeviceFamily::Unknown
}

impl DeviceFamily {}

/// 一台设备的读数。字段只描述「看到的事实」，不含怎么显示。
///
/// 首页、详情和托盘共享设备标识。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DeviceReading {
    pub key: String,
    pub name: String,
    pub family: DeviceFamily,
    pub battery: Option<Battery>,
    pub connected: bool,
    pub quality: ReadingQuality,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadingQuality {
    #[default]
    Live,
    Cached,
    Stale,
    Unknown,
    Discovering,
    Unavailable,
}

impl DeviceReading {
    pub fn display_percent(&self) -> Option<BatteryPercent> {
        (self.connected && matches!(self.quality, ReadingQuality::Live | ReadingQuality::Cached))
            .then(|| self.battery.as_ref()?.display_percent())
            .flatten()
    }

    pub fn percent(&self) -> Option<u8> {
        (self.connected && matches!(self.quality, ReadingQuality::Live | ReadingQuality::Cached))
            .then(|| self.battery.as_ref()?.percent)
            .flatten()
            .filter(|percent| *percent <= 100)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryLevel {
    Critical,
    Low,
    Medium,
    Good,
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: Option<u8>,
    /// Protocol-specific representative value for a coarse level, not a measurement.
    pub estimated_percent: Option<u8>,
    pub charging: Option<bool>,
    pub voltage_mv: Option<u16>,
    pub approximate: bool,
    pub level: Option<BatteryLevel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryPercent {
    pub value: u8,
    pub approximate: bool,
}

impl BatteryPercent {
    pub fn label(self, unit: bool) -> String {
        format!(
            "{}{}{}",
            if self.approximate { "≈" } else { "" },
            self.value,
            if unit { "%" } else { "" }
        )
    }
}

impl Battery {
    pub fn display_percent(&self) -> Option<BatteryPercent> {
        if let Some(value) = self.percent {
            (value <= 100).then_some(BatteryPercent {
                value,
                approximate: self.approximate,
            })
        } else {
            self.estimated_percent
                .filter(|value| *value <= 100)
                .map(|value| BatteryPercent {
                    value,
                    approximate: true,
                })
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dpi {
    pub current: Option<u16>,
    pub current_y: Option<u16>,
    pub values: Vec<u16>,
    pub writable: bool,
    /// Effect of a numerical DPI write; absent when that operation is not supported.
    pub write_effect: Option<DpiWriteEffect>,
    pub stages: Vec<DpiStage>,
    pub active_stage: Option<u8>,
    pub profile: Option<u16>,
    /// Fingerprint of the complete configuration when the protocol has no profile ID.
    pub configuration_token: Option<u64>,
    pub stage_writable: bool,
    pub stage_editable: bool,
    /// Maximum stage count for add/remove operations; zero means a fixed table.
    pub max_stages: u8,
    pub stage_y: std::collections::BTreeMap<u8, u16>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PollingRate {
    pub current: Option<u16>,
    pub values: Vec<u16>,
    pub writable: bool,
    pub connection: Option<PollingRateConnection>,
    pub onboard_mode: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollingRateConnection {
    Wired,
    Wireless,
}

/// 传感器采样率 / 性能模式（ATK / VXE CompX 与 0xFF05 V2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensorSamplingMode {
    Basic,
    Competitive,
    CompetitiveMax,
    /// 固件只读上报的高阶模式（如竞技 MAX 13K），展示但不主动写入。
    CompetitiveMax13k,
}

impl SensorSamplingMode {
    pub fn label(self) -> &'static str {
        if crate::i18n::english() {
            match self {
                Self::Basic => "Basic",
                Self::Competitive => "Competitive",
                Self::CompetitiveMax => "Competitive MAX",
                Self::CompetitiveMax13k => "Competitive MAX 13K",
            }
        } else {
            match self {
                Self::Basic => "基础模式",
                Self::Competitive => "竞技模式",
                Self::CompetitiveMax => "竞技 MAX",
                Self::CompetitiveMax13k => "竞技 MAX 13K",
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SensorMode {
    pub current: Option<SensorSamplingMode>,
    pub values: Vec<SensorSamplingMode>,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpiStage {
    /// 协议中的原始档位编号；禁用档位不会导致后续编号重排。
    pub index: u8,
    pub value: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpiWriteEffect {
    Current,
    Stored,
}

pub const MAX_DPI_PRESETS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DpiPresets {
    pub enabled: bool,
    pub values: Vec<u16>,
    /// Values hidden by the stage-count selector, retained for restoration.
    pub hidden: Vec<u16>,
}

impl DpiPresets {
    pub fn valid(&self) -> bool {
        let all: Vec<_> = self.values.iter().chain(&self.hidden).copied().collect();
        !self.values.is_empty()
            && all.len() <= MAX_DPI_PRESETS
            && all.iter().all(|v| *v != 0)
            && all.iter().collect::<std::collections::BTreeSet<_>>().len() == all.len()
    }

    fn add(&mut self, dpi: &Dpi) -> bool {
        if dpi.write_effect.is_none() || self.values.len() >= MAX_DPI_PRESETS {
            return false;
        }
        let next = self.hidden.first().copied().or_else(|| {
            dpi.current
                .into_iter()
                .chain([400, 800, 1600, 3200])
                .chain(dpi.values.iter().copied())
                .find(|v| *v != 0 && dpi.values.contains(v) && !self.values.contains(v))
        });
        if let Some(value) = next {
            self.hidden.retain(|v| *v != value);
            self.values.push(value);
            self.values.sort_unstable();
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageContext {
    Profile(u16),
    Configuration(u64),
}

impl StageContext {
    pub fn profile(self) -> Result<u16, String> {
        match self {
            Self::Profile(profile) => Ok(profile),
            _ => Err("设备配置已变化，请刷新后重试".into()),
        }
    }
}

impl Dpi {
    pub fn disable_writes(&mut self) {
        self.writable = false;
        self.stage_writable = false;
        self.stage_editable = false;
    }
}

/// 设置只保存不透明标识，避免把设备序列号或接口路径写入配置。
pub fn stable_key(source: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for b in source.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}
