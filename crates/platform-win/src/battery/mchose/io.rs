//! One outstanding operation per private handle. The only outgoing reports
//! are the fixed status queries constructed by the matching protocol.
use std::{fs::File, os::windows::io::AsRawHandle, ptr::null_mut, time::Instant};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_PENDING, GetLastError},
    Storage::FileSystem::{ReadFile, WriteFile},
    System::IO::*,
};

// hidclass.h: FILE_DEVICE_KEYBOARD, function 100, METHOD_IN_DIRECT / OUT_DIRECT.
const SET_FEATURE: u32 = 0x000b_0191;
const GET_FEATURE: u32 = 0x000b_0192;

pub(super) struct Channel {
    pub file: File,
    pub input: usize,
    pub output: usize,
    pub deadline: Instant,
}

impl Channel {
    fn transfer(&self, start: impl FnOnce(*mut OVERLAPPED, *mut u32) -> i32) -> Option<usize> {
        let file = self.file.as_raw_handle();
        let mut op = OVERLAPPED::default();
        let mut count = 0;
        if Instant::now() >= self.deadline {
            return None;
        }
        if start(&mut op, &mut count) == 0 {
            if unsafe { GetLastError() } != ERROR_IO_PENDING {
                return None;
            }
            let ms = self
                .deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32;
            if unsafe { GetOverlappedResultEx(file, &op, &mut count, ms, 0) } == 0 {
                // Cancellation is asynchronous. Keep the buffer, file and
                // OVERLAPPED alive until the kernel has finished using them.
                unsafe {
                    CancelIoEx(file, &op);
                    GetOverlappedResult(file, &op, &mut count, 1);
                }
                return None;
            }
        }
        (Instant::now() <= self.deadline).then_some(count as usize)
    }

    pub fn exchange<T>(&self, prefix: &[u8], parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        let mut output = vec![0; self.output];
        output.get_mut(..prefix.len())?.copy_from_slice(prefix);
        let file = self.file.as_raw_handle();
        let sent = self.transfer(|op, n| unsafe {
            WriteFile(file, output.as_ptr(), self.output as u32, n, op)
        })?;
        if sent != self.output {
            return None;
        }
        self.listen(&output, parse)
    }

    fn listen<T>(&self, output: &[u8], parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        let file = self.file.as_raw_handle();
        let mut input = vec![0; self.input];
        for _ in 0..12 {
            let len = self.transfer(|op, n| unsafe {
                ReadFile(file, input.as_mut_ptr(), self.input as u32, n, op)
            })?;
            if len == self.input
                && input != output
                && let Some(value) = parse(&input)
            {
                return Some(value);
            }
        }
        None
    }

    pub fn feature(&self, request: &[u8], pause_ms: Option<u64>) -> Option<Vec<u8>> {
        let file = self.file.as_raw_handle();
        self.transfer(|op, n| unsafe {
            DeviceIoControl(
                file,
                SET_FEATURE,
                request.as_ptr().cast(),
                request.len() as u32,
                null_mut(),
                0,
                n,
                op,
            )
        })?;
        if let Some(ms) = pause_ms {
            let pause = std::time::Duration::from_millis(ms);
            if self.deadline.saturating_duration_since(Instant::now()) <= pause {
                return None;
            }
            std::thread::sleep(pause);
        } else {
            // A5 V2 signals that its feature reply is ready via report 13.
            self.listen(request, |r| (r[0] == 0x13 && r[2] == 0xf9).then_some(()))?;
        }
        let mut response = vec![0u8; request.len()];
        response[0] = request[0];
        let data = response.as_mut_ptr().cast();
        let size = response.len() as u32;
        let len = self.transfer(|op, n| unsafe {
            DeviceIoControl(file, GET_FEATURE, data, size, data, size, n, op)
        })?;
        response.truncate(len);
        (len <= request.len() && response != request).then_some(response)
    }
}
