//! Size and mtime alone can match after a same-name restore. Bind an item to
//! the actual file, including the NTFS change time for in-place rewrites.
use super::*;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileBasicInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Identity {
    pub volume: u32,
    pub index: u64,
    pub modified: u64,
    pub changed: i64,
}

impl Identity {
    pub(super) fn read(file: &fs::File, directory: bool) -> io::Result<(u64, Self)> {
        let handle = file.as_raw_handle();
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let mut basic = FILE_BASIC_INFO::default();
        if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0
            || unsafe {
                GetFileInformationByHandleEx(
                    handle,
                    FileBasicInfo,
                    (&raw mut basic).cast(),
                    size_of_val(&basic) as u32,
                )
            } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let join = |high: u32, low| (u64::from(high) << 32) | u64::from(low);
        Ok((
            join(info.nFileSizeHigh, info.nFileSizeLow),
            Self {
                volume: info.dwVolumeSerialNumber,
                index: join(info.nFileIndexHigh, info.nFileIndexLow),
                modified: basic.LastWriteTime as u64,
                changed: basic.ChangeTime,
            },
        ))
    }
    pub(super) fn directory(path: &Path) -> io::Result<Self> {
        let file = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        Self::read(&file, true).map(|(_, id)| id)
    }
}

pub(super) fn stamp(path: &Path) -> io::Result<(u64, Identity)> {
    #[cfg(test)]
    tests::PROBES.update(|n| n + 1);
    let file = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    Identity::read(&file, false)
}
