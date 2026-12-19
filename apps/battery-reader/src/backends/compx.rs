//! Report 8 / 16-byte CompX configuration channel, independent of the keyboard protocol.
//! Wire format and sensor layouts are documented in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub struct CompX;
const REPORT: u8 = 8;
const TIMEOUT: u32 = 700;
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

// Keep identity and battery queries on the same locked channel.
fn channel_lock(path: &str) -> Arc<Mutex<()>> {
    super::channel::lock(path)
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
}

impl<C: Channel> Session<C> {
    fn open(channel: C, i: &HidInterface) -> Self {
        Self {
            channel,
            interface: i.clone(),
            id: None,
        }
    }
    fn snapshot(&mut self, original: &Target) -> Result<Snapshot, String> {
        let power_only = power_only(&self.interface);
        if !power_only {
            self.identify();
        }
        let identity = self.id;
        let battery = self
            .battery()
            .ok_or("设备暂未响应，请唤醒或检查连接后重试")?;
        let battery_at = Instant::now();
        if identity.is_some() {
            self.identify();
            if self.id != identity {
                return Err("设备身份已变化，请刷新后重试".into());
            }
        }
        let mut target = original.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        let target = self.target(&target);
        Ok(Snapshot::measured(target, battery, battery_at))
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
        let p = packet(command, address, data, len);
        let r = self.channel.exchange(&p, &mut |r| {
            if !valid_frame(r, command) || r[5] > 10 {
                return false;
            }
            match command {
                // A checksum-valid zero-body query echo is not a battery measurement.
                4 => r[5] >= 1 && r[6] <= 100,
                0x10 => r[5] >= 2 && r[6..8] != [0, 0] && r[6..8] != [255, 255],
                _ => false,
            }
        });
        self.channel.settle();
        r.ok_or_else(|| "设备暂未响应，请唤醒或检查连接后重试".into())
    }
    fn identify(&mut self) {
        self.id = self
            .query(0x10, 0, &[], 0)
            .ok()
            .filter(|r| (2..=10).contains(&r[5]))
            .map(|r| [r[6], r[7]])
            .filter(|id| *id != [0, 0] && *id != [255, 255]);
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
    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        if !control(&target.interface) {
            return Err("暂未找到可用的设备设置通道".into());
        }
        if power_only(&target.interface) && !power_only_proven(api, &target.interface) {
            return Err("暂未识别到设备电量上报格式".into());
        }
        let lock = channel_lock(&target.interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session::open(DeviceChannel::open(&target.interface)?, &target.interface);
        let mut snapshot = s.snapshot(target)?;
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
