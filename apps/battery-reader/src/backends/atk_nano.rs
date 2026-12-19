//! ATK / VXE 0xFF05 V2（64 字节）协议后端。
//! 覆盖 373B:1216 / 11DC 无线接收器及 373B:1264 / 124C 有线鼠标，
//! 仅查询电量、电压、充电状态和设备身份。
use super::*;
use crate::{hid::HidDevice, win32::to_wide};
use std::{collections::BTreeMap, time::Instant};
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};

pub struct AtkNano;

const OUTPUT_ID: u8 = 8;
const OUTPUT_LENGTH: u16 = 64;
const V2_MARKER: u8 = 0x72;
const V2_TARGET_DONGLE: u8 = 0;
const V2_TARGET_MOUSE: u8 = 1;
const V2_CMD_BATTERY: u8 = 0x07;
const V2_CMD_CHARGE: u8 = 0x0f;
const V2_CMD_IDENTIFY: u8 = 0x4a;
const V2_CMD_ONLINE: u8 = 0x81;
const TIMEOUT_MS: u32 = 1_000;
const PROBE_TIMEOUT_MS: u32 = 300;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

/// 已验证的 0xFF05 V2 协议 PID 列表（VID 固定 0x373B）。
const SUPPORTED_PIDS: [u16; 4] = [0x1216, 0x11dc, 0x1264, 0x124c];

fn is_wireless_pid(pid: u16) -> bool {
    matches!(pid, 0x1216 | 0x11dc)
}

fn mouse_target_for_pid(pid: u16) -> u8 {
    if is_wireless_pid(pid) {
        V2_TARGET_MOUSE
    } else {
        V2_TARGET_DONGLE
    }
}

fn default_name_for_pid(pid: u16) -> &'static str {
    match pid {
        0x1264 => "ATK Dragonfly A9 Pro Max 2.0",
        0x124c => "VXE R1 NK",
        0x11dc => "ATK 8K NANO",
        _ => "ATK / VXE NANO",
    }
}

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x373b
        && SUPPORTED_PIDS.contains(&i.product_id)
        && i.usage_page == 0xff05
        && i.usage == 1
}

fn capacities(i: &HidInterface) -> bool {
    management(i) && (8..=64).contains(&i.input_len) && i.output_len == OUTPUT_LENGTH
}

fn device_instance(i: &HidInterface) -> Option<String> {
    if !management(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1].contains('\\')
        || parts[2].contains('\\')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    let expected_pid = format!("pid_{:04x}", i.product_id);
    for required in ["vid_373b", expected_pid.as_str()] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    if fields
        .iter()
        .filter(|field| field.starts_with("vid_"))
        .count()
        != 1
        || fields
            .iter()
            .filter(|field| field.starts_with("pid_"))
            .count()
            != 1
    {
        return None;
    }
    for prefix in ["mi_", "col"] {
        let indices: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        if indices.len() > 1
            || indices
                .iter()
                .any(|index| index.len() != 2 || !index.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
    }
    Some(format!("hid\\{}\\{}", parts[1], parts[2]))
}

fn physical_parent_name(name: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2
        && fields.contains(&"vid_373b")
        && SUPPORTED_PIDS
            .iter()
            .any(|pid| fields.contains(&format!("pid_{pid:04x}").as_str()))
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    let mut instance = to_wide(&device_instance(i)?);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, instance.as_mut_ptr(), 0) } != 0 {
        return None;
    }
    // 沿设备树向上追溯物理 USB 父节点，避免错合并不同接收器或多接口。
    for _ in 0..8 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            return None;
        }
        let mut buffer = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(parent, buffer.as_mut_ptr(), buffer.len() as u32, 0) } != 0 {
            return None;
        }
        let length = buffer.iter().position(|c| *c == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if physical_parent_name(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}

fn report_id(api: &HidApi, i: &HidInterface) -> Option<u8> {
    if !capacities(i) || device_instance(i).is_none() {
        return None;
    }
    let d = descriptor::Descriptor::open(api, i)?;
    let (input, output) = d.single_input_output_byte_report_ids(i, i.input_len, OUTPUT_LENGTH)?;
    (output == OUTPUT_ID).then_some(input)
}

fn select_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> Option<u8>,
) -> Vec<(&HidInterface, String, u8)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces.iter().filter(|i| management(i)) {
        // 拓扑未知时保守跳过，避免把同一物理设备的多个集合当成独立通道。
        let Some(key) = parent(i).filter(|key| physical_parent_name(key)) else {
            return Vec::new();
        };
        groups.entry(key).or_default().push(i);
    }
    let mut result = Vec::new();
    for (parent, members) in groups {
        let [i] = members.as_slice() else {
            continue;
        };
        if !capacities(i) || device_instance(i).is_none() {
            continue;
        }
        if let Some(input) = proof(i) {
            result.push((*i, parent, input));
        }
    }
    result
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut t = Target::new(BackendId::AtkNano, i, 0);
    t.key = crate::device::stable_key(&format!("atk-nano:{parent}"));
    t.name = default_name_for_pid(i.product_id).into();
    t.family = DeviceFamily::Mouse;
    t
}

