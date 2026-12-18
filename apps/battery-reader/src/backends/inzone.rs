//! INZONE receiver battery queries. No headset setting commands are sent.
use super::*;
use crate::hid::HidDevice;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

pub struct Inzone;

const SONY_VID: u16 = 0x054c;
const INZONE_H9_GEN1_PID: u16 = 0x0e53;
const SERIAL_BAUD_RATE: u32 = 460_800;
const SERIAL_LINK_TIMEOUT_MS: u64 = 200;
const SERIAL_INIT_TIMEOUT_MS: u64 = 200;
const SERIAL_BATTERY_TIMEOUT_MS: u64 = 800;

/// Windows 设备管理器“端口 (COM 和 LPT)”类 GUID：{4D36E978-E325-11CE-BFC1-08002BE10318}
const GUID_DEVCLASS_PORTS: crate::win32::Guid = crate::win32::Guid {
    data1: 0x4D36_E978,
    data2: 0xE325,
    data3: 0x11CE,
    data4: [0xBF, 0xC1, 0x08, 0x00, 0x2B, 0xE1, 0x03, 0x18],
};

fn control(i: &HidInterface) -> Option<&'static str> {
    if i.vendor_id != SONY_VID || i.usage_page != 0xff04 || i.input_len != 64 || i.output_len != 64
    {
        return None;
    }
    match (i.product_id, i.usage) {
        (0x0ebf, 2) => Some("Sony INZONE H5"),
        (0x0fa8, 1)
            if i.path
                .to_ascii_lowercase()
                .split(['#', '&'])
                .any(|p| p == "mi_05") =>
        {
            Some("Sony INZONE H9 II")
        }
        _ => None,
    }
}

fn is_serial_target(interface: &HidInterface) -> bool {
    interface.vendor_id == SONY_VID
        && interface.product_id == INZONE_H9_GEN1_PID
        && interface.path.starts_with(r"\\.\COM")
}

/// 从端口友好名称（如 `"USB Serial Device (COM5)"`）提取 `COM<N>`。
fn port_from_friendly_name(name: &str) -> Option<String> {
    let mut rest = name;
    while let Some(open) = rest.find('(') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(')') else {
            break;
        };
        let candidate = rest[..close].trim();
        let upper = candidate.to_ascii_uppercase();
        if let Some(digits) = upper.strip_prefix("COM") {
            if !digits.is_empty() && digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Some(upper);
            }
        }
        rest = &rest[close + 1..];
    }
    None
}

fn device_instance_matches(instance_id: &str, vendor_id: u16, product_id: u16) -> bool {
    let needle = format!("vid_{vendor_id:04x}&pid_{product_id:04x}");
    instance_id.to_ascii_lowercase().contains(&needle)
}

