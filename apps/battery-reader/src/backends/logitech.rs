//! HID++ 1.0 / 2.0：功能与寄存器按协议查询，缺失时不猜测写入方式。
//! 协议参考：Solaar 的 HID++ 功能说明与 Logitech 公开协议。
use super::*;
use crate::hid::HidDevice;

pub struct Logitech;
const BATTERY_STATUS: u16 = 0x1000;
const UNIFIED_BATTERY: u16 = 0x1004;
const BATTERY_VOLTAGE: u16 = 0x1001;
const ADC_MEASUREMENT: u16 = 0x1f20;
const REQUEST_TIMEOUT_MS: u32 = 600;
const PING_TIMEOUT_MS: u32 = 1500;

trait Channel {
    fn output_len(&self) -> u16;
    fn transact(
        &mut self,
        packet: &[u8],
        timeout: u32,
        matcher: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

impl Channel for HidDevice {
    fn output_len(&self) -> u16 {
        HidDevice::output_len(self)
    }
    fn transact(
        &mut self,
        packet: &[u8],
        timeout: u32,
        matcher: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        HidDevice::transact(self, packet, timeout, |reply| matcher(reply))
    }
}

struct Session<C = HidDevice> {
    device: C,
    address: u8,
    software: u8,
    legacy: bool,
    last_protocol_error: Option<(u8, u8)>,
    interface: HidInterface,
    features: std::collections::BTreeMap<u8, u16>,
}

impl Session<HidDevice> {
    fn open(target: &Target) -> Result<Self, String> {
        Self::from_channel(HidDevice::open(&target.interface)?, target)
    }
}

impl<C: Channel> Session<C> {
    fn from_channel(device: C, target: &Target) -> Result<Self, String> {
        let mut session = Self {
            device,
            address: target.address,
            software: 0,
            legacy: false,
            last_protocol_error: None,
            interface: target.interface.clone(),
            features: Default::default(),
        };
        match session.request(0, 1, &[0, 0, 0x5a]) {
            Ok(ping) if ping.len() >= 3 && ping[0] >= 2 && ping[2] == 0x5a => (),
            Err(_) if session.last_protocol_error == Some((0x8f, 1)) => session.legacy = true,
            _ => return Err("暂未确认该设备支持高级设置读取".into()),
        }
        Ok(session)
    }

    fn request(&mut self, feature: u8, function: u8, parameters: &[u8]) -> Result<Vec<u8>, String> {
        static NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        self.software = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 15 + 1;
        let fn_sw = (function << 4) | self.software;
        let total = if self.device.output_len() >= 20 {
            20
        } else {
            7
        };
        let mut frame = vec![0u8; total];
        if parameters.len() > total - 4 || function > 15 {
            return Err("请求参数超出设备限制".into());
        }
        frame[..4].copy_from_slice(&[
            if total == 20 { 0x11 } else { 0x10 },
            self.address,
            feature,
            fn_sw,
        ]);
        frame[4..4 + parameters.len()].copy_from_slice(parameters);
        let address = self.address;
        self.last_protocol_error = None;
        let timeout = if feature == 0 && function == 1 {
            PING_TIMEOUT_MS
        } else {
            REQUEST_TIMEOUT_MS
        };
        let reply = self.device.transact(&frame, timeout, &mut |reply| {
            reply_matches(reply, address, feature, fn_sw)
        });
        let Some(reply) = reply else {
            return Err("设备暂未响应，请唤醒设备或检查连接后重试".into());
        };
        let Some(payload) = hidpp_payload(&reply) else {
            return Err("设备返回的数据长度异常，请刷新重试".into());
        };
        if reply[2] == 0xff || reply[2] == 0x8f {
            self.last_protocol_error = Some((reply[2], reply.get(5).copied().unwrap_or(0)));
            return Err(crate::trf!(
                "设备未接受该项查询（错误码 {code:02x}）",
                code = reply.get(5).copied().unwrap_or(0)
            ));
        }
        Ok(payload.to_vec())
    }

    fn feature(&mut self, id: u16) -> Result<Option<u8>, String> {
        if let Some((&index, _)) = self.features.iter().find(|(_, feature)| **feature == id) {
            return Ok(Some(index));
        }
        let bytes = id.to_be_bytes();
        let reply = self.request(0, 0, &bytes)?;
        let index = reply.first().copied().filter(|index| *index != 0);
        if let Some(index) = index {
            self.features.insert(index, id);
        }
        Ok(index)
    }

    fn identity_key(&mut self) -> Result<Option<String>, String> {
        if self.legacy {
            return Ok(None);
        }
        let Some(index) = self.feature(0x0003)? else {
            return Ok(None);
        };
        let payload = self.request(index, 0, &[])?;
        let Some(unit) = payload
            .get(1..5)
            .filter(|unit| unit.iter().any(|byte| *byte != 0))
        else {
            return Ok(None);
        };
        let unit = unit
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(Some(crate::device::stable_key(&format!(
            "logitech-unit:{unit}"
        ))))
    }

    fn battery(&mut self) -> Result<Option<Battery>, String> {
        if self.legacy {
            for register in [0x0d, 0x07] {
                if let Ok(payload) = self.read_register(self.address, u16::from(register), &[]) {
                    if let Some(battery) = decode_legacy_battery(register, &payload) {
                        return Ok(Some(battery));
                    }
                }
            }
            return Ok(None);
        }
        let mut partial: Option<Battery> = None;
        for (id, function) in [
            (UNIFIED_BATTERY, 1),
            (BATTERY_STATUS, 0),
            (BATTERY_VOLTAGE, 0),
            (ADC_MEASUREMENT, 0),
        ] {
            if let Ok(Some(index)) = self.feature(id) {
                if let Ok(payload) = self.request(index, function, &[]) {
                    if let Some(battery) = decode_battery(id, &payload) {
                        if battery.percent.is_some() {
                            return Ok(Some(battery));
                        }
                        if let Some(known) = &mut partial {
                            known.charging = known.charging.or(battery.charging);
                            known.voltage_mv = known.voltage_mv.or(battery.voltage_mv);
                            known.level = known.level.or(battery.level);
                            known.estimated_percent =
                                known.estimated_percent.or(battery.estimated_percent);
                        } else {
                            partial = Some(battery);
                        }
                    }
                }
            }
        }
        Ok(partial)
    }

    fn identify(&mut self, target: &mut Target) {
        if self.legacy {
            self.identify_legacy(target, true);
            return;
        }
        let Ok(Some(index)) = self.feature(0x0005) else {
            return;
        };
        if let Ok(kind) = self.request(index, 2, &[]) {
            target.family = match kind.first() {
                Some(0 | 2) => DeviceFamily::Keyboard,
                Some(3..=5) => DeviceFamily::Mouse,
                _ => target.family,
            };
        }
        let Ok(length) = self.request(index, 0, &[]) else {
            return;
        };
        let Some(length) = length
            .first()
            .copied()
            .filter(|length| *length > 0 && *length <= 128)
        else {
            return;
        };
        let mut name = Vec::new();
        while name.len() < length as usize {
            let Ok(part) = self.request(index, 1, &[name.len() as u8]) else {
                return;
            };
            if part.is_empty() {
                return;
            }
            name.extend_from_slice(&part[..part.len().min(length as usize - name.len())]);
        }
        if let Ok(name) = String::from_utf8(name) {
            let name = name.trim_matches(char::from(0)).trim();
            if !name.is_empty() && !name.chars().any(char::is_control) {
                target.name = name.to_string();
            }
        }
    }

    fn read_register(
        &mut self,
        address: u8,
        register: u16,
        parameters: &[u8],
    ) -> Result<Vec<u8>, String> {
        if parameters.len() > 3 {
            return Err("请求参数超出设备限制".into());
        }
        let sub_id = if register & 0x200 != 0 { 0x83 } else { 0x81 };
        let low_register = register as u8;
        let mut request = [0x10, address, sub_id, low_register, 0, 0, 0];
        request[4..4 + parameters.len()].copy_from_slice(parameters);
        let echo = if sub_id == 0x83 {
            parameters.first().copied()
        } else {
            None
        };
        let reply = self
            .device
            .transact(&request, REQUEST_TIMEOUT_MS, &mut |reply| {
                register_reply_matches(reply, address, sub_id, low_register, echo)
            });
        match reply {
            Some(reply) if hidpp_payload(&reply).is_none() => {
                Err("设备返回的数据长度异常，请刷新重试".into())
            }
            Some(reply) if reply[2] == sub_id => Ok(hidpp_payload(&reply).unwrap().to_vec()),
            Some(reply) => Err(crate::trf!(
                "设备未接受该项查询（错误码 {code:02x}）",
                code = reply[5]
            )),
            None => Err("设备暂未响应，请唤醒设备或检查连接后重试".into()),
        }
    }

    fn read_legacy_identity(&mut self) -> (Option<String>, Option<DeviceFamily>) {
        if !(1..=6).contains(&self.address)
            || !(0xc500..=0xc5ff).contains(&self.interface.product_id)
        {
            return (None, None);
        }
        let slot = self.address - 1;
        let pairing = self.read_register(0xff, 0x2b5, &[0x20 + slot]).ok();
        let family = pairing
            .as_ref()
            .and_then(|reply| reply.get(7))
            .and_then(|kind| match kind & 0x0f {
                1 | 3 => Some(DeviceFamily::Keyboard),
                2 | 8 | 9 => Some(DeviceFamily::Mouse),
                0x0b | 0x0c => Some(DeviceFamily::Gamepad),
                _ => None,
            });
        let extended = self.read_register(0xff, 0x2b5, &[0x30 + slot]).ok();
        let key = pairing
            .as_ref()
            .zip(extended.as_ref())
            .and_then(|(pairing, extended)| legacy_identity_key(pairing, extended));
        (key, family)
    }

    fn identify_legacy(&mut self, target: &mut Target, query_name: bool) {
        let (key, family) = self.read_legacy_identity();
        if let Some(family) = family {
            target.family = family;
        }
        if let Some(key) = key {
            target.key = key;
            target.verified_identity = true;
        }
        if !query_name
            || !(1..=6).contains(&self.address)
            || !(0xc500..=0xc5ff).contains(&self.interface.product_id)
        {
            return;
        }
        let slot = self.address - 1;
        if let Ok(reply) = self.read_register(0xff, 0x2b5, &[0x40 + slot]) {
            if let Some(name) = decode_receiver_name(&reply) {
                target.name = name;
            }
        }
    }

    fn read_snapshot(&mut self, target: &Target) -> Result<Snapshot, String> {
        let mut target = target.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        if self.legacy {
            let query_name = target.family == DeviceFamily::Unknown;
            self.identify_legacy(&mut target, query_name);
        } else if let Ok(Some(key)) = self.identity_key() {
            target.key = key;
            target.verified_identity = true;
        }
        let battery = self.battery()?;
        let battery_at = battery.as_ref().map(|_| std::time::Instant::now());
        if !self.legacy && target.family == DeviceFamily::Unknown {
            self.identify(&mut target);
        }
        if target.verified_identity {
            let current = if self.legacy {
                self.read_legacy_identity().0
            } else {
                self.identity_key()?
            };
            if current.as_ref() != Some(&target.key) {
                return Err("设备标识已变化，请刷新后再试".into());
            }
        }
        Ok(Snapshot {
            target,
            battery,
            battery_unavailable: false,
            battery_at,
            connected: true,
        })
    }
}

fn reply_matches(reply: &[u8], address: u8, feature: u8, function: u8) -> bool {
    if reply.len() < 7 || !matches!(reply[0], 0x10 | 0x11) || reply[1] != address {
        return false;
    }
    (reply[2] == feature && reply[3] == function)
        || (matches!(reply[2], 0xff | 0x8f) && reply[3] == feature && reply[4] == function)
}

fn hidpp_payload(report: &[u8]) -> Option<&[u8]> {
    let length = match report.first()? {
        0x10 => 7,
        0x11 => 20,
        _ => return None,
    };
    report.get(4..length)
}

fn register_reply_matches(
    reply: &[u8],
    address: u8,
    sub_id: u8,
    register: u8,
    echo: Option<u8>,
) -> bool {
    reply.len() >= 7
        && matches!(reply[0], 0x10 | 0x11)
        && reply[1] == address
        && ((reply[2] == sub_id
            && reply[3] == register
            && echo.is_none_or(|echo| reply[4] == echo))
            || (reply[2] == 0x8f && reply[3] == sub_id && reply[4] == register))
}

fn legacy_identity_key(pairing: &[u8], extended: &[u8]) -> Option<String> {
    let product = pairing.get(3..5)?.try_into().ok().map(u16::from_be_bytes)?;
    let serial = extended.get(1..5)?;
    if product == 0
        || product == 0xffff
        || serial.iter().all(|byte| *byte == 0)
        || serial.iter().all(|byte| *byte == 0xff)
    {
        return None;
    }
    let serial = serial
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Some(crate::device::stable_key(&format!(
        "logitech-legacy:{product:04x}:{serial}"
    )))
}

fn decode_receiver_name(data: &[u8]) -> Option<String> {
    let length = usize::from(*data.get(1)?);
    if length == 0 || length > 128 {
        return None;
    }
    let name = std::str::from_utf8(data.get(2..2 + length)?).ok()?.trim();
    (!name.is_empty() && !name.chars().any(char::is_control)).then(|| name.to_string())
}

/// HID++ 0x1001 voltage curve from Solaar / BatteryHub; always an estimate.
fn voltage_estimate(mv: u16) -> Option<u8> {
    if !(3000..=4500).contains(&mv) {
        return None;
    }
    const CURVE: [(u16, u16); 13] = [
        (3500, 0),
        (3579, 2),
        (3646, 5),
        (3671, 10),
        (3717, 20),
        (3751, 30),
        (3778, 40),
        (3811, 50),
        (3859, 60),
        (3922, 70),
        (3989, 80),
        (4067, 90),
        (4186, 100),
    ];
    if mv <= CURVE[0].0 {
        return Some(0);
    }
    for pair in CURVE.windows(2) {
        let [(low, percent), (high, next)] = [pair[0], pair[1]];
        if mv <= high {
            return Some(
                (percent + ((next - percent) * (mv - low) + (high - low) / 2) / (high - low)) as u8,
            );
        }
    }
    Some(100)
}

fn decode_battery(feature: u16, data: &[u8]) -> Option<Battery> {
    if data.len() < 3 {
        return None;
    }
    let status = data[2];
    let charging = match status {
        0 => Some(false),
        1 | 2 | 4 => Some(true),
        3 => Some(false),
        _ => None,
    };
    match feature {
        BATTERY_STATUS | UNIFIED_BATTERY => {
            if data[0] > 100 || matches!(status, 5 | 6) {
                return None;
            }
            // HID++ 的 0 通常表示无法给出精确百分比，不能当作电池已耗尽。
            let percent = (data[0] > 0).then_some(data[0]);
            let level = (if feature == UNIFIED_BATTERY {
                match data[1] {
                    1 => Some(BatteryLevel::Critical),
                    2 => Some(BatteryLevel::Low),
                    4 => Some(BatteryLevel::Good),
                    8 => Some(BatteryLevel::Full),
                    _ => None,
                }
            } else {
                None
            })
            .or_else(|| (status == 3).then_some(BatteryLevel::Full));
            Some(Battery {
                percent,
                estimated_percent: if percent.is_none() {
                    level.map(level_estimate)
                } else {
                    None
                },
                charging,
                voltage_mv: None,
                approximate: percent.is_none(),
                level,
            })
        }
        BATTERY_VOLTAGE => {
            let voltage = u16::from_be_bytes([data[0], data[1]]);
            let estimate = voltage_estimate(voltage)?;
            let charging = data[2] & 0x80 != 0;
            Some(Battery {
                percent: None,
                // Charging raises cell voltage; do not present it as remaining capacity.
                estimated_percent: (!charging).then_some(estimate),
                voltage_mv: Some(voltage),
                charging: Some(charging),
                approximate: true,
                level: (data[2] & 0x20 != 0).then_some(BatteryLevel::Critical),
            })
        }
        ADC_MEASUREMENT => {
            // 罗技 G533 / G535 / G733 / G935 / PRO X 等耳机通过 0x1F20 上报电池毫伏：
            // flags bit0=耳机在线（0 表示关机/未连接），bit1=充电中。
            if data[2] & 0x01 == 0 {
                return None;
            }
            let voltage = u16::from_be_bytes([data[0], data[1]]);
            let estimate = voltage_estimate(voltage)?;
            let charging = data[2] & 0x02 != 0;
            Some(Battery {
                percent: None,
                estimated_percent: (!charging).then_some(estimate),
                voltage_mv: Some(voltage),
                charging: Some(charging),
                approximate: true,
                level: None,
            })
        }
        _ => None,
    }
}

fn decode_legacy_battery(register: u8, data: &[u8]) -> Option<Battery> {
    if data.len() < 3 {
        return None;
    }
    match register {
        0x0d if data[0] <= 100 => Some(Battery::reading(
            Some(data[0]),
            match data[2] & 0xf0 {
                0x50 => Some(true),
                0x30 | 0x90 => Some(false),
                _ => None,
            },
        )),
        0x07 => Some(Battery {
            percent: None,
            estimated_percent: match data[0] {
                1 => Some(5),
                3 => Some(20),
                5 => Some(50),
                7 => Some(90),
                _ => None,
            },
            voltage_mv: None,
            approximate: true,
            level: match data[0] {
                1 => Some(BatteryLevel::Critical),
                3 => Some(BatteryLevel::Low),
                5 => Some(BatteryLevel::Good),
                7 => Some(BatteryLevel::Full),
                _ => None,
            },
            charging: if data[1] & 0x21 == 0x21 {
                Some(true)
            } else if data[1] == 0 || data[1] & 0x22 == 0x22 {
                Some(false)
            } else {
                None
            },
        }),
        _ => None,
    }
}

// Representative values used by Solaar for HID++ qualitative levels.
fn level_estimate(level: BatteryLevel) -> u8 {
    match level {
        BatteryLevel::Critical => 5,
        BatteryLevel::Low => 20,
        BatteryLevel::Medium | BatteryLevel::Good => 50,
        BatteryLevel::Full => 90,
    }
}

impl DeviceBackend for Logitech {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets = Vec::new();
        for interface in preferred_interfaces(interfaces) {
            if interface.vendor_id != 0x046d
                || !(interface.usage_page >= 0xff00
                    || (interface.product_id == 0x0ac4
                        && interface.usage_page == 0x000c
                        && interface.usage == 0x0001
                        && interface.output_len >= 20
                        && interface.input_len >= 20))
                || interface.output_len < 7
                || interface.input_len < 7
            {
                continue;
            }
            let addresses: &[u8] = if (0xc500..=0xc5ff).contains(&interface.product_id) {
                &[1, 2, 3, 4, 5, 6]
            } else {
                &[0xff]
            };
            for address in addresses {
                targets.push(Target::new(BackendId::Logitech, interface, *address));
            }
        }
        Ok(targets)
    }

    fn read(&self, _: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let lock = super::channel::lock(&collection_group(&target.interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut session = Session::open(target)?;
        session.read_snapshot(target)
    }
}

fn collection_group(interface: &HidInterface) -> String {
    let path = interface.path.to_ascii_lowercase();
    let mut parts: Vec<String> = path.split('#').map(str::to_string).collect();
    if parts.len() < 4 {
        return path;
    }
    parts[1] = parts[1]
        .split('&')
        .filter(|part| !part.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    if let Some((instance, suffix)) = parts[2].rsplit_once('&') {
        if suffix.len() == 4 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            parts[2] = instance.to_string();
        }
    }
    parts.join("#")
}

fn preferred_interfaces(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    let mut groups = std::collections::BTreeMap::new();
    for interface in interfaces.iter().filter(|interface| {
        interface.vendor_id == 0x046d
            && (interface.usage_page >= 0xff00
                || (interface.product_id == 0x0ac4
                    && interface.usage_page == 0x000c
                    && interface.usage == 0x0001
                    && interface.input_len >= 20
                    && interface.output_len >= 20))
            && interface.input_len >= 7
            && interface.output_len >= 7
            && !super::logitech_headset::management(interface)
    }) {
        let rank = |interface: &HidInterface| {
            (
                interface.input_len >= 20 && interface.output_len >= 20,
                interface.usage_page == 0xff00 && interface.usage == 2,
            )
        };
        let best = groups
            .entry(collection_group(interface))
            .or_insert(interface);
        if rank(interface) > rank(best) {
            *best = interface;
        }
    }
    groups.into_values().collect()
}
