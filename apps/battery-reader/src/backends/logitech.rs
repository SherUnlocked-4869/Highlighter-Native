//! HID++ 1.0 / 2.0：功能与寄存器按协议查询，缺失时不猜测写入方式。
//! 协议参考：Solaar 的 HID++ 功能说明与 Logitech 公开协议。
use super::*;
use crate::hid::HidDevice;

pub struct Logitech;
const BATTERY_STATUS: u16 = 0x1000;
const UNIFIED_BATTERY: u16 = 0x1004;
const BATTERY_VOLTAGE: u16 = 0x1001;
const ADC_MEASUREMENT: u16 = 0x1f20;
const ADJUSTABLE_DPI: u16 = 0x2201;
const EXTENDED_DPI: u16 = 0x2202;
const ONBOARD_PROFILES: u16 = 0x8100;
const REPORT_RATE: u16 = 0x8060;
const EXTENDED_REPORT_RATE: u16 = 0x8061;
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

struct RateInfo {
    rate: crate::device::PollingRate,
    feature: u8,
    connection: Option<u8>,
    raw: u8,
    choices: Vec<(u8, u16)>,
    mode_feature: Option<u8>,
}

impl Session<HidDevice> {
    fn open(target: &Target) -> Result<Self, String> {
        Self::from_channel(HidDevice::open(target.hid()?)?, target)
    }
}

impl<C: Channel> Session<C> {
    fn rate_connection(&mut self) -> Result<Option<u8>, String> {
        if self.address != 0xff && (0xc500..=0xc5ff).contains(&self.interface.product_id) {
            return Ok(Some(1));
        }
        let Some(feature) = self.feature(0x0003)? else {
            return Ok(None);
        };
        let info = self.request(feature, 0, &[])?;
        if info.len() < 13 {
            return Ok(None);
        }
        let mut offset = 7;
        for flag in [1, 2, 4, 8] {
            if info[6] & flag == 0 {
                continue;
            }
            let Some(bytes) = info.get(offset..offset + 2) else {
                return Ok(None);
            };
            offset += 2;
            if u16::from_be_bytes([bytes[0], bytes[1]]) == self.interface.product_id {
                return Ok(match flag {
                    8 => Some(0),
                    4 => Some(1),
                    _ => None,
                });
            }
        }
        Ok(None)
    }
    fn rate_info(&mut self, target: &Target) -> Result<Option<RateInfo>, String> {
        if self.legacy {
            return Ok(None);
        }
        let extended = self.feature(EXTENDED_REPORT_RATE)?;
        let (feature, connection, choices, raw) = if let Some(feature) = extended {
            let Some(connection) = self.rate_connection()? else {
                return Ok(None);
            };
            let list = self.request(feature, 1, &[connection])?;
            if list.len() < 2 {
                return Err("设备返回的回报率列表无效".into());
            }
            let mask = u16::from_be_bytes([list[0], list[1]]);
            let choices = [125, 250, 500, 1000, 2000, 4000, 8000]
                .into_iter()
                .enumerate()
                .filter_map(|(raw, hz)| (mask & (1 << raw) != 0).then_some((raw as u8, hz)))
                .collect::<Vec<_>>();
            let current = self.request(feature, 2, &[connection])?;
            let raw = *current.first().ok_or("无法读取当前回报率")?;
            (feature, Some(connection), choices, raw)
        } else if let Some(feature) = self.feature(REPORT_RATE)? {
            let list = self.request(feature, 0, &[])?;
            let mask = *list.first().ok_or("设备返回的回报率列表无效")?;
            let choices = (1..=8u8)
                .filter_map(|ms| {
                    (mask & (1 << (ms - 1)) != 0)
                        .then_some((ms, (1000 + u16::from(ms) / 2) / u16::from(ms)))
                })
                .collect::<Vec<_>>();
            let current = self.request(feature, 1, &[])?;
            let raw = current
                .first()
                .copied()
                .filter(|ms| (1..=8).contains(ms))
                .ok_or("无法读取当前回报率")?;
            (feature, None, choices, raw)
        } else {
            return Ok(None);
        };
        let current = if connection.is_some() {
            [125, 250, 500, 1000, 2000, 4000, 8000]
                .get(usize::from(raw))
                .copied()
        } else {
            Some((1000 + u16::from(raw) / 2) / u16::from(raw))
        };
        let (mode_feature, host_control, onboard_mode) = match self.feature(ONBOARD_PROFILES) {
            Ok(Some(feature)) => {
                let mode = self
                    .request(feature, 2, &[])
                    .ok()
                    .and_then(|reply| reply.first().copied());
                (Some(feature), mode == Some(2), mode == Some(1))
            }
            Ok(None) => (None, true, false),
            Err(_) => (None, false, false),
        };
        let identity =
            !((0xc500..=0xc5ff).contains(&target.hid()?.product_id) && !target.verified_identity);
        let rate = crate::device::PollingRate {
            current,
            values: choices.iter().map(|(_, hz)| *hz).collect(),
            writable: identity
                && host_control
                && current.is_some()
                && choices.iter().any(|(v, _)| *v == raw),
            connection: match connection {
                Some(0) => Some(crate::device::PollingRateConnection::Wired),
                Some(1) => Some(crate::device::PollingRateConnection::Wireless),
                _ => None,
            },
            onboard_mode,
        };
        Ok(Some(RateInfo {
            rate,
            feature,
            connection,
            raw,
            choices,
            mode_feature,
        }))
    }

