//! 协议层：读状态、写寄存器、备份/还原。
//!
//! 所有偏移都遵循文档约定：**下标 0 是 report id**（`hid.rs` 的 `xfer` 已经做过对齐，
//! 无论设备回包是从 report id 还是从 cmd 字节开始）。
//!
//! 写入是**一个寄存器文件**：`cmd 0x51 / sub 0x31 / 寄存器号`，改完用 `cmd 0x50 / sub 0x03` 提交进 flash。
//! 另有三个独立命令族：LOD（`0x35`）、灯光（`0x28`）、按键（`0x21`）。

use crate::hid::{is_nak, HidDevice, DEFAULT_TIMEOUT_MS};

/// DPI 档位数量（本型号固定 4）
pub const DPI_STAGES: usize = 4;
/// DPI 步进。只能写 50 的整数倍，否则被设备静默截断。
pub const DPI_STEP: i32 = 50;
/// DPI 允许范围（含两端）。用户可写范围，`ops::set_dpi` 用它做校验。
pub const DPI_MIN: i32 = 100;
pub const DPI_MAX: i32 = 42000;
/// 由 [`DPI_MIN`] / [`DPI_MAX`] 推出的编码边界。
///
// 编码边界由 DPI_MIN/DPI_STEP 算出（见下方常量），改参数时自动跟着变。
pub const DPI_ENC_MIN: i32 = (DPI_MIN - DPI_STEP) / DPI_STEP;
pub const DPI_ENC_MAX: i32 = (DPI_MAX - DPI_STEP) / DPI_STEP;
/// 按键槽位数量
pub const BUTTON_SLOTS: usize = 8;
/// 本型号唯一灯区（滚轮）的设备索引
pub const LIGHT_ZONE: u8 = 0;

/// 8 个按键槽位的物理键源码，顺序固定、不可改（改的是 dst）。
pub const BUTTON_SRC: [u16; BUTTON_SLOTS] = [
    0x01F0, // 0 左键
    0x01F1, // 1 右键
    0x01F2, // 2 滚轮按下
    0x01E4, // 3 侧键后退
    0x01E5, // 4 侧键前进
    0x01E6, // 5 DPI 键
    0x01E8, // 6 滚轮上
    0x01E9, // 7 滚轮下
];

pub const BUTTON_NAME: [&str; BUTTON_SLOTS] = [
    "左键",
    "右键",
    "滚轮按下",
    "侧键后退",
    "侧键前进",
    "DPI键",
    "滚轮上",
    "滚轮下",
];

// ==================== 编解码 ====================

/// DPI 解码：`dpi = enc * 50 + 50`
pub fn decode_dpi(enc: i32) -> i32 {
    enc * DPI_STEP + DPI_STEP
}

pub const SLEEP_NEVER: u8 = 0xFF;

/// 休眠档位是不是一个有定义的值。
///
// 设备不校验该字节，5..254 是未定义值，这里必须挡住。

// ==================== 状态 ====================

/// 设备的完整可读写状态。备份文件就是它的文本形式。
#[derive(Default, Clone)]
pub struct State {
    // —— 性能块（12 04 00）——
    pub poll_code: u8,
    pub debounce_code: u8,
    pub angle_snap: u8,
    pub angle_tuning: i16,

    // —— DPI 数值与颜色（12 04 02 / 12 04 03）——
    pub enc: [i32; DPI_STAGES],
    pub rgb: [[u8; 3]; DPI_STAGES],

    // —— profile 与当前档位（12 00 00）——
    pub profile: u8,
    pub active_stage: u8,

    // —— 能量块（12 07 00）——
    pub power: u8,
    pub sleep_mode: u8,
    pub low_warn: u8,
    pub voltage_mv: u16,
    pub charging: u8,
    pub battery_type: u8,
    pub full_effect: u8,

    // —— LOD 与表面标定（12 06 00）——
    pub surface_type: u8,
    pub material: u8,
    pub surface_extra: u8,
    pub lod: u8,
    /// 表面标定 k 值（写 LOD 会重置它，备份时必须记下来）
    pub calib: [u8; 3],

    // —— 灯光（12 03 00）——
    pub light_mode: u8,
    pub light_bright: u8,
    pub light_rgb: [u8; 3],
    pub light_dir: u8,
    pub light_random: u8,
    pub light_speed: u8,

    // —— 按键（12 05 00）——
    pub buttons: [u16; BUTTON_SLOTS],
}

