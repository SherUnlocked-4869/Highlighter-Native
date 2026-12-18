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
const SET_OUTPUT: u32 = 0x000b_0195;
const GET_FEATURE: u32 = 0x000b_0192;
const GET_INPUT: u32 = 0x000b_01a2;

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

    pub fn listen<T>(&self, output: &[u8], parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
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

    fn send_control(&self, code: u32, request: &[u8]) -> Option<()> {
        let file = self.file.as_raw_handle();
        self.transfer(|op, n| unsafe {
            DeviceIoControl(
                file,
                code,
                request.as_ptr().cast(),
                request.len() as u32,
                null_mut(),
                0,
                n,
                op,
            )
        })?;
        Some(())
    }

    pub fn control_output(&self, prefix: &[u8]) -> Option<()> {
        let mut packet = vec![0; self.output];
        packet.get_mut(..prefix.len())?.copy_from_slice(prefix);
        self.send_control(SET_OUTPUT, &packet)
    }

    pub fn pause(&self, ms: u64) -> Option<()> {
        let pause = std::time::Duration::from_millis(ms);
        if self.deadline.saturating_duration_since(Instant::now()) <= pause {
            return None;
        }
        std::thread::sleep(pause);
        Some(())
    }

    pub fn feature(&self, request: &[u8], pause_ms: Option<u64>) -> Option<Vec<u8>> {
        self.feature_reply(request, pause_ms, *request.first()?)
    }

    pub fn feature_reply(
        &self,
        request: &[u8],
        pause_ms: Option<u64>,
        response_id: u8,
    ) -> Option<Vec<u8>> {
        self.send_control(SET_FEATURE, request)?;
        if let Some(ms) = pause_ms {
            self.pause(ms)?;
        } else {
            // A5 V2 signals that its feature reply is ready via report 13.
            self.listen(request, |r| (r[0] == 0x13 && r[2] == 0xf9).then_some(()))?;
        }
        // Unnumbered feature reads may omit the leading zero on some
        // receivers. Their decoders must still validate the response header.
        self.raw_report(true, response_id, request.len())
            .filter(|r| {
                (response_id == 0 || r.first() == Some(&response_id)) && r.as_slice() != request
            })
    }

    pub fn report(&self, feature: bool, id: u8, len: usize) -> Option<Vec<u8>> {
        self.raw_report(feature, id, len)
            .filter(|r| r.first() == Some(&id))
    }

    // Some receivers replace the report ID byte with a status. Only their
    // model-specific decoder may interpret such a reply.
    pub fn raw_report(&self, feature: bool, id: u8, len: usize) -> Option<Vec<u8>> {
        if !(1..=1024).contains(&len) {
            return None;
        }
        let file = self.file.as_raw_handle();
        let mut response = vec![0u8; len];
        response[0] = id;
        let data = response.as_mut_ptr().cast();
        let size = response.len() as u32;
        let len = self.transfer(|op, n| unsafe {
            DeviceIoControl(
                file,
                if feature { GET_FEATURE } else { GET_INPUT },
                data,
                size,
                data,
                size,
                n,
                op,
            )
        })?;
        if len == 0 || len > response.len() {
            return None;
        }
        // HIDClass may exclude the reserved leading zero for unnumbered
        // reports from the byte count even though it is in the buffer.
        if !(id == 0 && response[0] == 0 && len + 1 == response.len()) {
            response.truncate(len);
        }
        Some(response)
    }
}
