//! 瓦尔基里 VK M3 lite 2.4G 接收器（249A:5C2F）的 33 字节中断协议后端。
//!
//! 协议取自官方驱动 `VK M3 Series.exe`：`0x44a240` 组包（`word[0]=0x1000`、
//! `[32]=sum([5..=31])`、`WriteFile` 33 字节、随后 30ms×50 次轮询 `[1]==0`），
//! `0x44a340` 通用收发；实机抓帧复核（见 docs/PROTOCOLS.md）。
//!
//! 帧格式：`[0]=0`、`[1]=命令`、`[3]=0`（读）/`1`（写）、`[4]=payload 长度`、
//! `[5..]` 为 payload、`[32]` 为校验和。读回帧的 `[2]/[3]` 表示状态：
//! `00 01` 带数据成功（写命令则是「接受并生效」）、`03 01` 写命令被拒收、
//! `01 00` 处理中（需重发）、`02 FF` 失败（鼠标休眠时设置命令一律如此）。
//!
//! 命令：`0x10` 设备信息/电量、`0x12` 回报率、`0x13` DPI 档位表；
//! 写 `0x02` 回报率、`0x03` DPI 整表（表头高半字节就是当前档）。
//! 设置写入后立刻读回校验，不发送 `0x0F`：实机证明 `0x0F` + `FF` 是「恢复默认」，
//! 会把回报率打回 250 Hz、DPI 打回 XML 默认值，绝不能跟在写后面当提交用。
//!
//! 该接口的 HID 描述符没有可解析的 Button/Value caps，且 `FeatureLen=0`，
//! 拿不到 report ID、也没有 Feature 报告可用 —— 只能走 WriteFile/ReadFile 的中断
//! OUT/IN 通道，因此身份证据是协议层的型号回显，而不是描述符。

use super::*;
use crate::hid::HidDevice;

pub struct ValkyrieM3;

const VID: u16 = 0x249a;
const PID: u16 = 0x5c2f;
/// 只有 MI_02 是厂商命令接口（MI_00 是鼠标、MI_01 是键盘/多媒体）。
const INTERFACE: &str = "&mi_02";
const LENGTH: usize = 33;
const INFO: u8 = 0x10;
/// payload = "M220"(4) + bcdDevice(2) + `11 01 00 5B 01`(5)。
const PAYLOAD_LEN: usize = 0x0b;
const MODEL: &[u8] = b"M220";
/// payload 内 `11 01 [00] 5B 01` 的充电位（帧内下标）：放电 0、充电中 1，见 2026-12-10 实机对照。
const CHARGING: usize = 13;
/// payload 内 `11 01 00 [5B] 01` 的百分比位置（帧内下标）。
const PERCENT: usize = 14;
const TIMEOUT_MS: u32 = 1500;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒鼠标或重新插拔接收器后重试";

/// 校验和覆盖 `[5..=31]`，写入 `[32]`（官方 `0x44a240`/`0x44a340` 一致）。
fn checksum(frame: &[u8]) -> u8 {
    frame[5..=31]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

/// 读请求：`[3]=0`、无 payload。
fn read_request(command: u8) -> [u8; LENGTH] {
    let mut packet = [0u8; LENGTH];
    packet[1] = command;
    packet[LENGTH - 1] = checksum(&packet);
    packet
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Data,
    Ack,
    Pending,
    Rejected,
}

/// 只认命令字、校验和都对得上的帧，再按 `[2]/[3]` 分类。
fn status(frame: &[u8], command: u8) -> Option<Status> {
    if frame.len() != LENGTH || frame[0] != 0x00 || frame[1] != command {
        return None;
    }
    if checksum(frame) != frame[LENGTH - 1] {
        return None;
    }
    match (frame[2], frame[3]) {
        (0x00, 0x01) => Some(Status::Data),
        (0x03, _) => Some(Status::Ack),
        (0x01, _) => Some(Status::Pending),
        (0x02, _) => Some(Status::Rejected),
        _ => None,
    }
}

/// 取 payload：长度字段必须落在帧内，且其后直到校验位全为零。
fn payload(frame: &[u8]) -> Option<&[u8]> {
    let len = frame[4] as usize;
    if 5 + len > LENGTH - 1 || frame[5 + len..LENGTH - 1].iter().any(|byte| *byte != 0) {
        return None;
    }
    Some(&frame[5..5 + len])
}

fn control(i: &HidInterface) -> bool {
    i.vendor_id == VID
        && i.product_id == PID
        && i.usage_page == 0x0001
        && i.usage == 0
        && i.input_len as usize == LENGTH
        && i.output_len as usize == LENGTH
        && i.feature_len == 0
        && i.path.to_ascii_lowercase().contains(INTERFACE)
}

fn discover_with(interfaces: &[HidInterface]) -> Vec<Target> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .map(|i| {
            let mut target = Target::new(BackendId::ValkyrieM3, i, 0);
            target.name = "Valkyrie VK M3 lite".into();
            target.family = DeviceFamily::Mouse;
            target
        })
        .collect()
}

/// 只接受型号回显与校验和都对得上的设备信息帧，其他帧一律不当作电量证据。
fn battery(frame: &[u8]) -> Option<Battery> {
    if status(frame, INFO) != Some(Status::Data) || payload(frame)?.len() != PAYLOAD_LEN {
        return None;
    }
    if frame[5..5 + MODEL.len()] != *MODEL {
        return None;
    }
    if frame[PERCENT] > 100 {
        return None;
    }
    // 2026-12-10 实测：同一只鼠标放电时 `[13]=0 [14]=91`，插线充电后 `[13]=1 [14]=100`，
    // 拔线立刻回 `[13]=0 [14]=94`。只认 0/1，其他取值留作未知，避免把新固件的别的语义当成充电状态。
    let charging = match frame[CHARGING] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    // 充电态的 `[14]=100` 已被 91 → 100 → 94 的拔线对照证明是该状态下的固定读数，不是剩余容量。
    // 与英菲克 IN9 等路径一致：充电时只报充电，不发布这个占位百分比。
    let percent = (charging != Some(true)).then_some(frame[PERCENT]);
    Some(Battery::reading(percent, charging))
}

impl DeviceBackend for ValkyrieM3 {
    fn discover(&self, _api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces))
    }

    fn read(&self, _api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let i = &target.interface;
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        if target.backend != BackendId::ValkyrieM3 || target.address != 0 || !control(i) {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open(i)?;
        let info = device
            .transact(&read_request(INFO), TIMEOUT_MS, |frame| {
                status(frame, INFO).is_some()
            })
            .ok_or(UNAVAILABLE)?;
        let battery = battery(&info).ok_or(UNAVAILABLE)?;
        let mut target = target.clone();
        target.verified_identity = true;
        Ok(Snapshot::fresh(target, battery))
    }
}
