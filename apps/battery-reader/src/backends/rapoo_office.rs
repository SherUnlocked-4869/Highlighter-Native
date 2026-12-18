//! MT760-family receiver 24AE:1870: one battery query, then GET_REPORT(Input).
//! Only the documented FF00:000E command collection is eligible.
use super::*;
use crate::win32::*;
use std::time::{Duration, Instant};
use winapi::shared::hidclass::{IOCTL_HID_GET_INPUT_REPORT, IOCTL_HID_SET_OUTPUT_REPORT};

pub struct RapooOffice;
const REPORT: u8 = 0xba;
const LENGTH: u16 = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const MAX_READS: usize = 24;

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x24ae && i.product_id == 0x1870 && i.usage_page == 0xff00 && i.usage == 0x000e
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH && i.feature_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, REPORT, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::RapooOffice, i, 0);
    // The receiver PID does not distinguish MT760, L and Mini marketing names.
    t.name = "Rapoo MT760 series".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut bytes = [0; LENGTH as usize];
    bytes[..3].copy_from_slice(&[REPORT, 0xa5, 0xaa]);
    bytes
}

fn battery(bytes: &[u8]) -> Option<Battery> {
    // The Windows capture is exactly 32 bytes and replaces the BA slot with
    // status. An assumed BA-prefixed alternate layout is deliberately rejected.
    if bytes.len() != usize::from(LENGTH) || bytes[0] != 1 || !matches!(bytes[1], 1 | 2) {
        return None;
    }
    let percent = match (bytes[1], bytes[2]) {
        (_, 1..=100) => Some(bytes[2]),
        (2, 0x7f) => None,
        _ => return None,
    };
    Some(Battery {
        percent,
        charging: Some(bytes[1] == 2),
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn busy(bytes: &[u8]) -> bool {
    bytes.len() == usize::from(LENGTH) && bytes[0] == 2
}

trait Transport {
    fn send(&mut self, packet: &[u8], timeout_ms: u32) -> Result<(), String>;
    fn receive(&mut self, report_id: u8, timeout_ms: u32) -> Result<Vec<u8>, String>;
    fn pause(&self, _ms: u64) {}
}

struct NativeTransport {
    handle: Handle,
    capture_path: String,
    reply_bytes: Option<usize>,
    status: Option<u8>,
}

impl NativeTransport {
    fn open(i: &HidInterface) -> Result<Self, String> {
        let handle = unsafe {
            CreateFileW(
                to_wide(&i.path).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(crate::tr!("暂时无法连接设备，请确认未被其他软件占用").into());
        }
        Ok(Self {
            handle,
            capture_path: i.path.clone(),
            reply_bytes: None,
            status: None,
        })
    }

    fn transfer(
        &mut self,
        input: bool,
        packet: &mut [u8],
        timeout_ms: u32,
    ) -> Result<usize, String> {
        let event = unsafe { CreateEventW(core::ptr::null_mut(), 1, 0, core::ptr::null()) };
        if event.is_null() || event == INVALID_HANDLE_VALUE {
            return Err(crate::tr!("暂时无法建立设备通信，请重试").into());
        }
        let mut ov = Overlapped {
            h_event: event,
            ..Default::default()
        };
        let mut count = 0;
        let result = (|| {
            let ok = unsafe {
                DeviceIoControl(
                    self.handle,
                    if input {
                        IOCTL_HID_GET_INPUT_REPORT
                    } else {
                        IOCTL_HID_SET_OUTPUT_REPORT
                    },
                    packet.as_mut_ptr().cast(),
                    packet.len() as u32,
                    if input {
                        packet.as_mut_ptr().cast()
                    } else {
                        core::ptr::null_mut()
                    },
                    if input { packet.len() as u32 } else { 0 },
                    &mut count,
                    &mut ov,
                )
            };
            if ok == 0 {
                if last_error() != ERROR_IO_PENDING {
                    return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
                }
                if unsafe { WaitForSingleObject(event, timeout_ms) } != WAIT_OBJECT_0 {
                    // Cancellation has to finish while the buffers and event
                    // still exist, including a device unplugged during a query.
                    unsafe {
                        CancelIoEx(self.handle, &mut ov);
                        GetOverlappedResult(self.handle, &mut ov, &mut count, 1);
                    }
                    return Err(crate::tr!("等待设备响应超时，请轻动设备唤醒后再试").into());
                }
                if unsafe { GetOverlappedResult(self.handle, &mut ov, &mut count, 0) } == 0 {
                    return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
                }
            }
            Ok(count as usize)
        })();
        unsafe {
            CloseHandle(event);
        }
        result
    }

    fn send_with(
        &mut self,
        packet: &[u8],
        timeout_ms: u32,
        transfer: impl FnOnce(&mut Self, &mut [u8], u32) -> Result<usize, String>,
    ) -> Result<(), String> {
        if packet != request() {
            return Err(UNAVAILABLE.into());
        }
        let result = transfer(self, &mut packet.to_vec(), timeout_ms);
        crate::capture::record(&self.capture_path, "set-output", packet, result.is_ok());
        result?;
        Ok(())
    }

    fn receive_with(
        &mut self,
        report_id: u8,
        timeout_ms: u32,
        transfer: impl FnOnce(&mut Self, &mut [u8], u32) -> Result<usize, String>,
    ) -> Result<Vec<u8>, String> {
        if report_id != REPORT {
            return Err(UNAVAILABLE.into());
        }
        self.reply_bytes = None;
        self.status = None;
        let mut packet = vec![0; usize::from(LENGTH)];
        packet[0] = report_id;
        let result = transfer(self, &mut packet, timeout_ms);
        crate::hid::capture_control_result(
            &self.capture_path,
            "get-input",
            &packet,
            result.as_ref().ok().copied(),
            false,
        );
        let received = result?;
        self.reply_bytes = Some(received);
        if received != usize::from(LENGTH) {
            return Err(UNAVAILABLE.into());
        }
        self.status = packet.first().copied();
        Ok(packet)
    }
}

impl Drop for NativeTransport {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

impl Transport for NativeTransport {
    fn send(&mut self, packet: &[u8], timeout_ms: u32) -> Result<(), String> {
        // SET_OUTPUT_REPORT success may return zero transferred bytes.
        self.send_with(packet, timeout_ms, |transport, packet, timeout| {
            transport.transfer(false, packet, timeout)
        })
    }

    fn receive(&mut self, report_id: u8, timeout_ms: u32) -> Result<Vec<u8>, String> {
        self.receive_with(report_id, timeout_ms, |transport, packet, timeout| {
            transport.transfer(true, packet, timeout)
        })
    }

    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

fn read_with(t: &Target, transport: &mut impl Transport) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::RapooOffice || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    // Give a previous command time to settle even after reopening the handle.
    transport.pause(30);
    transport.send(&request(), 250)?;
    let deadline = Instant::now() + Duration::from_millis(700);
    for attempt in 0..MAX_READS {
        transport.pause(if attempt == 0 { 20 } else { 18 });
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(UNAVAILABLE)?;
        if remaining.as_millis() == 0 {
            return Err(UNAVAILABLE.into());
        }
        let response = transport.receive(REPORT, remaining.as_millis().min(200) as u32)?;
        if busy(&response) {
            continue;
        }
        let battery = battery(&response).ok_or(UNAVAILABLE)?;
        let mut target = target(i);
        target.verified_identity = true;
        return Ok(Snapshot {
            target,
            battery: Some(battery),
            battery_at: Some(Instant::now()),
            battery_unavailable: false,
            connected: true,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        });
    }
    // No repeated query writes: this family has no transaction or opcode echo.
    Err(UNAVAILABLE.into())
}

impl DeviceBackend for RapooOffice {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::RapooOffice || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let started = Instant::now();
        let mut transport = match NativeTransport::open(i) {
            Ok(transport) => transport,
            Err(error) => {
                trace::record(
                    i,
                    BackendId::RapooOffice,
                    "query-battery",
                    0xaa,
                    REPORT,
                    0,
                    0,
                    started,
                    trace::Outcome::NoReply,
                );
                return Err(error);
            }
        };
        let result = read_with(t, &mut transport);
        let outcome = if result.is_ok() {
            trace::Outcome::Ok
        } else if transport.status == Some(2) {
            trace::Outcome::Rejected(2)
        } else if transport.reply_bytes.is_some() {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        };
        trace::record(
            i,
            BackendId::RapooOffice,
            "query-battery",
            0xaa,
            REPORT,
            usize::from(LENGTH),
            transport.reply_bytes.unwrap_or(0),
            started,
            outcome,
        );
        result
    }
}
