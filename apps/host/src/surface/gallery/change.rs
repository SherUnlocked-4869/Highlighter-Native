//! One overlapped directory read per active catalog. The OS buffers changes
//! between reads. No polling timer, callback, or dedicated worker is needed.
use super::*;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_INCOMPLETE, ERROR_OPERATION_ABORTED},
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED,
        FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_READ_ATTRIBUTES,
        ReadDirectoryChangesW,
    },
    System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
};

pub(super) struct Watch {
    file: fs::File,
}
impl Watch {
    pub(super) fn start(path: &Path, id: Identity) -> io::Result<Self> {
        let file = fs::File::options()
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OVERLAPPED,
            )
            .open(path)?;
        if id.index == 0 || Identity::read(&file, true)?.1 != id {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut watch = Self { file };
        watch.drain()?;
        Ok(watch)
    }

    // Windows queues notifications on the directory handle from the first
    // call until close. Do not leave a read owned by a short-lived capture
    // writer: Windows cancels that operation when the issuing thread exits.
    fn read(&self, data: &mut [u32]) -> io::Result<Option<usize>> {
        let mut op = OVERLAPPED::default();
        let handle = self.file.as_raw_handle();
        let mut len = 0;
        // SAFETY: no callbacks. The DWORD-aligned buffer and OVERLAPPED
        // remain alive until completion, including after CancelIoEx.
        unsafe {
            if ReadDirectoryChangesW(
                handle,
                data.as_mut_ptr().cast(),
                size_of_val(data) as u32,
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                std::ptr::null_mut(),
                &raw mut op,
                None,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if GetOverlappedResult(handle, &raw const op, &mut len, 0) == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_IO_INCOMPLETE as i32) {
                    return Err(error);
                }
                let canceled = CancelIoEx(handle, &raw const op) != 0;
                if GetOverlappedResult(handle, &raw const op, &mut len, 1) == 0 {
                    let error = io::Error::last_os_error();
                    if canceled && error.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) {
                        return Ok(None);
                    }
                    return Err(error);
                }
            }
        }
        if len == 0 || len as usize > size_of_val(data) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some(len as usize))
    }

    pub(super) fn drain(&mut self) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        let mut data = vec![0u32; 16 * 1024];
        for _ in 0..8 {
            let Some(len) = self.read(&mut data)? else {
                return Ok(names);
            };
            let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), len) };
            parse(bytes, &mut names)?;
        }
        Err(io::ErrorKind::Interrupted.into())
    }
}
fn parse(mut data: &[u8], names: &mut Vec<String>) -> io::Result<()> {
    let invalid = io::ErrorKind::InvalidData;
    loop {
        let header = data.get(..12).ok_or(invalid)?;
        let next = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        if len == 0 || len % 2 != 0 || (next != 0 && next < 12 + len) {
            return Err(invalid.into());
        }
        let name = data.get(12..12 + len).ok_or(invalid)?;
        let wide: Vec<_> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let name = String::from_utf16(&wide).map_err(|_| invalid)?;
        // A filesystem may report the short alias instead of the long name.
        if name.contains('~') {
            return Err(invalid.into());
        }
        names.push(name);
        if next == 0 {
            return Ok(());
        }
        data = data.get(next..).ok_or(invalid)?;
    }
}

#[cfg(test)]
#[test]
fn broken_notification_is_a_gap() {
    for bad in [&[][..], &[0; 12], &[0; 11], &[1; 16]] {
        assert!(parse(bad, &mut Vec::new()).is_err());
    }
}