impl State {
    /// 取某档 DPI 的解析值。
    ///
    /// `stage` 来自界面/备份文件/CLI 参数，越界时按最后一档处理 —— 这类下标
    /// 越界不该让整个进程 panic。逻辑上的范围校验在 `ops` 层已经做过。
    pub fn dpi(&self, stage: usize) -> i32 {
        decode_dpi(self.enc[stage.min(DPI_STAGES - 1)])
    }
}

// ==================== 读 ====================

/// 解析性能块 `12 04 00`：回报率在 b13、去抖 b15、角度吸附 b17、角度微调 b19..20（signed LE16）。
///
/// 纯函数：只吃字节，不碰设备。缓存里的原始帧也走这里，保证「读设备」和「读缓存」结果一致。
pub fn parse_perf(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) {
        return Err("设备 NAK 了 12 04 00".into());
    }
    if m.len() < 21 {
        return Err(format!("12 04 00 回帧过短：{} 字节", m.len()));
    }
    // 本型号 booster 位为 0，高 4 位为 0 时取低 3 位
    let raw = m[13];
    let high = (raw >> 4) & 0x0F;
    st.poll_code = if high > 0 { high } else { raw & 0x07 };
    st.debounce_code = m[15];
    st.angle_snap = m[17];
    st.angle_tuning = (m[19] as i16) | ((m[20] as i16) << 8);
    Ok(())
}

/// 解析 4 档 DPI 数值 `12 04 02`。
pub fn parse_dpi(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 5 + DPI_STAGES * 4 {
        return Err("12 04 02 回帧无效".into());
    }
    for (i, slot) in st.enc.iter_mut().enumerate() {
        let at = 5 + i * 4;
        *slot = m[at] as i32 | ((m[at + 1] as i32) << 8);
    }
    Ok(())
}

/// 解析 4 档颜色 `12 04 03`。
pub fn parse_colors(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 5 + DPI_STAGES * 3 {
        return Err("12 04 03 回帧无效".into());
    }
    for (i, slot) in st.rgb.iter_mut().enumerate() {
        let at = 5 + i * 3;
        *slot = [m[at], m[at + 1], m[at + 2]];
    }
    Ok(())
}

/// 解析 profile 与当前 DPI 档位 `12 00 00`：b11 = profile（0 起），b12 = 当前档位（1 起）。
pub fn parse_profile(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 13 {
        return Err("12 00 00 回帧无效".into());
    }
    st.profile = m[11];
    st.active_stage = m[12];
    Ok(())
}

/// 解析电量与能量块 `12 07 00`：
/// b5 电量 b6 休眠 b7 低电量阈值 b8..9 电压mV b10 充电 b11 电池类型 b12 充满效果。
pub fn parse_energy(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 13 {
        return Err("12 07 00 回帧无效".into());
    }
    st.power = m[5];
    st.sleep_mode = m[6];
    st.low_warn = m[7];
    st.voltage_mv = m[8] as u16 | ((m[9] as u16) << 8);
    st.charging = m[10];
    st.battery_type = m[11];
    st.full_effect = m[12];
    Ok(())
}

/// 解析 LOD 与表面标定 `12 06 00`：b5/b6 表面类型与材质、b7 未用、b8 LOD、b9..b11 标定 k 值。
pub fn parse_lod(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 12 {
        return Err("12 06 00 回帧无效".into());
    }
    st.surface_type = m[5];
    st.material = m[6];
    st.surface_extra = m[7];
    st.lod = m[8];
    st.calib = [m[9], m[10], m[11]];
    Ok(())
}

/// 解析灯光 `12 03 00`：b5 模式 b6 亮度 b7..9 RGB b11 方向 b12 随机 b13 速度。
pub fn parse_light(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 14 {
        return Err("12 03 00 回帧无效".into());
    }
    st.light_mode = m[5];
    st.light_bright = m[6];
    st.light_rgb = [m[7], m[8], m[9]];
    st.light_dir = m[11];
    st.light_random = m[12];
    st.light_speed = m[13];
    Ok(())
}

/// 解析按键绑定 `12 05 00`：槽位 i 的动作码在 `b[5+2i]`（LE16）。
pub fn parse_buttons(m: &[u8], st: &mut State) -> Result<(), String> {
    if is_nak(m) || m.len() < 5 + BUTTON_SLOTS * 2 {
        return Err("12 05 00 回帧无效".into());
    }
    for (i, slot) in st.buttons.iter_mut().enumerate() {
        let at = 5 + i * 2;
        *slot = m[at] as u16 | ((m[at + 1] as u16) << 8);
    }
    Ok(())
}

// ==================== 身份信息 ====================

