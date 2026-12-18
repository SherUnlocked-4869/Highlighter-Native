//! Report 8 / 16-byte CompX configuration channel, independent of the keyboard protocol.
//! Wire format and sensor layouts are documented in docs/PROTOCOLS.md.
use super::*;
use crate::{
    device::{DpiStage, PollingRate, SensorMode, SensorSamplingMode},
    hid::HidDevice,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub struct CompX;
const REPORT: u8 = 8;
const TIMEOUT: u32 = 700;
const SENSOR_MODE_ADDR: u16 = 0x00b5;
const SENSOR_MODE_LEN: usize = 6;
const SENSOR_MODE_MARKER: [u8; 2] = [0x06, 0x4f];
const RATES: [(u8, u16); 7] = [
    (8, 125),
    (4, 250),
    (2, 500),
    (1, 1000),
    (16, 2000),
    (32, 4000),
    (64, 8000),
];

fn decode_sensor_mode(raw: &[u8]) -> Option<SensorSamplingMode> {
    if raw.len() != SENSOR_MODE_LEN || raw[2..4] != SENSOR_MODE_MARKER {
        return None;
    }
    match scalar(&raw[4..6])? {
        0 => Some(SensorSamplingMode::Basic),
        1 => Some(SensorSamplingMode::Competitive),
        2 => Some(SensorSamplingMode::CompetitiveMax),
        3 => Some(SensorSamplingMode::CompetitiveMax13k),
        _ => None,
    }
}

fn control(i: &HidInterface) -> bool {
    matches!(i.vendor_id, 0x3554 | 0x373b)
        && i.usage_page == 0xff02
        && i.usage == 2
        && i.input_len == 17
        && i.output_len == 17
        && (i.vendor_id, i.product_id) != (0x3554, 0xf508)
}

fn power_only(i: &HidInterface) -> bool {
    i.vendor_id == 0x3554 && matches!(i.product_id, 0xf503 | 0xf506 | 0xfb26 | 0xfb3e)
}

fn known_name(i: &HidInterface) -> Option<&'static str> {
    match (i.vendor_id, i.product_id) {
        (0x3554, 0xf503) => Some("VGN F1 MOBA 2.4G Receiver"),
        (0x3554, 0xf506) => Some("VGN F1 MOBA"),
        (0x3554, 0xfb26) => Some("DELUX M900 Ultra / GH8K Receiver"),
        (0x3554, 0xfb3e) => Some("VGN 2.4G Receiver"),
        (0x3554, 0xfb56 | 0xfb57) => Some("VGN Dragonfly F2 Master+"),
        _ => None,
    }
}

fn power_only_proven(api: &HidApi, i: &HidInterface) -> bool {
    descriptor::Descriptor::open(api, i)
        .is_some_and(|descriptor| descriptor.only_input_output_report(i, REPORT, 17))
}

fn candidate(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::CompX, i, 0);
    // Shared receiver serial strings are not evidence that two interfaces are one mouse.
    target.family = DeviceFamily::Mouse;
    if let Some(name) = known_name(i) {
        target.name = name.into();
    } else if target.name.is_empty() {
        target.name = "CompX Mouse".into();
    }
    target
}

/// One mouse that enumerates as two USB devices: its receiver and its cable.
struct PairedLink {
    vendor: u16,
    receiver: u16,
    wired: u16,
    id: [u8; 2],
}

// 仅收录实机确认过两端 CID/MID 与序列号一致的组合；接收器 PID 单独不能代表型号。
const PAIRED_LINKS: [PairedLink; 1] = [PairedLink {
    vendor: 0x373b,
    receiver: 0x11fe,
    wired: 0x11ed,
    id: [1, 12],
}];

fn paired_link(i: &HidInterface) -> Option<&'static PairedLink> {
    PAIRED_LINKS.iter().find(|link| {
        i.vendor_id == link.vendor && (i.product_id == link.receiver || i.product_id == link.wired)
    })
}

fn identity_key(i: &HidInterface, id: [u8; 2]) -> String {
    crate::device::stable_key(&format!("{}:cidmid:{}:{}", candidate(i).key, id[0], id[1]))
}

