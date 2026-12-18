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
use crate::device::{DpiStage, DpiWriteEffect, PollingRate, PollingRateConnection, StageContext};
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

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
const RATE: u8 = 0x12;
const DPI_TABLE: u8 = 0x13;
const SET_RATE: u8 = 0x02;
const SET_DPI: u8 = 0x03;
/// 设备侧 DPI 以 50 为最小步进（raw × 50），本机实测 16..220（800..11000）。
const DPI_STEP: u16 = 50;
const DPI_MIN: u16 = 100;
const DPI_MAX: u16 = 26_000;
/// 官方 `0x434280` 给 DPI 写帧的 `[4]` 是常量 `0x25`（`1 + 4×9` 的最大记录长度），
/// 不是 payload 长度，原样照抄。
const DPI_WRITE_LEN: u8 = 0x25;
/// 官方 `device\mouse_vk m3 lite.xml` 的 `report_max="4"`，库里 `report_count=4`；
/// 实机只接受档位 1（250 Hz）与 2（500 Hz）：0 被接收器当成空值拒收，3（1000 Hz）也被拒。
/// 帧里的档位号仍是 `125 × 2^index`，读回值按此换算，不因可选列表收窄而误读。
const RATE_CODES: [(u8, u16); 2] = [(1, 250), (2, 500)];
const TIMEOUT_MS: u32 = 1500;
const WRITE_ATTEMPTS: usize = 4;
const READ_ATTEMPTS: usize = 3;
const RETRY_MS: u64 = 250;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒鼠标或重新插拔接收器后重试";
const ASLEEP: &str = "鼠标处于休眠状态，设置未下发；请晃一下鼠标唤醒后重试";
const REFUSED: &str = "设备拒绝了该设置值，请确认取值在设备支持范围内";
const UNCONFIRMED: &str = "设备未确认新设置，请唤醒鼠标后刷新再试";
const STALE: &str = "设备配置已变化，请刷新后重试";
const DPI_RANGE: &str = "该设备 DPI 需为 50 的整数倍，且在 100 到 26000 之间";
const RATE_RANGE: &str = "该设备仅支持 250 / 500 Hz 回报率";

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
    Some(Battery {
        percent,
        charging,
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

/// `0x12` 回帧只有一字节档位号，`125 × 2^index`。
fn rate(frame: &[u8]) -> Option<u16> {
    if status(frame, RATE) != Some(Status::Data) {
        return None;
    }
    let [index] = payload(frame)? else {
        return None;
    };
    if *index > 7 {
        return None;
    }
    125u16.checked_shl(*index as u32)
}

fn rate_values() -> Vec<u16> {
    RATE_CODES.iter().map(|(_, rate)| *rate).collect()
}

/// `0x13` 回帧：`[4]=1+4×count`，`[5]=(active<<4)|count`，随后 count 组 `x,y`（小端 u16，单位 50 DPI）。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Table {
    active: u8,
    count: u8,
    stages: Vec<(u16, u16)>,
}

impl Table {
    fn token(&self) -> u64 {
        self.stages.iter().fold(
            (self.active as u64) << 8 | self.count as u64,
            |hash, (x, y)| (hash ^ ((*x as u64) << 16 | *y as u64)).wrapping_mul(0x100_0000_01b3),
        )
    }
}

fn dpi_table(frame: &[u8]) -> Option<Table> {
    if status(frame, DPI_TABLE) != Some(Status::Data) {
        return None;
    }
    let data = payload(frame)?;
    let (&head, rest) = data.split_first()?;
    let count = head & 0x0f;
    let active = head >> 4;
    if count == 0 || count > 9 || active >= count || rest.len() != count as usize * 4 {
        return None;
    }
    let mut stages = Vec::with_capacity(count as usize);
    for entry in rest.as_chunks::<4>().0 {
        let x = u16::from_le_bytes([entry[0], entry[1]]).checked_mul(DPI_STEP)?;
        let y = u16::from_le_bytes([entry[2], entry[3]]).checked_mul(DPI_STEP)?;
        stages.push((x, y));
    }
    Some(Table {
        active,
        count,
        stages,
    })
}

fn dpi_of(table: &Table) -> Dpi {
    let mut dpi = Dpi {
        values: (DPI_MIN..=DPI_MAX).step_by(usize::from(DPI_STEP)).collect(),
        writable: true,
        write_effect: Some(DpiWriteEffect::Current),
        active_stage: Some(table.active),
        configuration_token: Some(table.token()),
        stage_writable: true,
        stage_editable: true,
        // The table has a fixed stage count: allow value edits, not add/remove.
        ..Default::default()
    };
    for (position, (x, y)) in table.stages.iter().enumerate() {
        let index = position as u8;
        dpi.stages.push(DpiStage { index, value: *x });
        dpi.stage_y.insert(index, *y);
        if index == table.active {
            dpi.current = Some(*x);
            dpi.current_y = Some(*y);
        }
    }
    dpi
}

fn rate_of(hz: u16) -> PollingRate {
    PollingRate {
        current: Some(hz),
        values: rate_values(),
        writable: true,
        connection: Some(PollingRateConnection::Wireless),
        onboard_mode: false,
    }
}

fn raw(dpi: u16) -> Option<u16> {
    (dpi.is_multiple_of(DPI_STEP) && (DPI_MIN..=DPI_MAX).contains(&dpi)).then_some(dpi / DPI_STEP)
}

fn read_with(
    target: &Target,
    detail: bool,
    mut exchange: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if target.backend != BackendId::ValkyrieM3 || target.address != 0 || !control(target.hid()?) {
        return Err(UNAVAILABLE.into());
    }
    let info = exchange(&read_request(INFO)).ok_or(UNAVAILABLE)?;
    let battery = battery(&info).ok_or(UNAVAILABLE)?;
    let (dpi, polling_rate) = if detail {
        let dpi = exchange(&read_request(DPI_TABLE))
            .and_then(|frame| dpi_table(&frame))
            .map(|table| dpi_of(&table))
            .unwrap_or_default();
        let polling_rate = exchange(&read_request(RATE))
            .and_then(|frame| rate(&frame))
            .map(rate_of)
            .unwrap_or_default();
        (dpi, polling_rate)
    } else {
        (Dpi::default(), PollingRate::default())
    };
    let mut target = target.clone();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi,
        polling_rate,
        sensor_mode: Default::default(),
    })
}

