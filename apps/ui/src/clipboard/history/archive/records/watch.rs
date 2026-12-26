//! A query-scoped witness for an immutable set of disk-backed originals.
//! One passive NT change notification, no polling thread or decrypted index.
//! Keep weak identities so a replaced backing cannot reuse its allocation.
use super::*;
use std::{
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    sync::Weak,
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FindCloseChangeNotification,
        FindFirstChangeNotificationW, GetFileInformationByHandle,
    },
    System::Threading::WaitForSingleObject,
};

pub(in crate::clipboard::history::archive) type Root = (u32, u32, u32);

// Hold the directory without delete sharing only during a commit. Checking
// its ID alone cannot prevent a rename between publishing the index and
// unlinking originals by name. Child files must remain writable.
pub(in crate::clipboard::history::archive) fn hold_for_save(root: &Path) -> io::Result<fs::File> {
    fs::File::options()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)
}

pub(in crate::clipboard::history::archive) fn identity(root: &Path) -> Option<Root> {
    let file = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return None;
    }
    Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

pub(in crate::clipboard) struct Watch {
    root: PathBuf,
    key: Root,
    event: usize,
    rows: Vec<(usize, Weak<Inner>)>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.event as _);
        }
    }
}

impl Watch {
    pub(in crate::clipboard::history::archive) fn directory(root: PathBuf) -> Option<Self> {
        let key = identity(&root)?;
        let wide = root
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        let event = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, flags) };
        if event == INVALID_HANDLE_VALUE || event.is_null() {
            return None;
        }
        Some(Self {
            root,
            key,
            event: event as usize,
            rows: Vec::new(),
        })
    }
    pub(in crate::clipboard) fn start(rows: &[(usize, Record)]) -> Option<Self> {
        let root = match &*rows.first()?.1.0.backing.lock().ok()? {
            Backing::Stored(path) => path.parent()?.to_owned(),
            Backing::Pending(_) => return None,
        };
        let mut watch = Self::directory(root)?;
        watch.rows.reserve_exact(rows.len());
        for (id, record) in rows {
            if record.failed()
                || !matches!(&*record.0.backing.lock().ok()?,Backing::Stored(p) if p.parent() == Some(&watch.root))
            {
                return None;
            }
            watch.rows.push((*id, Arc::downgrade(&record.0)));
        }
        Some(watch)
    }
    pub(in crate::clipboard) fn unchanged(&self) -> bool {
        identity(&self.root) == Some(self.key) && self.quiet()
    }
    // Safe in the final UI callback, with no file access.
    pub(in crate::clipboard) fn quiet(&self) -> bool {
        unsafe { WaitForSingleObject(self.event as _, 0) == WAIT_TIMEOUT }
    }
    pub(in crate::clipboard) fn accepts(&self, rows: &[(usize, Record)]) -> bool {
        self.rows.len() == rows.len()
            && self.rows.iter().zip(rows).all(|((old, weak), (id, r))| {
                old == id && std::ptr::eq(weak.as_ptr(), Arc::as_ptr(&r.0)) && !r.failed()
            })
            && self.unchanged()
    }
}