/// 身份信息（只读，`info` 用）
#[derive(Default, Clone)]
pub struct Identity {
    pub model_name: String,
    pub wired_pid: u16,
    pub wireless_pid: u16,
    pub mouse_sn: String,
    pub dongle_sn: String,
    pub mouse_mac: String,
    pub dongle_mac: String,
    pub dongle_firmware: String,
    pub booster: bool,
}

impl Identity {
    pub fn device_id(&self) -> Option<&str> {
        let serial = self.mouse_sn.trim();
        if !serial.is_empty() {
            return Some(serial);
        }
        self.device_mac()
    }

    fn device_mac(&self) -> Option<&str> {
        let mac = self.mouse_mac.trim();
        (!mac.is_empty()
            && mac != "00:00:00:00:00:00"
            && !mac.eq_ignore_ascii_case("FF:FF:FF:FF:FF:FF"))
        .then_some(mac)
    }

    pub fn same_device(&self, other: &Self) -> bool {
        if self.conflicts_with(other) {
            return false;
        }
        let serial = self.mouse_sn.trim();
        let other_serial = other.mouse_sn.trim();
        if !serial.is_empty() && !other_serial.is_empty() {
            return serial == other_serial;
        }
        match (self.device_mac(), other.device_mac()) {
            (Some(mac), Some(other)) => mac.eq_ignore_ascii_case(other),
            _ => false,
        }
    }

    pub fn conflicts_with(&self, other: &Self) -> bool {
        let serial = self.mouse_sn.trim();
        let other_serial = other.mouse_sn.trim();
        (!serial.is_empty() && !other_serial.is_empty() && serial != other_serial)
            || matches!((self.device_mac(), other.device_mac()), (Some(mac), Some(other))
                if !mac.eq_ignore_ascii_case(other))
    }

    /// 界面上显示的型号名：PID 对照表优先，其次固件自报名（见 [`crate::devices`]）。
    pub fn display_name(&self) -> String {
        crate::devices::display_name(&self.model_name, self.wired_pid, self.wireless_pid)
    }
}

fn ascii_at(bytes: &[u8], from: usize) -> String {
    if from >= bytes.len() {
        return String::new();
    }
    let end = bytes[from..]
        .iter()
        .position(|&b| b == 0)
        .map(|p| from + p)
        .unwrap_or(bytes.len());
    bytes[from..end]
        .iter()
        .take_while(|&&b| (0x20..0x7F).contains(&b))
        .map(|&b| b as char)
        .collect::<String>()
        .trim()
        .to_string()
}

fn mac_at(bytes: &[u8], from: usize) -> String {
    if from + 6 > bytes.len() {
        return String::new();
    }
    let b = &bytes[from..from + 6];
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        b[0], b[1], b[2], b[3], b[4], b[5]
    )
}

/// 从 `7D 02 01` 解析型号名（ASCII 从下标 5 起）。
pub fn parse_model_name(m: &[u8]) -> String {
    ascii_at(m, 5)
}

/// 从 `7D 02 00` 解析有线模式 PID（LE16 在下标 5）。
pub fn parse_pid_at5(m: &[u8]) -> u16 {
    if m.len() < 7 {
        return 0;
    }
    m[5] as u16 | ((m[6] as u16) << 8)
}

/// 从 `7D 20 02` 解析 booster 标志（b4 == 1 表示支持 2000Hz 以上）。
pub fn parse_booster(m: &[u8]) -> bool {
    m.len() > 4 && m[4] == 1
}

/// 从 `FB 02 00` / `FB 02 01` 解析链路 MAC（b6..b11）。
pub fn parse_mac(m: &[u8]) -> String {
    mac_at(m, 6)
}

/// 从 `12 12 02` 解析鼠标 SN（ASCII 从下标 5 起）。
pub fn parse_sn(m: &[u8]) -> String {
    ascii_at(m, 5)
}

/// 从 `A1 00` 解析接收器 SN：**前 12 字符**（第 13 字节是相邻字段，不是 SN 的一部分）。
pub fn parse_dongle_sn(m: &[u8]) -> String {
    ascii_at(m, 4).chars().take(12).collect()
}

pub fn parse_dongle_fw(m: &[u8]) -> String {
    if m.len() < 8 {
        return String::new();
    }
    format!("{}.{:02}.{:02}", m[5], m[6], m[7])
}

// ==================== 写 ====================

/// 提交进 flash：`0x50 0x03`。回全零是**正常**，不是 NAK。
pub fn commit(dev: &mut HidDevice, rid: u8) -> Option<Vec<u8>> {
    dev.xfer(rid, 0x50, 0x03, &[], DEFAULT_TIMEOUT_MS)
}

// ==================== 打印 ====================