fn model_name(id: [u8; 2]) -> Option<&'static str> {
    match id {
        [2, 1 | 14 | 27] => Some("ATK Dragonfly A9 Pro Max 2.0"),
        [2, 8] => Some("VXE R1 NK"),
        [2, 34] => Some("ATK A9 Plus 3.0"),
        [2, 19] => Some("VXE Dragonfly R2"),
        _ => None,
    }
}

/// 构造 64 字节 V2 HID 报告帧。
fn build_v2_frame(
    target: u8,
    cmd: u8,
    param_len: u8,
    cmd_len: u8,
    data: &[u8],
) -> [u8; OUTPUT_LENGTH as usize] {
    let mut r = [0u8; OUTPUT_LENGTH as usize];
    r[0] = OUTPUT_ID;
    r[2] = V2_MARKER;
    r[3] = param_len;
    r[4] = 0;
    r[5] = target;
    r[6] = cmd;
    r[7] = cmd_len;
    let copy_len = data.len().min(r.len() - 8);
    r[8..8 + copy_len].copy_from_slice(&data[..copy_len]);
    r[1] = r[2..].iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    r
}

/// 解码 0xFF05 V2 应答载荷；过滤非匹配命令、主动推送（0x73）和错误应答。
fn decode_v2_reply(r: &[u8], input: u8, capacity: u16, expected_cmd: u8) -> Option<&[u8]> {
    if !(8..=64).contains(&capacity) {
        return None;
    }
    let body = if input == 0 {
        // HidDevice 读取后会自动剥离 Windows 的 0 号报告 ID。
        if r.len() != usize::from(capacity) - 1 {
            return None;
        }
        r
    } else {
        if r.len() != usize::from(capacity) || r[0] != input {
            return None;
        }
        &r[1..]
    };
    if body.len() < 7
        || body[0] != V2_MARKER
        || body[1] != 0
        || body[3] != 0
        || body[4] != expected_cmd
    {
        return None;
    }
    let len = usize::from(body[5]);
    if len == 0 || 6 + len > body.len() {
        return None;
    }
    Some(&body[6..6 + len])
}

fn battery(r: &[u8], input: u8, capacity: u16) -> Option<Battery> {
    let payload = decode_v2_reply(r, input, capacity, V2_CMD_BATTERY)?;
    // 兼容 len == 1（仅电量百分比）和 len >= 3（百分比 + 小端毫伏电压）；拒绝截断的 len == 2。
    if payload.len() == 2 || !(1..=100).contains(&payload[0]) {
        return None;
    }
    let voltage_mv = (payload.len() >= 3)
        .then(|| u16::from_le_bytes([payload[1], payload[2]]))
        .filter(|mv| (1000..=6000).contains(mv));
    Some(Battery {
        percent: Some(payload[0]),
        charging: None,
        estimated_percent: None,
        voltage_mv,
        approximate: false,
        level: None,
    })
}

fn parse_charging(r: &[u8], input: u8, capacity: u16) -> Option<bool> {
    let payload = decode_v2_reply(r, input, capacity, V2_CMD_CHARGE)?;
    Some(payload[0] == 1 || payload[0] == 0x3b)
}

fn parse_online(r: &[u8], input: u8, capacity: u16) -> Option<bool> {
    let payload = decode_v2_reply(r, input, capacity, V2_CMD_ONLINE)?;
    Some(payload[0] != 0)
}

fn parse_identity(r: &[u8], input: u8, capacity: u16) -> Option<[u8; 2]> {
    let payload = decode_v2_reply(r, input, capacity, V2_CMD_IDENTIFY)?;
    if payload.len() < 3 {
        return None;
    }
    let id = [payload[1], payload[2]];
    (id != [0, 0] && id != [0xff, 0xff]).then_some(id)
}