/// 枚举属于指定 VID/PID 的已连接 USB 虚拟串口（COM 口）。
fn com_ports(vendor_id: u16, product_id: u16) -> Vec<String> {
    use crate::win32::{
        Handle, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW, SpDevInfoData, DIGCF_PRESENT, INVALID_HANDLE_VALUE,
        SPDRP_FRIENDLYNAME,
    };
    use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CR_SUCCESS, MAX_DEVICE_ID_LEN};

    struct DevInfoGuard(Handle);
    impl Drop for DevInfoGuard {
        fn drop(&mut self) {
            unsafe {
                SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    let dev_info = unsafe {
        SetupDiGetClassDevsW(
            &GUID_DEVCLASS_PORTS,
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT,
        )
    };
    if dev_info.is_null() || dev_info == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let _guard = DevInfoGuard(dev_info);
    let mut ports = Vec::new();
    let mut index = 0u32;
    loop {
        let mut dev_data = SpDevInfoData::default();
        if unsafe { SetupDiEnumDeviceInfo(dev_info, index, &mut dev_data) } == 0 {
            break;
        }
        index += 1;

        let mut id_buf = [0u16; MAX_DEVICE_ID_LEN];
        if unsafe {
            CM_Get_Device_IDW(
                dev_data.dev_inst,
                id_buf.as_mut_ptr(),
                id_buf.len() as u32,
                0,
            )
        } != CR_SUCCESS
        {
            continue;
        }
        let id_end = id_buf.iter().position(|&c| c == 0).unwrap_or(id_buf.len());
        let instance_id = String::from_utf16_lossy(&id_buf[..id_end]);
        if !device_instance_matches(&instance_id, vendor_id, product_id) {
            continue;
        }

        let mut prop_buf = [0u8; 512];
        let mut required = 0u32;
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                &dev_data,
                SPDRP_FRIENDLYNAME,
                core::ptr::null_mut(),
                prop_buf.as_mut_ptr(),
                prop_buf.len() as u32,
                &mut required,
            )
        } == 0
        {
            continue;
        }
        let byte_len = (required as usize).min(prop_buf.len()) & !1;
        let wchars: Vec<u16> = prop_buf[..byte_len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_ne_bytes([c[0], c[1]]))
            .collect();
        let name_end = wchars.iter().position(|&c| c == 0).unwrap_or(wchars.len());
        let friendly = String::from_utf16_lossy(&wchars[..name_end]);
        if let Some(port) = port_from_friendly_name(&friendly) {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    ports.sort();
    ports
}

fn serial_targets(interfaces: &[HidInterface], ports: &[String]) -> Vec<Target> {
    let mut representative = interfaces
        .iter()
        .filter(|i| i.vendor_id == SONY_VID && i.product_id == INZONE_H9_GEN1_PID)
        .collect::<Vec<_>>();
    if representative.is_empty() || ports.is_empty() {
        return Vec::new();
    }
    representative.sort_by(|a, b| {
        (a.usage_page, a.usage, a.path.as_str()).cmp(&(b.usage_page, b.usage, b.path.as_str()))
    });
    let base = representative[0];
    ports
        .iter()
        .map(|port| {
            let mut iface = base.clone();
            iface.path = format!(r"\\.\{port}");
            iface.usage_page = 0;
            iface.usage = 0;
            iface.input_len = 0;
            iface.output_len = 0;
            iface.feature_len = 0;
            let mut target = Target::new(BackendId::Inzone, &iface, 0);
            target.name = "Sony INZONE H9".into();
            target.family = DeviceFamily::Headset;
            target
        })
        .collect()
}

fn next_transaction(counter: &AtomicU16) -> u16 {
    // TID 1 belongs to unsolicited receiver notifications; 0 is reserved.
    loop {
        let next = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if next > 1 {
            return next;
        }
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn battery_query(transaction: u16) -> [u8; 64] {
    let mut packet = [0; 64];
    packet[..11].copy_from_slice(&[2, 12, 1, 0, 0xfc, 8, 0x96, 0xc3, 0x41, 4, 1]);
    packet[11..13].copy_from_slice(&transaction.to_le_bytes());
    packet[13] = checksum(&packet[6..13]);
    packet
}

/// 生成 INZONE H9（一代）USB 虚拟串口裸 HCI 查询帧（12 字节，无 2 字节 HID 头）。
fn serial_query(cmd: u8, id: u8, transaction: u16) -> [u8; 12] {
    let mut packet = [0x01, 0x00, 0xfc, 0x08, 0x96, 0xc3, cmd, id, 0x01, 0, 0, 0];
    packet[9..11].copy_from_slice(&transaction.to_le_bytes());
    packet[11] = checksum(&packet[4..11]);
    packet
}

#[derive(Debug, PartialEq, Eq)]
enum Report {
    Offline,
    Online(Battery),
}

/// 从串口接收字节流中提取完整且校验和正确的 Sony HCI 厂商事件帧。
fn extract_serial_frames(buffer: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut offset = 0;
    while offset < buffer.len() {
        let Some(rel) = buffer[offset..].iter().position(|&b| b == 0x04) else {
            buffer.clear();
            return frames;
        };
        offset += rel;
        if offset + 3 > buffer.len() {
            break;
        }
        if buffer[offset + 1] != 0xff {
            offset += 1;
            continue;
        }
        let param_len = usize::from(buffer[offset + 2]);
        if !(9..=64).contains(&param_len) {
            offset += 2;
            continue;
        }
        let total = 3 + param_len;
        if offset + total > buffer.len() {
            break;
        }
        let frame = &buffer[offset..offset + total];
        if frame[3..6] == [0x00, 0x96, 0xc3] && checksum(&frame[3..total - 1]) == frame[total - 1] {
            frames.push(frame.to_vec());
            offset += total;
        } else {
            offset += 1;
        }
    }
    if offset > 0 {
        buffer.drain(..offset);
    }
    frames
}

/// 解析一代 H9 串口链路状态响应（`cmd=0x21, id=0x01` -> `resp_cmd=0x12, id=0x01`）。
fn parse_serial_link(frame: &[u8], transaction: u16) -> Option<bool> {
    if transaction < 2 || frame.len() < 13 || frame[0..2] != [0x04, 0xff] {
        return None;
    }
    let total = 3 + usize::from(frame[2]);
    if frame.len() != total
        || frame[3..8] != [0x00, 0x96, 0xc3, 0x12, 0x01]
        || !matches!(frame[8], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[9], frame[10]]) != transaction
        || checksum(&frame[3..total - 1]) != frame[total - 1]
    {
        return None;
    }
    match frame[total - 2] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// 解析一代 H9 串口状态初始化响应（`cmd=0x41, id=0x02` -> `resp_cmd=0x14, id=0x02`）。
fn is_serial_status_init_reply(frame: &[u8], transaction: u16) -> bool {
    if transaction < 2 || frame.len() < 12 || frame[0..2] != [0x04, 0xff] {
        return false;
    }
    let total = 3 + usize::from(frame[2]);
    frame.len() == total
        && frame[3..8] == [0x00, 0x96, 0xc3, 0x14, 0x02]
        && matches!(frame[8], 0x10 | 0xa0)
        && u16::from_le_bytes([frame[9], frame[10]]) == transaction
        && checksum(&frame[3..total - 1]) == frame[total - 1]
}

/// 解析一代 H9 串口电量响应（`cmd=0x41, id=0x04` -> `resp_cmd=0x14, id=0x04`）。
fn parse_serial_battery(frame: &[u8], transaction: u16) -> Option<Report> {
    if transaction < 2
        || frame.len() != 14
        || frame[..3] != [0x04, 0xff, 11]
        || frame[3..8] != [0x00, 0x96, 0xc3, 0x14, 0x04]
        || !matches!(frame[8], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[9], frame[10]]) != transaction
        || checksum(&frame[3..13]) != frame[13]
    {
        return None;
    }
    let percent = match frame[12] {
        0xff => return Some(Report::Offline),
        value @ 0..=100 => value,
        _ => return None,
    };
    let charging = match frame[11] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    Some(Report::Online(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging,
        voltage_mv: None,
        approximate: false,
        level: None,
    }))
}

struct SerialPort(crate::win32::Handle);

impl Drop for SerialPort {
    fn drop(&mut self) {
        unsafe {
            crate::win32::CloseHandle(self.0);
        }
    }
}

impl SerialPort {
    fn open(path: &str) -> Result<Self, String> {
        use crate::win32::{
            to_wide, CreateFileW, GetCommState, PurgeComm, SetCommState, SetCommTimeouts,
            GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, OPEN_EXISTING,
        };
        use winapi::um::winbase::{
            COMMTIMEOUTS, DCB, DTR_CONTROL_ENABLE, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR,
            PURGE_TXCLEAR, RTS_CONTROL_ENABLE,
        };
        let unavailable =
            || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();

        let wide = to_wide(path);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(unavailable());
        }
        let port = Self(handle);

        unsafe {
            let mut dcb: DCB = core::mem::zeroed();
            dcb.DCBlength = core::mem::size_of::<DCB>() as u32;
            if GetCommState(port.0, &mut dcb) == 0 {
                return Err(unavailable());
            }
            dcb.BaudRate = SERIAL_BAUD_RATE;
            dcb.ByteSize = 8;
            dcb.Parity = NOPARITY;
            dcb.StopBits = ONESTOPBIT;
            dcb.set_fBinary(1);
            dcb.set_fParity(0);
            dcb.set_fOutxCtsFlow(0);
            dcb.set_fOutxDsrFlow(0);
            dcb.set_fDtrControl(DTR_CONTROL_ENABLE);
            dcb.set_fDsrSensitivity(0);
            dcb.set_fOutX(0);
            dcb.set_fInX(0);
            dcb.set_fRtsControl(RTS_CONTROL_ENABLE);
            dcb.set_fAbortOnError(0);
            if SetCommState(port.0, &mut dcb) == 0 {
                return Err(unavailable());
            }
            let mut timeouts = COMMTIMEOUTS {
                ReadIntervalTimeout: 10,
                ReadTotalTimeoutMultiplier: 0,
                ReadTotalTimeoutConstant: 50,
                WriteTotalTimeoutMultiplier: 0,
                WriteTotalTimeoutConstant: 250,
            };
            if SetCommTimeouts(port.0, &mut timeouts) == 0 {
                return Err(unavailable());
            }
            let _ = PurgeComm(port.0, PURGE_RXCLEAR | PURGE_TXCLEAR);
        }
        Ok(port)
    }

    fn write_all(&self, data: &[u8]) -> bool {
        let mut written = 0u32;
        unsafe {
            crate::win32::WriteFile(
                self.0,
                data.as_ptr().cast(),
                data.len() as u32,
                &mut written,
                core::ptr::null_mut(),
            ) != 0
                && written as usize == data.len()
        }
    }

    fn read_chunk(&self, buf: &mut [u8]) -> usize {
        let mut read = 0u32;
        let ok = unsafe {
            crate::win32::ReadFile(
                self.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
                core::ptr::null_mut(),
            )
        };
        if ok != 0 {
            read as usize
        } else {
            0
        }
    }
}

struct SerialCommand {
    cmd: u8,
    id: u8,
    tid: u16,
    timeout_ms: u64,
}

fn serial_exchange<T>(
    rx: &mut Vec<u8>,
    write_fn: &mut impl FnMut(&[u8]) -> bool,
    read_fn: &mut impl FnMut(&mut [u8]) -> usize,
    command: SerialCommand,
    mut parse: impl FnMut(&[u8], u16) -> Option<T>,
) -> Option<(T, usize)> {
    let req = serial_query(command.cmd, command.id, command.tid);
    if !write_fn(&req) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(command.timeout_ms);
    let mut chunk = [0u8; 64];
    while Instant::now() < deadline {
        let n = read_fn(&mut chunk);
        if n > 0 {
            rx.extend_from_slice(&chunk[..n]);
            if rx.len() > 512 {
                let drop_len = rx.len() - 256;
                rx.drain(..drop_len);
            }
            for frame in extract_serial_frames(rx) {
                if let Some(parsed) = parse(&frame, command.tid) {
                    return Some((parsed, frame.len()));
                }
            }
        }
    }
    None
}

fn read_serial_with(
    mut write_fn: impl FnMut(&[u8]) -> bool,
    mut read_fn: impl FnMut(&mut [u8]) -> usize,
    next_tid: impl Fn() -> u16,
) -> Option<(Report, usize)> {
    let mut rx = Vec::with_capacity(128);

    // 1. 链路状态检查（离线时直接返回 Offline，避免继续等待电量超时）。
    let link_cmd = SerialCommand {
        cmd: 0x21,
        id: 0x01,
        tid: next_tid(),
        timeout_ms: SERIAL_LINK_TIMEOUT_MS,
    };
    if let Some((false, len)) = serial_exchange(
        &mut rx,
        &mut write_fn,
        &mut read_fn,
        link_cmd,
        parse_serial_link,
    ) {
        return Some((Report::Offline, len));
    }

    // 2. 状态初始化（部分固件需先发 0x41/0x02 后才响应电量查询；未收到回复仍继续尝试电量查询）。
    let init_cmd = SerialCommand {
        cmd: 0x41,
        id: 0x02,
        tid: next_tid(),
        timeout_ms: SERIAL_INIT_TIMEOUT_MS,
    };
    let _ = serial_exchange(
        &mut rx,
        &mut write_fn,
        &mut read_fn,
        init_cmd,
        |frame, tid| is_serial_status_init_reply(frame, tid).then_some(()),
    );

    // 3. 查询电量（0x41/0x04）。
    let batt_cmd = SerialCommand {
        cmd: 0x41,
        id: 0x04,
        tid: next_tid(),
        timeout_ms: SERIAL_BATTERY_TIMEOUT_MS,
    };
    serial_exchange(
        &mut rx,
        &mut write_fn,
        &mut read_fn,
        batt_cmd,
        parse_serial_battery,
    )
}

fn battery_reply(frame: &[u8], transaction: u16) -> Option<Report> {
    // These two headsets return exactly two payload bytes. Buds use a different
    // component layout and must not be collapsed into this percentage field.
    if transaction < 2
        || frame.len() != 64
        || frame[..4] != [2, 14, 4, 0xff]
        || frame[5..10] != [0, 0x96, 0xc3, 0x14, 4]
        || !matches!(frame[10], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[11], frame[12]]) != transaction
        || checksum(&frame[5..15]) != frame[15]
    {
        return None;
    }
    // The HCI parameter-length byte varies in captures; the enclosing length,
    // source, event, transaction and checksum establish the frame boundaries.
    let percent = match frame[14] {
        0xff => return Some(Report::Offline),
        value @ 0..=100 => value,
        _ => return None,
    };
    let charging = match frame[13] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    Some(Report::Online(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging,
        voltage_mv: None,
        approximate: false,
        level: None,
    }))
}