fn talk(
    device: &mut HidDevice,
    interface: &HidInterface,
    packet: &[u8],
    operation: &'static str,
) -> Option<Vec<u8>> {
    let command = packet[1];
    let started = Instant::now();
    let response = device.transact(packet, TIMEOUT_MS, |frame| status(frame, command).is_some());
    trace::record(
        interface,
        BackendId::ValkyrieM3,
        operation,
        0,
        command,
        packet.len(),
        response.as_ref().map_or(0, Vec::len),
        started,
        if response.is_some() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::NoReply
        },
    );
    response
}

/// 下发一个写帧并等待应答。
///
/// 实机语义：`00 01` 是接受（回帧原样带回写入的值，并且设备状态随即改变）、
/// `03 01` 是拒收（同为回显，但状态不走）、`02 FF` 是休眠。
/// 因此 `03 01` 不能当成成功，休眠也不能靠重发唤醒。
fn send(
    exchange: &mut impl FnMut(&[u8], &'static str) -> Option<Vec<u8>>,
    packet: &[u8],
    operation: &'static str,
) -> Result<(), String> {
    let command = packet[1];
    for attempt in 0..WRITE_ATTEMPTS {
        match exchange(packet, operation)
            .as_deref()
            .and_then(|frame| status(frame, command))
        {
            Some(Status::Data) => return Ok(()),
            Some(Status::Ack) => return Err(REFUSED.into()),
            Some(Status::Rejected) => return Err(ASLEEP.into()),
            _ => {}
        }
        if attempt + 1 < WRITE_ATTEMPTS {
            std::thread::sleep(Duration::from_millis(RETRY_MS));
        }
    }
    Err(UNAVAILABLE.into())
}

fn read_rate(exchange: &mut impl FnMut(&[u8], &'static str) -> Option<Vec<u8>>) -> Option<u16> {
    let frame = exchange(&read_request(RATE), "query-rate")?;
    rate(&frame)
}

enum Change {
    Dpi(u16),
    Stage(DpiStage, StageContext),
    Edit(DpiStage, StageContext, u16, u16, u16),
    Rate(u16),
}

impl DeviceBackend for ValkyrieM3 {
    fn discover(&self, _api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces))
    }

    fn read(&self, _api: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        let i = target.hid()?;
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        if target.backend != BackendId::ValkyrieM3 || target.address != 0 || !control(i) {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open(i)?;
        read_with(target, detail, |packet| {
            let operation = match packet[1] {
                INFO => "query-battery",
                DPI_TABLE => "query-dpi",
                _ => "query-rate",
            };
            talk(&mut device, i, packet, operation)
        })
    }
}
