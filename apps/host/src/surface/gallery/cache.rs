//! Disposable card previews only. Never use a cache file as an original or
//! include it in a backup. A hit needs no PNG rows and performs no writes.
use super::*;
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, SetFileAttributesW,
    },
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
};

mod budget;
mod codec;
#[cfg(test)]
mod tests;

const DIR: &str = ".highlighter-native-previews-v1";
const MAGIC: &[u8; 8] = b"HNTILE01";
const HEADER: usize = MAGIC.len() + revision::ITEM_ID + 16;
const OVERHEAD: usize = HEADER + 4;

fn header(item: &Item, w: u32, h: u32) -> Option<[u8; HEADER]> {
    let mut key = [0; HEADER];
    let mut out = key.as_mut_slice();
    out.write_all(MAGIC).ok()?;
    // Includes namespace, full revision ID, file ID, size and both timestamps.
    out.write_all(&item.identity()?).ok()?;
    for value in [item.width, item.height, w, h] {
        out.write_all(&value.to_le_bytes()).ok()?;
    }
    Some(key)
}

fn checksum(bytes: &[u8]) -> [u8; 4] {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum().to_le_bytes()
}

// Deny rename/delete of either directory while accessing a child. Never
// follow a junction planted inside a user-selected screenshot library.
fn pin(path: &Path) -> io::Result<fs::File> {
    let file = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    Identity::read(&file, true)?;
    Ok(file)
}

fn valid(prefix: &str, id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && id.strip_prefix(prefix).and_then(parse_id).is_some()
}

pub(super) fn read(item: &Item, w: u32, h: u32, cancelled: &impl Fn() -> bool) -> Option<Vec<u8>> {
    let key = header(item, w, h)?;
    let _root = pin(&item.folder.path).ok()?;
    let dir = item.folder.path.join(DIR);
    let _dir = pin(&dir).ok()?;
    let mut file = fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join(&item.id).with_extension("hnp"))
        .ok()?;
    let (len, _) = Identity::read(&file, false).ok()?;
    let size = usize::try_from(len).ok()?.checked_sub(OVERHEAD)?;
    if size == 0 || size > codec::MAX_PAYLOAD || cancelled() {
        return None;
    }
    let mut stored = [0; HEADER];
    file.read_exact(&mut stored).ok()?;
    if stored != key {
        return None;
    }
    let mut crc = [0; 4];
    file.read_exact(&mut crc).ok()?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes).ok()?;
    drop(file);
    if cancelled() || checksum(&bytes) != crc {
        return None;
    }
    let pixels = codec::decode(w, h, &bytes)?;
    item.original()?;
    (!cancelled()).then_some(pixels)
}

// The UI writes previews while the host can be trimming old captures.
// Hold this across final source validation and publication, or across
// cleanup and PNG deletion. Never wait behind image decoding or encoding.
pub(super) struct Mutation {
    mutex: HANDLE,
    _root: fs::File,
}

impl Drop for Mutation {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
        }
    }
}

fn mutation(root: &Path, timeout: u32) -> io::Result<Mutation> {
    let file = pin(root)?;
    let (_, id) = Identity::read(&file, true)?;
    let name = platform_win::wide(&format!(
        "Global\\Highlighter.Native.Tiles.{}.{}",
        id.volume, id.index
    ));
    let mutex = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    let wait = unsafe { WaitForSingleObject(mutex, timeout) };
    if !matches!(wait, WAIT_OBJECT_0 | WAIT_ABANDONED) {
        unsafe { CloseHandle(mutex) };
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Mutation { mutex, _root: file })
}

pub(super) fn store(
    item: &Item,
    w: u32,
    h: u32,
    pixels: &mut [u8],
    cancelled: &impl Fn() -> bool,
) -> Option<()> {
    if cancelled() || !valid(&item.folder.prefix, &item.id) {
        return None;
    }
    let bytes = codec::encode(w, h, pixels)?;
    if cancelled() {
        return None;
    }
    let crc = checksum(&bytes);
    let _write = mutation(&item.folder.path, 0).ok()?;
    let key = header(item, w, h)?;
    let path = item.folder.path.join(DIR);
    let created = match fs::create_dir(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(_) => return None,
    };
    let dir = pin(&path).ok()?;
    if created {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    }
    budget::publish(item, &dir, OVERHEAD + bytes.len(), cancelled, |file| {
        file.write_all(&key)?;
        file.write_all(&crc)?;
        file.write_all(&bytes)
    })
    .ok()
}

fn unlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {
            fs::remove_file(path)
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

// Delete disposable data first. If a preview is locked, keep the original
// and report the failure. A failed PNG delete can regenerate its preview.
pub(super) fn purge<'a>(
    root: &Path,
    prefix: &str,
    ids: impl IntoIterator<Item = &'a str>,
) -> io::Result<Mutation> {
    let guard = mutation(root, 250)?;
    let dir = root.join(DIR);
    let _pin = match pin(&dir) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(guard),
        // A colliding file or a junction is never our cache directory.
        Err(_)
            if fs::symlink_metadata(&dir).is_ok_and(|m| {
                !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            }) =>
        {
            return Ok(guard);
        }
        Err(e) => return Err(e),
    };
    for id in ids {
        if valid(prefix, id) {
            unlink(&dir.join(id).with_extension("hnp"))?;
        }
    }
    Ok(guard)
}

pub(super) use budget::prune;