fn snapshot(target: &Target, report: Report, received: Instant) -> Snapshot {
    let (connected, battery) = match report {
        Report::Offline => (false, None),
        Report::Online(battery) => (true, Some(battery)),
    };
    Snapshot {
        target: target.clone(),
        connected,
        battery_unavailable: !connected,
        battery_at: battery.as_ref().map(|_| received),
        battery,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

impl DeviceBackend for Inzone {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets: Vec<Target> = interfaces
            .iter()
            .filter_map(|i| {
                let name = control(i)?;
                let mut target = Target::new(BackendId::Inzone, i, 0);
                target.name = name.into();
                target.family = DeviceFamily::Headset;
                Some(target)
            })
            .collect();
        if interfaces
            .iter()
            .any(|i| i.vendor_id == SONY_VID && i.product_id == INZONE_H9_GEN1_PID)
        {
            let ports = com_ports(SONY_VID, INZONE_H9_GEN1_PID);
            targets.extend(serial_targets(interfaces, &ports));
        }
        Ok(targets)
    }

    fn read(&self, _: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        static TRANSACTION: AtomicU16 = AtomicU16::new(1);
        if is_serial_target(interface) {
            let lock = channel::lock(&interface.path);
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            let started = Instant::now();
            let port = SerialPort::open(&interface.path)?;
            let result = read_serial_with(
                |req| port.write_all(req),
                |buf| port.read_chunk(buf),
                || next_transaction(&TRANSACTION),
            );
            trace::record(
                interface,
                BackendId::Inzone,
                "serial-query-battery",
                0,
                4,
                12,
                result.as_ref().map_or(0, |(_, len)| *len),
                started,
                if result.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            let (report, _) = result
                .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
            return Ok(snapshot(target, report, Instant::now()));
        }
        control(interface)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let lock = channel::lock(&interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let transaction = next_transaction(&TRANSACTION);
        let query = battery_query(transaction);
        let started = Instant::now();
        let response = device.transact(&query, 800, |r| battery_reply(r, transaction).is_some());
        trace::record(
            interface,
            BackendId::Inzone,
            "query-battery",
            0,
            4,
            query.len(),
            response.as_ref().map_or(0, Vec::len),
            started,
            if response.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        let report = response
            .as_deref()
            .and_then(|r| battery_reply(r, transaction))
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        Ok(snapshot(target, report, Instant::now()))
    }
}