/// The key both ends of a paired mouse share.
fn pair_key(i: &HidInterface, id: [u8; 2]) -> Option<String> {
    let link = paired_link(i).filter(|link| link.id == id && !i.serial.is_empty())?;
    Some(crate::device::stable_key(&format!(
        "compx-pair:{:04x}:{:04x}:{}:{}:{}",
        link.vendor, link.receiver, id[0], id[1], i.serial
    )))
}

/// A second receiver or cable of the same kind makes the association unprovable.
fn unambiguous(i: &HidInterface, interfaces: &[HidInterface]) -> bool {
    paired_link(i).is_some_and(|link| {
        [link.receiver, link.wired].into_iter().all(|pid| {
            interfaces
                .iter()
                .filter(|other| {
                    control(other) && other.vendor_id == link.vendor && other.product_id == pid
                })
                .count()
                <= 1
        })
    })
}

// The guard spans the complete read/modify/verify operation, including diagnostic reads.
fn channel_lock(path: &str) -> Arc<Mutex<()>> {
    super::channel::lock(path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
    Legacy,
    Step50,
    Ultra,
    Master,
    Se,
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    codec: Codec,
    min: u16,
    max: u16,
    stages: u8,
    r1: bool,
}

impl Layout {
    fn for_identity(i: &HidInterface, id: Option<[u8; 2]>) -> Option<Self> {
        if i.vendor_id == 0x3554 && matches!(i.product_id, 0xfb56 | 0xfb57) {
            return Some(Self {
                codec: Codec::Legacy,
                min: 50,
                max: 26000,
                stages: 8,
                r1: false,
            });
        }
        // 运行时根据 CID/MID 选择对应传感器编码规格，避免仅凭品牌猜测。
        let (codec, min, max, r1) = match id {
            // PAW3950 Ultra（10–42000 DPI，支持 10/50/100 步进）
            Some(
                [1, 3 | 8] | [2, 42 | 43 | 45 | 46 | 50 | 53 | 65 | 87 | 125 | 126 | 127 | 133],
            ) => (Codec::Ultra, 10, 42000, false),
            Some([1, 31 | 52]) => (Codec::Master, 50, 40000, false),
            // 早期 VXE R1 1K / 分组写入固件
            Some([2, 11 | 12 | 27]) => (Codec::Step50, 100, 30000, true),
            Some([2, 32]) => (Codec::Se, 200, 18000, true),
            // PAW3950 / PAW3950DM（50–36000 DPI）
            Some([2, 36 | 37 | 38 | 39 | 40 | 41 | 47 | 55 | 64 | 66]) => {
                (Codec::Step50, 50, 36000, false)
            }
            // PAW3395 / PAW3395 Ultra（100–30000 DPI）
            Some([2, 7 | 8 | 28 | 49 | 54 | 83 | 85 | 100 | 114]) => {
                (Codec::Step50, 100, 30000, false)
            }
            _ => return None,
        };
        Some(Self {
            codec,
            min,
            max,
            stages: if r1 || codec == Codec::Legacy { 8 } else { 6 },
            r1,
        })
    }

    fn record_len(self) -> usize {
        if self.codec == Codec::Master {
            6
        } else {
            4
        }
    }
    fn address(self, stage: u8) -> u16 {
        (if self.codec == Codec::Master {
            0x1b00
        } else {
            0x0c
        }) + u16::from(stage) * self.record_len() as u16
    }
    fn valid(self, dpi: u16) -> bool {
        if !(self.min..=self.max).contains(&dpi) {
            return false;
        }
        match self.codec {
            Codec::Ultra => dpi.is_multiple_of(if dpi <= 10000 {
                10
            } else if dpi <= 30000 {
                50
            } else {
                100
            }),
            Codec::Legacy => dpi.is_multiple_of(50),
            Codec::Step50 => dpi.is_multiple_of(if dpi <= 30000 { 50 } else { 100 }),
            Codec::Master => dpi.is_multiple_of(10),
            Codec::Se => dpi.is_multiple_of(if dpi <= 10000 { 50 } else { 100 }),
        }
    }
    fn options(self) -> Vec<u16> {
        (self.min..=self.max)
            .filter(|dpi| self.valid(*dpi))
            .collect()
    }

    fn axis(self, low: u8, flags: u8) -> Option<u16> {
        let code = u32::from(low) | (u32::from(flags >> 2) << 8);
        let value = match self.codec {
            Codec::Legacy if flags & 3 == 0 => (code + 1) * 50,
            Codec::Step50 if flags & 2 == 0 => (code + 1) * if flags & 1 == 0 { 50 } else { 100 },
            Codec::Ultra => {
                let base = if flags & 2 == 0 {
                    (code + 1) * 10
                } else {
                    10050 + code * 50
                };
                base * if flags & 1 == 0 { 1 } else { 2 }
            }
            Codec::Se if flags & !2 == 0 => {
                let position = se_codes().position(|v| v == low)? as u32;
                let base = (position + 1) * 50;
                if flags == 2 && base <= 5000 {
                    return None;
                }
                base * if flags == 2 { 2 } else { 1 }
            }
            _ => return None,
        };
        u16::try_from(value).ok().filter(|v| self.valid(*v))
    }

    fn decode(self, bytes: &[u8]) -> Option<(u16, u16)> {
        if bytes.len() != self.record_len() || sum(bytes) != 0x55 {
            return None;
        }
        if self.codec == Codec::Master {
            let flags = bytes[4];
            if flags & !0x11 != 0 {
                return None;
            }
            let x = (u32::from(u16::from_le_bytes([bytes[0], bytes[1]])) + 1)
                * if flags & 1 != 0 { 2 } else { 1 };
            let y = (u32::from(u16::from_le_bytes([bytes[2], bytes[3]])) + 1)
                * if flags & 0x10 != 0 { 2 } else { 1 };
            let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
            return (self.valid(x) && self.valid(y)).then_some((x, y));
        }
        Some((
            self.axis(bytes[0], bytes[2] & 15)?,
            self.axis(bytes[1], bytes[2] >> 4)?,
        ))
    }

    fn encode(self, x: u16, y: u16) -> Option<Vec<u8>> {
        if !self.valid(x) || !self.valid(y) {
            return None;
        }
        let mut result = if self.codec == Codec::Master {
            let mut row = Vec::from((x - 1).to_le_bytes());
            row.extend((y - 1).to_le_bytes());
            row.push(0);
            row
        } else {
            let axis = |dpi: u16| -> Option<(u8, u8)> {
                if self.codec == Codec::Se {
                    let doubled = dpi > 10000;
                    let index = usize::from(dpi / if doubled { 100 } else { 50 } - 1);
                    return Some((se_codes().nth(index)?, if doubled { 2 } else { 0 }));
                }
                let doubled = dpi > 30000;
                let base = u32::from(dpi) / if doubled { 2 } else { 1 };
                let (code, mode) = if self.codec == Codec::Ultra {
                    if base <= 10000 {
                        (base / 10 - 1, 0)
                    } else {
                        ((base - 10050) / 50, 2)
                    }
                } else {
                    (base / 50 - 1, 0)
                };
                Some((
                    code as u8,
                    ((code >> 8) as u8) << 2 | mode | u8::from(doubled),
                ))
            };
            let (lx, fx) = axis(x)?;
            let (ly, fy) = axis(y)?;
            vec![lx, ly, fx | (fy << 4)]
        };
        result.push(0x55u8.wrapping_sub(sum(&result)));
        (self.decode(&result) == Some((x, y))).then_some(result)
    }
}

// PAW3395SE's non-linear register values; these are protocol data, not a model catalog.
fn se_codes() -> impl Iterator<Item = u8> {
    const UNUSED: [u8; 35] = [
        7, 13, 20, 26, 33, 40, 46, 53, 60, 66, 73, 80, 86, 93, 100, 106, 113, 120, 126, 133, 140,
        146, 153, 160, 166, 173, 180, 186, 193, 200, 206, 213, 220, 226, 233,
    ];
    (1..=235).filter(|v| !UNUSED.contains(v))
}
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |s, b| s.wrapping_add(*b))
}
fn packet(command: u8, address: u16, data: &[u8], length: usize) -> [u8; 17] {
    let mut p = [0; 17];
    p[0] = REPORT;
    p[1] = command;
    p[3..5].copy_from_slice(&address.to_be_bytes());
    p[5] = length as u8;
    p[6..6 + data.len()].copy_from_slice(data);
    p[16] = 0x55u8.wrapping_sub(sum(&p[..16]));
    p
}
fn valid_frame(r: &[u8], command: u8) -> bool {
    r.len() == 17 && r[0] == REPORT && r[1] == command && r[2] == 0 && sum(r) == 0x55
}
fn pair(v: u8) -> [u8; 2] {
    [v, 0x55u8.wrapping_sub(v)]
}
fn scalar(bytes: &[u8]) -> Option<u8> {
    (bytes.len() == 2 && sum(bytes) == 0x55).then(|| bytes[0])
}

