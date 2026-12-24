//! A page may reuse data only when all three possible inputs still match.
use super::store::{BACKUP_FILE, DATA_FILE, SNAPSHOT_FILE, Store};
use crate::file_identity::Identity;
use std::{
    fs::File,
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[derive(Debug, PartialEq, Eq)]
pub struct StoreRevision {
    dir: PathBuf,
    ledger: (u64, Identity),
    backup: Option<(u64, Identity)>,
    snapshots: Option<(u64, Identity)>,
}

fn probe(path: &Path) -> io::Result<Option<(u64, Identity)>> {
    // Do not accept the pre-close timestamps of an in-place writer. Atomic
    // replacements are permitted and will have a different file identity.
    let file = match File::options()
        .read(true)
        .share_mode(FILE_SHARE_DELETE | FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let (len, file) = Identity::read(&file, false)?;
    if file.changed == 0 || file.index == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(Some((len, file)))
}

impl Store {
    /// Absence of an identity always forces the regular validated read.
    pub fn revision(&self) -> Option<StoreRevision> {
        let dir = self.dir();
        Some(StoreRevision {
            dir: dir.to_owned(),
            ledger: probe(&dir.join(DATA_FILE)).ok()??,
            backup: probe(&dir.join(BACKUP_FILE)).ok()?,
            snapshots: probe(&dir.join(SNAPSHOT_FILE)).ok()?,
        })
    }
}

impl StoreRevision {
    pub fn path_capacity(&self) -> usize {
        self.dir.capacity()
    }
}
