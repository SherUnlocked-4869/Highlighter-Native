//! Rapoo 24AE:1851 receiver battery query over Output BA and GET_REPORT(Input).
//! The nRF54L Feature channel and EEPROM/configuration commands are not used.
use super::*;
use crate::win32::*;
use std::time::Duration;
use winapi::shared::hidclass::IOCTL_HID_GET_INPUT_REPORT;

pub struct RapooLegacy;
const REPORT: u8 = 0xba;
const LENGTH: u16 = 32;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x24ae && i.product_id == 0x1851 && i.usage_page == 0xff00 && i.usage == 0x0e
}

fn control(i: &HidInterface) -> bool {
    if !management(i) || i.input_len != LENGTH || i.output_len != LENGTH || i.feature_len != 0 {
        return false;
    }
    // The community capture identifies col04 as this receiver's command channel.
    // Its col05 status stream and other 33/513-byte interfaces are unrelated.
    let path = i.path.to_ascii_lowercase();
    path.split('#')
        .nth(1)
        .is_some_and(|part| part.split('&').any(|field| field == "col04"))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, REPORT, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::RapooLegacy, i, 0);
    // Neither the shared USB name nor 1851 identifies the paired retail model.
    t.name = "Rapoo VT 2.4G".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut p = [0; LENGTH as usize];
    p[..4].copy_from_slice(&[REPORT, 0xa5, 0xaa, 0]);
    p
}

fn battery(r: &[u8]) -> Option<Battery> {
    // Windows may replace the report-ID slot with the status byte. The other
    // documented layout retains BA before the 31-byte response body.
    let data = match (r.len(), r.first()) {
        (32, Some(&REPORT)) => &r[1..],
        (31 | 32, Some(&1)) => r,
        _ => return None,
    };
    if data[0] != 1 || !matches!(data[1], 1 | 2) || data[2] > 100 {
        return None;
    }
    // Marker 0 is an EEPROM block response, not a zero-percent battery.
    Some(Battery::reading(Some(data[2]), Some(data[1] == 2)))
}

trait Transport {
    fn send(&mut self, packet: &[u8], timeout_ms: u32) -> Result<(), String>;
    fn receive(&mut self, report_id: u8, timeout_ms: u32) -> Result<Vec<u8>, String>;
    fn pause(&self) {}
}

struct NativeTransport {
    handle: Handle,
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
        Ok(Self { handle })
    }

    fn transfer(
        &mut self,
        timeout_ms: u32,
        operation: impl FnOnce(Handle, &mut Overlapped, &mut u32) -> i32,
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
            if operation(self.handle, &mut ov, &mut count) == 0 {
                if last_error() != ERROR_IO_PENDING {
                    return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
                }
                if unsafe { WaitForSingleObject(event, timeout_ms) } != WAIT_OBJECT_0 {
                    // The kernel must finish cancellation before the caller's
                    // buffer, this OVERLAPPED or its event is released.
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
        transfer: impl FnOnce(&mut Self, &[u8], u32) -> Result<usize, String>,
    ) -> Result<(), String> {
        if packet != request() {
            return Err(UNAVAILABLE.into());
        }
        let result = transfer(self, packet, timeout_ms);
        let success = result.as_ref().is_ok_and(|sent| *sent == packet.len());
        result?;
        if !success {
            return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
        }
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
        let mut packet = vec![0; usize::from(LENGTH)];
        packet[0] = report_id;
        let received = transfer(self, &mut packet, timeout_ms)?;
        if !matches!(received, 31 | 32) {
            return Err(UNAVAILABLE.into());
        }
        packet.truncate(received);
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
        // This transport exposes no general register/write command path.
        self.send_with(packet, timeout_ms, |transport, packet, timeout| {
            transport.transfer(timeout, |handle, overlapped, count| unsafe {
                WriteFile(
                    handle,
                    packet.as_ptr().cast(),
                    packet.len() as u32,
                    count,
                    overlapped,
                )
            })
        })
    }

    fn receive(&mut self, report_id: u8, timeout_ms: u32) -> Result<Vec<u8>, String> {
        self.receive_with(report_id, timeout_ms, |transport, packet, timeout| {
            transport.transfer(timeout, |handle, overlapped, count| unsafe {
                DeviceIoControl(
                    handle,
                    IOCTL_HID_GET_INPUT_REPORT,
                    packet.as_mut_ptr().cast(),
                    packet.len() as u32,
                    packet.as_mut_ptr().cast(),
                    packet.len() as u32,
                    count,
                    overlapped,
                )
            })
        })
    }

    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn read_with(t: &Target, transport: &mut impl Transport) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::RapooLegacy || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    // No retry: this family does not echo a transaction or the battery command.
    transport.send(&request(), 250)?;
    transport.pause();
    let response = transport.receive(REPORT, 500)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, battery))
}

impl DeviceBackend for RapooLegacy {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            target,
        ))
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::RapooLegacy || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut transport = match NativeTransport::open(i) {
            Ok(transport) => transport,
            Err(error) => {
                return Err(error);
            }
        };
        read_with(t, &mut transport)
    }
}