fn control_output(i: &HidInterface) -> bool {
    // Confirmed Windows SET_REPORT transport; other CompX generations keep their transport.
    i.vendor_id == 0x373b && matches!(i.product_id, 0x10c9 | 0x1278)
}

trait Channel {
    fn exchange(&mut self, p: &[u8], matcher: &mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>>;
    fn settle(&self) {}
}
struct DeviceChannel {
    device: HidDevice,
    control: bool,
}
impl DeviceChannel {
    fn open(i: &HidInterface) -> Result<Self, String> {
        Ok(Self {
            device: HidDevice::open(i)?,
            control: control_output(i),
        })
    }
}
impl Channel for DeviceChannel {
    fn exchange(&mut self, p: &[u8], matcher: &mut dyn FnMut(&[u8]) -> bool) -> Option<Vec<u8>> {
        if self.control {
            self.device.transact_control_output(p, TIMEOUT, matcher)
        } else {
            self.device.transact(p, TIMEOUT, matcher)
        }
    }
    fn settle(&self) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Session<C> {
    channel: C,
    interface: HidInterface,
    id: Option<[u8; 2]>,
    layout: Option<Layout>,
}
struct Config {
    dpi: Dpi,
    rate: PollingRate,
    sensor_mode: SensorMode,
    profile: Option<u16>,
}

impl<C: Channel> Session<C> {
    fn open(channel: C, i: &HidInterface) -> Self {
        Self {
            channel,
            interface: i.clone(),
            id: None,
            layout: None,
        }
    }
    fn snapshot(&mut self, original: &Target, detail: bool) -> Result<Snapshot, String> {
        let power_only = power_only(&self.interface);
        if !power_only {
            self.identify();
        }
        let identity = self.id;
        let battery = self.battery();
        let battery_at = battery.as_ref().map(|_| Instant::now());
        let config = (detail && !power_only)
            .then(|| self.config().ok())
            .flatten();
        if battery.is_none() && config.is_none() {
            return Err("设备暂未响应，请唤醒或检查连接后重试".into());
        }
        if !detail && identity.is_some() {
            self.identify();
            if self.id != identity {
                return Err("设备身份已变化，请刷新后重试".into());
            }
        }
        let mut target = original.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        let target = self.target(&target);
        let (dpi, polling_rate, sensor_mode) = config
            .map(|config| (config.dpi, config.rate, config.sensor_mode))
            .unwrap_or_default();
        if battery.is_none()
            && dpi.current.is_none()
            && polling_rate.current.is_none()
            && sensor_mode.current.is_none()
        {
            return Err("设备暂未响应，请唤醒或检查连接后重试".into());
        }
        Ok(Snapshot {
            target,
            battery,
            battery_at,
            battery_unavailable: false,
            dpi,
            polling_rate,
            sensor_mode,
            connected: true,
        })
    }
    fn query(
        &mut self,
        command: u8,
        address: u16,
        data: &[u8],
        len: usize,
    ) -> Result<Vec<u8>, String> {
        if len > 10 || data.len() > 10 {
            return Err("请求数据格式超出设备限制".into());
        }
        let started = Instant::now();
        let p = packet(command, address, data, len);
        let r = self.channel.exchange(&p, &mut |r| {
            if !valid_frame(r, command) || r[5] > 10 {
                return false;
            }
            match command {
                // A checksum-valid zero-body query echo is not a battery measurement.
                4 => r[5] >= 1 && r[6] <= 100,
                0x10 => r[5] >= 2 && r[6..8] != [0, 0] && r[6..8] != [255, 255],
                0x0e => r[5] >= 1 && r[6] < 4,
                8 => r != p && r[3..5] == address.to_be_bytes() && usize::from(r[5]) == len,
                // Write echoes cannot prove success; write_verified also reads back the data.
                7 => r[3..5] == address.to_be_bytes() && usize::from(r[5]) == len,
                _ => false,
            }
        });
        trace::record(
            &self.interface,
            BackendId::CompX,
            "query",
            address,
            command,
            17,
            r.as_ref().map_or(0, Vec::len),
            started,
            if r.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        self.channel.settle();
        r.ok_or_else(|| "设备暂未响应，请唤醒或检查连接后重试".into())
    }
    fn read(&mut self, address: u16, len: usize) -> Result<Vec<u8>, String> {
        if len == 0 {
            return Err("请求数据格式超出设备限制".into());
        }
        self.query(8, address, &[], len)
            .map(|r| r[6..6 + len].to_vec())
    }
    fn identify(&mut self) {
        self.id = self
            .query(0x10, 0, &[], 0)
            .ok()
            .filter(|r| (2..=10).contains(&r[5]))
            .map(|r| [r[6], r[7]])
            .filter(|id| *id != [0, 0] && *id != [255, 255]);
        self.layout = Layout::for_identity(&self.interface, self.id);
    }
    fn target(&self, original: &Target) -> Target {
        let mut target = original.clone();
        if let Some(id) = self.id {
            target.key = identity_key(&self.interface, id);
            target.verified_identity = true;
            let name = match id {
                [1, 3] => Some("ATK A9 Ultimate"),
                [1, 8] => Some("ATK F1 Ultimate 2.0"),
                [1, 12] => Some("ATK F1 ULTRA MAX 2.0"),
                [1, 31 | 52] => Some("ATK A9 Mini +"),
                // 仅识别型号名称，传感器 DPI 编码待硬件抓包确认，暂不开放 DPI 读写。
                [1, 62] => Some("ATK F1 V3 Ultimate+"),
                [2, 7 | 8 | 125] => Some("VXE R1 Pro"),
                [2, 11 | 12 | 127] => Some("VXE R1"),
                [2, 27 | 28 | 126] => Some("VXE R1 Pro Max"),
                [2, 31 | 32] => Some("VXE R1 SE+"),
                [2, 36] => Some("ATK F1 Pro"),
                [2, 37] => Some("ATK F1 Pro Max"),
                [2, 38] => Some("ATK X1 Pro"),
                [2, 39] => Some("ATK X1 Pro Max"),
                [2, 40] => Some("ATK Z1 Pro"),
                [2, 41] => Some("ATK Z1 Pro Max"),
                [2, 42] => Some("ATK F1 Ultimate"),
                [2, 43] => Some("ATK X1 Ultra"),
                [2, 45] => Some("ATK F1 Ultra"),
                [2, 46] => Some("ATK X1 Ultimate"),
                [2, 47] => Some("ATK MAD R MAJOR"),
                [2, 49] => Some("ATK MAD R"),
                [2, 50] => Some("ATK F1 Extreme"),
                [2, 53] => Some("ATK Z1 Ultra"),
                [2, 54] => Some("ATK MAD R+"),
                [2, 55] => Some("ATK MAD R MAJOR+"),
                [2, 64] => Some("ATK U2 Mini"),
                [2, 65] => Some("ATK U2 Ultimate"),
                [2, 66] => Some("ATK U2 Ultra"),
                [2, 83] => Some("ATK A9 Plus Nearlink"),
                [2, 85] => Some("ATK A9 Pro Max"),
                [2, 87] => Some("ATK A9 Ultra"),
                [2, 100] => Some("ATK U2 Pro Max"),
                [2, 114] => Some("VXE R1 Ultra"),
                [2, 133] => Some("ATK MAD R Ultra"),
                _ => None,
            };
            if let Some(name) = name {
                target.name = name.into();
            }
        }
        if let Some(name) = known_name(&self.interface) {
            target.name = name.into();
        }
        target
    }
    fn profile(&mut self) -> Option<u16> {
        self.query(0x0e, 0, &[], 0)
            .ok()
            .filter(|r| (1..=10).contains(&r[5]) && r[6] < 4)
            .map(|r| u16::from(r[6]))
    }
    fn live_r1(&self) -> bool {
        self.layout.is_some_and(|l| l.r1)
            && (self.interface.product_id == 0x1085
                || self.interface.vendor_id == 0x3554 && self.interface.product_id == 0xf58e)
    }
    fn group_write(&self) -> bool {
        self.interface.vendor_id == 0x3554
            && self.interface.product_id == 0xf58a
            && self.id == Some([2, 27])
    }
    fn write_supported(&self) -> bool {
        !power_only(&self.interface)
            && !control_output(&self.interface)
            && self.id.is_some()
            && self.layout.is_some_and(|l| {
                !l.r1
                    || self.group_write()
                    || self.interface.vendor_id == 0x3554
                        && matches!(
                            (self.interface.product_id, self.id),
                            (0xf58c, Some([2, 27])) | (0xf58f, Some([2, 32]))
                        )
            })
    }
    fn config(&mut self) -> Result<Config, String> {
        let layout = self
            .layout
            .ok_or("尚未识别到设备传感器规格，请刷新后重试")?;
        let profile = self.profile();
        let system = self.read(0, 6)?;
        let mut rate = self.read_rate(&system, profile);
        let mut dpi = self
            .read_stages(layout, profile, &system)
            .unwrap_or_default();
        let mut sensor_mode = self.read_sensor_mode(profile);
        if self.profile() != profile {
            rate.writable = false;
            dpi.disable_writes();
            sensor_mode.writable = false;
        }
        Ok(Config {
            dpi,
            rate,
            sensor_mode,
            profile,
        })
    }
    fn read_sensor_mode(&mut self, profile: Option<u16>) -> SensorMode {
        if self.live_r1() {
            return SensorMode::default();
        }
        let Ok(raw) = self.read(SENSOR_MODE_ADDR, SENSOR_MODE_LEN) else {
            return SensorMode::default();
        };
        let Some(current) = decode_sensor_mode(&raw) else {
            return SensorMode::default();
        };
        let profile_stable = profile.is_some() && self.profile() == profile;
        let writable = self.write_supported() && profile_stable;
        let values = if writable {
            vec![
                SensorSamplingMode::Basic,
                SensorSamplingMode::Competitive,
                SensorSamplingMode::CompetitiveMax,
            ]
        } else {
            Vec::new()
        };
        SensorMode {
            current: Some(current),
            values,
            writable,
        }
    }
    fn read_stages(
        &mut self,
        layout: Layout,
        profile: Option<u16>,
        system: &[u8],
    ) -> Result<Dpi, String> {
        let count = scalar(&system[2..4])
            .filter(|n| (1..=layout.stages).contains(n))
            .ok_or("读取到的 DPI 档位数量异常，请刷新后重试")?;
        let active = scalar(&system[4..6])
            .filter(|n| *n < count)
            .ok_or("未读取到当前 DPI 档位，请刷新后重试")?;
        let mut dpi = Dpi {
            values: layout.options(),
            active_stage: Some(active),
            profile,
            ..Default::default()
        };
        for index in 0..count {
            let bytes = self.read(layout.address(index), layout.record_len())?;
            let (x, y) = layout
                .decode(&bytes)
                .ok_or("读取到的 DPI 档位数据异常，请刷新后重试")?;
            dpi.stages.push(DpiStage { index, value: x });
            dpi.stage_y.insert(index, y);
            if index == active {
                dpi.current = Some(x);
                dpi.current_y = Some(y);
            }
        }
        // A bank change during the scan invalidates the list rather than mixing two profiles.
        if self.read(0, 6)?[2..6] != system[2..6] || self.profile() != profile {
            return Err("设备档位或配置已变化，请刷新后重试".into());
        }
        let writable = self.write_supported() && profile.is_some();
        dpi.writable = writable && dpi.current == dpi.current_y;
        dpi.write_effect = writable.then_some(crate::device::DpiWriteEffect::Stored);
        dpi.stage_writable = writable;
        dpi.stage_editable = writable;
        Ok(dpi)
    }
    fn read_rate(&mut self, system: &[u8], profile: Option<u16>) -> PollingRate {
        let current = if self.live_r1() {
            self.read(0x70, 4)
                .ok()
                .filter(|r| r[0] == 0x0b && r[2] == 0 && r[1].wrapping_add(r[3]) == 0x55)
                .and_then(|r| match r[1] {
                    3 => Some(250),
                    2 => Some(500),
                    1 => Some(1000),
                    _ => None,
                })
        } else {
            scalar(&system[..2])
                .and_then(|raw| RATES.iter().find(|(v, _)| *v == raw).map(|(_, hz)| *hz))
        };
        // Higher rates require evidence about the actual transport, not just the mouse sensor.
        let ceiling = match (self.interface.vendor_id, self.interface.product_id) {
            (0x3554, 0xfb56 | 0xfb57) | (0x373b, 0x11b6 | 0x11d9) => 8000,
            _ => 1000,
        };
        let profile_stable = profile.is_some() && self.profile() == profile;
        PollingRate {
            current,
            values: if current.is_some() && !self.live_r1() {
                RATES
                    .iter()
                    .filter_map(|(_, hz)| (*hz <= ceiling).then_some(*hz))
                    .collect()
            } else {
                Vec::new()
            },
            writable: self.write_supported()
                && profile_stable
                && current.is_some()
                && !self.live_r1(),
            ..Default::default()
        }
    }
    fn battery(&mut self) -> Option<Battery> {
        let r = self.query(4, 0, &[], 0).ok()?;
        if !(1..=10).contains(&r[5]) || r[6] > 100 {
            return None;
        }
        let mv = (r[5] >= 4)
            .then(|| u16::from_be_bytes([r[8], r[9]]))
            .filter(|v| *v > 0);
        let charging = (!power_only(&self.interface) && r[5] >= 2)
            .then(|| match r[7] {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            })
            .flatten();
        Some(Battery {
            estimated_percent: None,
            percent: Some(r[6]),
            charging,
            voltage_mv: mv,
            approximate: false,
            level: None,
        })
    }
}

impl DeviceBackend for CompX {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(interfaces
            .iter()
            .filter(|i| control(i) && (!power_only(i) || power_only_proven(api, i)))
            .map(candidate)
            .collect())
    }
    fn read(&self, api: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        if !control(target.hid()?) {
            return Err("暂未找到可用的设备设置通道".into());
        }
        if power_only(target.hid()?) && !power_only_proven(api, target.hid()?) {
            return Err("暂未识别到设备电量上报格式".into());
        }
        let lock = channel_lock(&target.hid()?.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session::open(DeviceChannel::open(target.hid()?)?, target.hid()?);
        let mut snapshot = s.snapshot(target, detail)?;
        if let Some(key) = s.id.and_then(|id| pair_key(&s.interface, id)) {
            if crate::hid::enumerate_all_report(api)
                .is_ok_and(|found| unambiguous(&s.interface, &found.interfaces))
            {
                snapshot.target.key = key;
            }
        }
        Ok(snapshot)
    }
}

fn with_session(
    target: &Target,
    f: impl FnOnce(&mut Session<DeviceChannel>) -> Result<(), String>,
) -> Result<(), String> {
    if !control(target.hid()?) {
        return Err("暂未找到可用的设备设置通道".into());
    }
    let lock = channel_lock(&target.hid()?.path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut Session::open(
        DeviceChannel::open(target.hid()?)?,
        target.hid()?,
    ))
}
