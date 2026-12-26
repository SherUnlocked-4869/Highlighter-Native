//! Size and mtime alone can match after a same-name restore. Bind an item to
//! the actual file, including the NTFS change time for in-place rewrites.
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::{fs, io, path::Path};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileBasicInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Identity {
    pub volume: u32,
    pub index: u64,
    pub modified: u64,
    pub changed: i64,
}

impl Identity {
    /// An opaque reference for a user-selected, existing media file. Never
    /// persist its absolute path, device serial or file handle in the task.
    pub(crate) fn anchor(self, id: &str, bytes: u64) -> Result<String, &'static str> {
        if id.is_empty()
            || id.len() > 192
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err("来源编号无效，请刷新后重试");
        }
        let mut hash = crate::sha256::Sha256::new()?;
        hash.update(&self.volume.to_le_bytes())?;
        hash.update(&self.index.to_le_bytes())?;
        hash.update(&self.modified.to_le_bytes())?;
        hash.update(&self.changed.to_le_bytes())?;
        hash.update(&bytes.to_le_bytes())?;
        hash.update(id.as_bytes())?;
        let stamp: String = hash.finish()?.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("{id}|{stamp}"))
    }

    pub(crate) fn read(file: &fs::File, directory: bool) -> io::Result<(u64, Self)> {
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
    pub(crate) fn directory(path: &Path) -> io::Result<Self> {
        let file = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        Self::read(&file, true).map(|(_, id)| id)
    }
}
