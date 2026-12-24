use super::*;
pub(super) use crate::file_identity::Identity;
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};

pub(super) fn stamp(path: &Path) -> io::Result<(u64, Identity)> {
    #[cfg(test)]
    tests::PROBES.update(|n| n + 1);
    let file = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    Identity::read(&file, false)
}