    fn from_channel(device: C, target: &Target) -> Result<Self, String> {
        let mut session = Self {
            device,
            address: target.address,
            software: 0,
            legacy: false,
            last_protocol_error: None,
            interface: target.hid()?.clone(),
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
        let started = std::time::Instant::now();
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
        let logical_feature = if feature == 0 && function == 0 && parameters.len() >= 2 {
            u16::from_be_bytes([parameters[0], parameters[1]])
        } else {
            self.features.get(&feature).copied().unwrap_or(0)
        };
        let timeout = if feature == 0 && function == 1 {
            PING_TIMEOUT_MS
        } else {
            REQUEST_TIMEOUT_MS
        };
        let reply = self.device.transact(&frame, timeout, &mut |reply| {
            reply_matches(reply, address, feature, fn_sw)
        });
        let Some(reply) = reply else {
            trace::record_address(
                &self.interface,
                BackendId::Logitech,
                address,
                "query",
                logical_feature,
                function,
                total,
                0,
                started,
                trace::Outcome::NoReply,
            );
            return Err("设备暂未响应，请唤醒设备或检查连接后重试".into());
        };
        let Some(payload) = hidpp_payload(&reply) else {
            trace::record_address(
                &self.interface,
                BackendId::Logitech,
                address,
                "query",
                logical_feature,
                function,
                total,
                reply.len(),
                started,
                trace::Outcome::InvalidData,
            );
            return Err("设备返回的数据长度异常，请刷新重试".into());
        };
        if reply[2] == 0xff || reply[2] == 0x8f {
            self.last_protocol_error = Some((reply[2], reply.get(5).copied().unwrap_or(0)));
            trace::record_address(
                &self.interface,
                BackendId::Logitech,
                address,
                "query",
                logical_feature,
                function,
                total,
                reply.len(),
                started,
                trace::Outcome::Rejected(u32::from(reply.get(5).copied().unwrap_or(0))),
            );
            return Err(crate::trf!(
                "设备未接受该项查询（错误码 {code:02x}）",
                code = reply.get(5).copied().unwrap_or(0)
            ));
        }
        trace::record_address(
            &self.interface,
            BackendId::Logitech,
            address,
            "query",
            logical_feature,
            function,
            total,
            reply.len(),
            started,
            trace::Outcome::Ok,
        );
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

    fn dpi(&mut self) -> Result<Dpi, String> {
        if self.legacy {
            return Ok(Dpi::default());
        }
        let Some(index) = self.feature(ADJUSTABLE_DPI)? else {
            return self.extended_dpi();
        };
        let sensors = self.request(index, 0, &[])?;
        if sensors.first() != Some(&1) {
            return Ok(Dpi::default());
        }
        let values = self.dpi_list(index)?;
        let payload = self.request(index, 2, &[0])?;
        let current = decode_current_dpi(&payload);
        Ok(Dpi {
            current,
            writable: current.is_some() && !values.is_empty(),
            write_effect: Some(crate::device::DpiWriteEffect::Current),
            values,
            ..Default::default()
        })
    }

    fn extended_dpi(&mut self) -> Result<Dpi, String> {
        let Some(index) = self.feature(EXTENDED_DPI)? else {
            return Ok(Dpi::default());
        };
        let count = self.request(index, 0, &[])?;
        if count.first() != Some(&1) {
            return Ok(Dpi::default());
        }
        let info = self.request(index, 1, &[0])?;
        if info.len() < 3 || info[0] != 0 {
            return Err("设备返回的 DPI 列表无效".into());
        }
        let separate_axes = info[2] & 1 != 0;
        let values = (|| {
            let mut values = self.extended_dpi_list(index, 0)?;
            if separate_axes {
                let y_values = self.extended_dpi_list(index, 1)?;
                values.retain(|value| y_values.binary_search(value).is_ok());
            }
            Ok::<_, String>(values)
        })()
        .unwrap_or_default();
        let payload = self.request(index, 5, &[0])?;
        let (x, y) = decode_extended_dpi(&payload, separate_axes).ok_or("无法读取当前 DPI")?;
        let writable = values.contains(&x) && y.is_none_or(|y| y == x);
        Ok(Dpi {
            current: Some(x),
            current_y: y,
            values,
            write_effect: Some(crate::device::DpiWriteEffect::Current),
            // 当前界面提供单值 DPI；不同轴值保持只读，防止无意覆盖 Y 轴。
            writable,
            ..Default::default()
        })
    }

    fn extended_dpi_list(&mut self, index: u8, axis: u8) -> Result<Vec<u16>, String> {
        let mut bytes = Vec::new();
        for page in 0..=u8::MAX {
            let payload = self.request(index, 2, &[0, axis, page])?;
            if payload.len() < 5 || payload[..3] != [0, axis, page] {
                return Err("设备返回的 DPI 列表无效".into());
            }
            // 列表按大端 16 位字流分页拆包；13 字节长回报会在页尾把单个 DPI 值拆成高/低半字。
            bytes.extend_from_slice(&payload[3..]);
            match decode_dpi_list(&bytes) {
                Ok(values) => return Ok(values),
                Err(DpiListError::Incomplete) => (),
                Err(error) => return Err(error.message().into()),
            }
        }
        Err(DpiListError::Incomplete.message().into())
    }

    fn onboard_dpi(&mut self) -> Result<Option<Dpi>, String> {
        if self.legacy {
            return Ok(None);
        }
        let Some(feature) = self.feature(ONBOARD_PROFILES)? else {
            return Ok(None);
        };
        let mode = self.request(feature, 2, &[])?;
        match mode.first() {
            Some(2) => return Ok(None),
            Some(1) => (),
            _ => return Err("板载 DPI 配置无效".into()),
        }
        let descriptor = self.request(feature, 0, &[])?;
        if descriptor.len() < 10
            || descriptor[0] != 1
            || !(1..=5).contains(&descriptor[1])
            || !(1..=16).contains(&descriptor[3])
            || descriptor[4] > 16
        {
            return Err("此板载配置格式尚未适配".into());
        }
        // 已知 1–5 格式的 DPI 区域固定位于 [3..13]，CRC-16 位于扇区末尾两字节；
        // 不同代际鼠标扇区大小可为 256（如 G402/G305）或 512（如 G Pro Wireless/G903/GPX）。
        let size = usize::from(u16::from_be_bytes([descriptor[7], descriptor[8]]));
        if !(256..=2048).contains(&size) || !size.is_multiple_of(16) {
            return Err("此板载配置格式尚未适配".into());
        }
        let profile = self.onboard_profile(feature)?;
        let slot = profile as u8;
        let count = if profile >> 8 == 1 {
            descriptor[4]
        } else {
            descriptor[3]
        };
        if profile >> 8 > 1 || slot == 0 || slot > count {
            return Err("板载 DPI 配置无效".into());
        }
        let mut bytes = Vec::with_capacity(size);
        for offset in (0..size).step_by(16) {
            let address = (offset as u16).to_be_bytes();
            let sector = profile.to_be_bytes();
            let chunk =
                self.request(feature, 5, &[sector[0], sector[1], address[0], address[1]])?;
            if chunk.len() != 16 {
                return Err("板载 DPI 配置无效".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        if self.onboard_profile(feature)? != profile {
            return Err("板载配置已变化，请刷新后重试".into());
        }
        let active = self
            .request(feature, 11, &[])?
            .first()
            .copied()
            .ok_or("板载 DPI 配置无效")?;
        if self.request(feature, 2, &[])?.first() != Some(&1) {
            return Err("板载配置已变化，请刷新后重试".into());
        }
        let stages = decode_onboard_stages(&bytes, active)?;
        let current = stages
            .iter()
            .find(|stage| stage.index == active)
            .map(|stage| stage.value);
        Ok(Some(Dpi {
            current,
            stages,
            active_stage: Some(active),
            profile: Some(profile),
            stage_writable: current.is_some(),
            ..Default::default()
        }))
    }

    fn onboard_profile(&mut self, feature: u8) -> Result<u16, String> {
        let response = self.request(feature, 4, &[])?;
        let bytes: [u8; 2] = response
            .get(..2)
            .ok_or("板载 DPI 配置无效")?
            .try_into()
            .unwrap();
        Ok(u16::from_be_bytes(bytes))
    }

    fn dpi_with_stages(&mut self) -> Dpi {
        match self.onboard_dpi() {
            Ok(Some(dpi)) => dpi,
            Ok(None) => self.dpi().unwrap_or_default(),
            Err(_) => {
                let mut dpi = self.dpi().unwrap_or_default();
                // 板载模式/配置查询失败不能授权数值写入。
                dpi.writable = false;
                dpi
            }
        }
    }

    fn dpi_list(&mut self, index: u8) -> Result<Vec<u16>, String> {
        let mut bytes = Vec::new();
        for page in 0..=u8::MAX {
            let payload = self.request(index, 1, &[0, 0, page])?;
            if payload.first() != Some(&0) || payload.len() < 3 {
                return Err("设备返回的 DPI 列表无效".into());
            }
            bytes.extend_from_slice(&payload[1..]);
            match decode_dpi_list(&bytes) {
                Ok(values) => return Ok(values),
                Err(DpiListError::Incomplete) => (),
                Err(error) => return Err(error.message().into()),
            }
        }
        Err(DpiListError::Incomplete.message().into())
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
        let started = std::time::Instant::now();
        let reply = self
            .device
            .transact(&request, REQUEST_TIMEOUT_MS, &mut |reply| {
                register_reply_matches(reply, address, sub_id, low_register, echo)
            });
        let outcome = match reply.as_ref() {
            Some(reply) if hidpp_payload(reply).is_none() => trace::Outcome::InvalidData,
            Some(reply) if reply[2] == sub_id => trace::Outcome::Ok,
            Some(reply) => trace::Outcome::Rejected(u32::from(reply[5])),
            None => trace::Outcome::NoReply,
        };
        trace::record_address(
            &self.interface,
            BackendId::Logitech,
            address,
            "read-register",
            register,
            sub_id,
            request.len(),
            reply.as_ref().map_or(0, Vec::len),
            started,
            outcome,
        );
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

    fn read_snapshot(&mut self, target: &Target, detail: bool) -> Result<Snapshot, String> {
        let mut target = target.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        if self.legacy {
            let query_name = detail || target.family == DeviceFamily::Unknown;
            self.identify_legacy(&mut target, query_name);
        } else if let Ok(Some(key)) = self.identity_key() {
            target.key = key;
            target.verified_identity = true;
        }
        let battery = self.battery()?;
        let battery_at = battery.as_ref().map(|_| std::time::Instant::now());
        if !self.legacy && (detail || target.family == DeviceFamily::Unknown) {
            self.identify(&mut target);
        }
        let mut dpi = if detail && target.family == DeviceFamily::Mouse {
            self.dpi_with_stages()
        } else {
            Dpi::default()
        };
        if (0xc500..=0xc5ff).contains(&target.hid()?.product_id) && !target.verified_identity {
            dpi.writable = false;
            dpi.stage_writable = false;
        }
        let polling_rate = if detail && target.family == DeviceFamily::Mouse {
            self.rate_info(&target)
                .ok()
                .flatten()
                .map(|info| info.rate)
                .unwrap_or_default()
        } else {
            Default::default()
        };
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
            polling_rate,
            sensor_mode: Default::default(),
            dpi,
            connected: true,
        })
    }
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |mut crc, byte| {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    })
}

fn decode_onboard_stages(bytes: &[u8], active: u8) -> Result<Vec<crate::device::DpiStage>, String> {
    let len = bytes.len();
    if !(256..=2048).contains(&len)
        || !len.is_multiple_of(16)
        || crc16(&bytes[..len - 2]) != u16::from_be_bytes([bytes[len - 2], bytes[len - 1]])
    {
        return Err("板载 DPI 配置校验失败".into());
    }
    let mut stages = Vec::new();
    for index in 0..5u8 {
        let offset = 3 + usize::from(index) * 2;
        let value = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        if value == 0 || value == u16::MAX {
            continue;
        }
        if value < 50 {
            return Err("板载 DPI 配置无效".into());
        }
        stages.push(crate::device::DpiStage { index, value });
    }
    if !stages.iter().any(|stage| stage.index == active)
        || !stages.iter().any(|stage| stage.index == bytes[1])
    {
        return Err("板载 DPI 配置无效".into());
    }
    Ok(stages)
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

fn decode_current_dpi(data: &[u8]) -> Option<u16> {
    if data.len() < 5 || data[0] != 0 {
        return None;
    }
    let current = u16::from_be_bytes([data[1], data[2]]);
    let fallback = u16::from_be_bytes([data[3], data[4]]);
    Some(if current == 0 { fallback } else { current }).filter(|value| *value > 0)
}

fn decode_extended_dpi(data: &[u8], separate_axes: bool) -> Option<(u16, Option<u16>)> {
    if data.len() < 10 || data[0] != 0 {
        return None;
    }
    let value = |start: usize| {
        let current = u16::from_be_bytes([data[start], data[start + 1]]);
        let fallback = u16::from_be_bytes([data[start + 2], data[start + 3]]);
        if current == 0 {
            fallback
        } else {
            current
        }
    };
    let x = value(1);
    let y = separate_axes.then(|| value(5));
    (x >= 50 && y.is_none_or(|y| y >= 50)).then_some((x, y))
}

fn decode_legacy_battery(register: u8, data: &[u8]) -> Option<Battery> {
    if data.len() < 3 {
        return None;
    }
    match register {
        0x0d if data[0] <= 100 => Some(Battery {
            percent: Some(data[0]),
            estimated_percent: None,
            level: None,
            voltage_mv: None,
            approximate: false,
            charging: match data[2] & 0xf0 {
                0x50 => Some(true),
                0x30 | 0x90 => Some(false),
                _ => None,
            },
        }),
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

#[derive(Debug, PartialEq, Eq)]
enum DpiListError {
    Incomplete,
    Invalid(&'static str),
}

impl DpiListError {
    fn message(&self) -> &'static str {
        match self {
            Self::Incomplete => "DPI 列表不完整",
            Self::Invalid(message) => message,
        }
    }
}

fn decode_dpi_list(data: &[u8]) -> Result<Vec<u16>, DpiListError> {
    let mut words = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|word| u16::from_be_bytes([word[0], word[1]]));
    let mut values: Vec<u16> = Vec::new();
    let mut terminated = false;
    while let Some(word) = words.next() {
        if word == 0 {
            terminated = true;
            break;
        }
        if word & 0xe000 == 0xe000 {
            let step = word & 0x1fff;
            let previous = *values
                .last()
                .ok_or(DpiListError::Invalid("DPI 范围缺少起始值"))?;
            let end = words.next().ok_or(DpiListError::Incomplete)?;
            if step == 0 || end <= previous || (end - previous) % step != 0 {
                return Err(DpiListError::Invalid("DPI 范围无效"));
            }
            if values.len() + usize::from((end - previous) / step) > usize::from(u16::MAX) {
                return Err(DpiListError::Invalid("DPI 范围过长"));
            }
            for value in
                (u32::from(previous) + u32::from(step)..=u32::from(end)).step_by(step as usize)
            {
                values.push(value as u16);
            }
        } else {
            values.push(word);
        }
        if values.len() > usize::from(u16::MAX) {
            return Err(DpiListError::Invalid("DPI 范围过长"));
        }
    }
    if !terminated {
        return Err(DpiListError::Incomplete);
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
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

    fn read(&self, _: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        let lock = super::channel::lock(&collection_group(target.hid()?));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut session = Session::open(target)?;
        session.read_snapshot(target, detail)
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