trait V2Channel {
    fn exchange(
        &mut self,
        request: &[u8],
        timeout_ms: u32,
        matcher: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

struct DeviceChannel {
    device: HidDevice,
    input: u8,
}

impl V2Channel for DeviceChannel {
    fn exchange(
        &mut self,
        request: &[u8],
        timeout_ms: u32,
        matcher: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let mut remaining = 32;
        let mut matched = false;
        let response =
            self.device
                .transact_with_input_report(request, self.input, timeout_ms, |r| {
                    remaining -= 1;
                    if matcher(r) {
                        matched = true;
                        true
                    } else {
                        remaining == 0
                    }
                });
        matched.then_some(response).flatten()
    }
}

struct Session<C> {
    channel: C,
    interface: HidInterface,
    input: u8,
    id: Option<[u8; 2]>,
}

impl<C: V2Channel> Session<C> {
    fn open(channel: C, interface: &HidInterface, input: u8) -> Self {
        Self {
            channel,
            interface: interface.clone(),
            input,
            id: None,
        }
    }

    fn mouse_target(&self) -> u8 {
        mouse_target_for_pid(self.interface.product_id)
    }

    fn query(
        &mut self,
        target: u8,
        cmd: u8,
        param_len: u8,
        cmd_len: u8,
        data: &[u8],
        timeout_ms: u32,
    ) -> Option<Vec<u8>> {
        let frame = build_v2_frame(target, cmd, param_len, cmd_len, data);
        let input = self.input;
        let cap = self.interface.input_len;
        self.channel.exchange(&frame, timeout_ms, &mut |r| {
            decode_v2_reply(r, input, cap, cmd).is_some()
        })
    }

    fn check_online(&mut self) -> Option<bool> {
        if !is_wireless_pid(self.interface.product_id) {
            return Some(true);
        }
        let reply = self.query(V2_TARGET_DONGLE, V2_CMD_ONLINE, 3, 1, &[], PROBE_TIMEOUT_MS)?;
        parse_online(&reply, self.input, self.interface.input_len)
    }

    fn query_battery(&mut self) -> Option<Battery> {
        let frame = build_v2_frame(self.mouse_target(), V2_CMD_BATTERY, 2, 1, &[]);
        let input = self.input;
        let cap = self.interface.input_len;
        let reply = self.channel.exchange(&frame, TIMEOUT_MS, &mut |r| {
            battery(r, input, cap).is_some()
        })?;
        battery(&reply, input, cap)
    }

    fn query_charging(&mut self) -> Option<bool> {
        let reply = self.query(
            self.mouse_target(),
            V2_CMD_CHARGE,
            2,
            1,
            &[],
            PROBE_TIMEOUT_MS,
        )?;
        parse_charging(&reply, self.input, self.interface.input_len)
    }

    fn identify(&mut self) {
        self.id = self
            .query(
                self.mouse_target(),
                V2_CMD_IDENTIFY,
                8,
                6,
                &[],
                PROBE_TIMEOUT_MS,
            )
            .and_then(|r| parse_identity(&r, self.input, self.interface.input_len));
    }

    fn snapshot(&mut self, base: &Target) -> Result<Snapshot, String> {
        if self.check_online() == Some(false) {
            return Err(UNAVAILABLE.into());
        }
        let mut bat = self.query_battery().ok_or(UNAVAILABLE)?;
        let battery_at = Instant::now();
        if let Some(charging) = self.query_charging() {
            bat.charging = Some(charging);
        }
        self.identify();
        let mut target = base.clone();
        if let Some(name) = self.id.and_then(model_name) {
            target.name = name.into();
        }
        target.verified_identity = true;

        Ok(Snapshot::measured(target, bat, battery_at))
    }
}

fn with_live_session<T>(
    api: &HidApi,
    t: &Target,
    f: impl FnOnce(&mut Session<DeviceChannel>, &Target) -> Result<T, String>,
) -> Result<T, String> {
    if t.backend != BackendId::AtkNano {
        return Err(UNAVAILABLE.into());
    }
    // 每次通信前重新校验物理父节点与唯一报告形状，避免错用变更后的接口。
    let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
    let candidates = select_with(&interfaces, usb_parent, |i| report_id(api, i));
    let (i, parent, input) = candidates
        .into_iter()
        .find(|(i, _, _)| i.path.eq_ignore_ascii_case(&t.interface.path))
        .ok_or(UNAVAILABLE)?;
    let lock = channel::lock(&parent);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let current = target(i, &parent);
    if current.key != t.key {
        return Err(UNAVAILABLE.into());
    }
    let channel = DeviceChannel {
        device: HidDevice::open(i)?,
        input,
    };
    let mut session = Session::open(channel, i, input);
    f(&mut session, &current)
}

impl DeviceBackend for AtkNano {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(select_with(interfaces, usb_parent, |i| report_id(api, i))
            .into_iter()
            .map(|(i, parent, _)| target(i, &parent))
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        with_live_session(api, t, |session, current| session.snapshot(current))
    }
}
