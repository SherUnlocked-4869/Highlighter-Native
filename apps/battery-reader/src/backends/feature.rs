//! Feature 报告的限时收发，只用于已确认协议的控制接口。
use crate::{hid::HidInterface, win32::*};
use std::time::{Duration, Instant};

const GET_FEATURE: u32 = 0x000b_0192;
const SET_FEATURE: u32 = 0x000b_0191;

pub(super) struct FeatureChannel {
    handle: Handle,
    event: Handle,
    length: usize,
}

impl FeatureChannel {
    pub fn open(interface: &HidInterface) -> Result<Self, String> {
        Self::open_with_length(interface, usize::from(interface.feature_len))
    }

    /// Only a protocol with independently confirmed report size may use this for
    /// an unadvertised control report (some Razer mouse collections).
    pub(super) fn open_with_length(
        interface: &HidInterface,
        length: usize,
    ) -> Result<Self, String> {
        if !(2..=4096).contains(&length) {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        // Feature and GET_REPORT(Input) queries need no input-stream access.
        let handle = unsafe {
            CreateFileW(
                to_wide(&interface.path).as_ptr(),
                0,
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
        let event = unsafe { CreateEventW(core::ptr::null_mut(), 0, 0, core::ptr::null()) };
        if event.is_null() || event == INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(handle);
            }
            return Err(crate::tr!("暂时无法建立设备通信，请重试").into());
        }
        Ok(Self {
            handle,
            event,
            length,
        })
    }

    fn transfer(&mut self, code: u32, data: &mut [u8], timeout: u32) -> Result<usize, String> {
        let mut overlapped = Overlapped {
            h_event: self.event,
            ..Default::default()
        };
        let mut returned = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                code,
                data.as_mut_ptr().cast(),
                data.len() as u32,
                data.as_mut_ptr().cast(),
                data.len() as u32,
                &mut returned,
                &mut overlapped,
            )
        };
        if ok == 0 {
            if last_error() != ERROR_IO_PENDING {
                return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
            }
            if unsafe { WaitForSingleObject(self.event, timeout) } != WAIT_OBJECT_0 {
                // 内核取消完成后才能释放缓冲区及 OVERLAPPED。
                unsafe {
                    CancelIoEx(self.handle, &mut overlapped);
                    GetOverlappedResult(self.handle, &mut overlapped, &mut returned, 1);
                }
                return Err(crate::tr!("等待设备响应超时，请轻动设备唤醒后再试").into());
            }
            if unsafe { GetOverlappedResult(self.handle, &mut overlapped, &mut returned, 0) } == 0 {
                return Err(crate::tr!("与设备通信失败，请检查连接后重试").into());
            }
        }
        Ok(returned as usize)
    }

    pub fn send(&mut self, packet: &[u8], timeout: u32) -> Result<(), String> {
        if packet.len() > self.length || packet.is_empty() {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let mut request = vec![0; self.length];
        request[..packet.len()].copy_from_slice(packet);
        self.transfer(SET_FEATURE, &mut request, timeout)?;
        Ok(())
    }

    pub fn receive(&mut self, report_id: u8, timeout: u32) -> Result<Vec<u8>, String> {
        let response = self.receive_raw(report_id, timeout)?;
        if response[0] != report_id {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        Ok(response)
    }

    /// Rapoo acknowledges in the report-ID byte on some Windows transports.
    /// Its protocol parser validates the status and payload after this transfer.
    pub(super) fn receive_raw(&mut self, report_id: u8, timeout: u32) -> Result<Vec<u8>, String> {
        let mut response = vec![0; self.length];
        response[0] = report_id;
        let returned = self.transfer(GET_FEATURE, &mut response, timeout)?;
        let length = returned.saturating_add(usize::from(report_id == 0));
        if returned == 0 || length > self.length {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        response.truncate(length);
        Ok(response)
    }

    /// GET_REPORT(Input) is a control read, distinct from consuming the HID stream.
    pub(super) fn open_input_control(interface: &HidInterface) -> Result<Self, String> {
        Self::open_with_length(interface, usize::from(interface.input_len))
    }

    pub(super) fn receive_input(&mut self, report_id: u8, timeout: u32) -> Result<Vec<u8>, String> {
        // This path serves explicitly numbered input reports only.
        if report_id == 0 {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let mut response = vec![0; self.length];
        response[0] = report_id;
        let returned = self.transfer(
            winapi::shared::hidclass::IOCTL_HID_GET_INPUT_REPORT,
            &mut response,
            timeout,
        )?;
        if returned != self.length || response[0] != report_id {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        Ok(response)
    }

    pub fn query(&mut self, packet: &[u8], timeout: u32) -> Result<Vec<u8>, String> {
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout));
        self.send(packet, timeout)?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| crate::tr!("等待设备响应超时，请轻动设备唤醒后再试"))?;
        self.receive(packet[0], remaining.as_millis().max(1) as u32)
    }
}

impl Drop for FeatureChannel {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}
