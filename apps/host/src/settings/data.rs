//! The host owns changes that require quiescent writers. A new location is
//! published only after all selected files have been copied and flushed.
use super::*;
pub mod backup;
mod profile;
use std::{
    ffi::OsString,
    io::Read,
    os::windows::ffi::OsStringExt,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
const KEY: &str = "DataRoot";
const ACCESS: &str = "请选择空的本地文件夹，不能使用链接目录。";
const BROKEN: &str = "数据目录未切换。旧目录保留，请检查磁盘空间与权限。";
const LIMIT: usize = 65534;
pub(crate) const SIGNAL: u64 = 0xffff_fffe_0000_0000;
const RESTORE: usize = 1 << 31;
const RESTORE_LIMIT: usize = 256 * 1024;

pub(crate) enum Change {
    Move(PathBuf),
    Restore(backup::Restore),
    Reset,
}
static REQUEST: Mutex<Option<(u32, Instant, Change)>> = Mutex::new(None);

fn decode(bytes: &[u8]) -> io::Result<PathBuf> {
    if bytes.is_empty() || bytes.len() % 2 != 0 || bytes.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    let path = PathBuf::from(OsString::from_wide(&units));
    if units.contains(&0) || !path.is_absolute() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(path)
}
fn encode(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub(super) fn custom_root() -> io::Result<Option<PathBuf>> {
    let Some(bytes) = preferences::binary(KEY, LIMIT).map_err(|_| io::ErrorKind::InvalidData)?
    else {
        return Ok(None);
    };
    let path = decode(&bytes)?;
    // Missing drives and replaced folders must not silently redirect writes.
    if !directory(&path)? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(Some(path))
}
fn directory(path: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}
pub fn destination(path: &Path) -> Result<(), &'static str> {
    if crate::gallery::checked_local(path).is_err()
        || encode(path).len() > LIMIT
        || fs::read_dir(path).map_err(|_| ACCESS)?.next().is_some()
    {
        return Err(ACCESS);
    }
    let source = data_root().map_err(|_| BROKEN)?;
    let from = source
        .canonicalize()
        .unwrap_or(source)
        .to_string_lossy()
        .to_lowercase();
    let to = path
        .canonicalize()
        .map_err(|_| ACCESS)?
        .to_string_lossy()
        .to_lowercase();
    if Path::new(&to).starts_with(&from) || Path::new(&from).starts_with(&to) {
        return Err("请选择与当前数据目录相互独立的空文件夹。");
    }
    Ok(())
}

/// Only called by the main window after a confirmation. No registry flag can
/// trigger a reset on a later launch, and no path is accepted over WM_APP.
pub fn request_restart(folder: Option<&Path>) -> Result<(), &'static str> {
    let bytes = if let Some(path) = folder {
        destination(path)?;
        encode(path)
    } else {
        Vec::new()
    };
    send(&bytes, 0)
}
fn send(bytes: &[u8], tag: usize) -> Result<(), &'static str> {
    let mut out = io::stdout().lock();
    let signal = SIGNAL | (tag | bytes.len()) as u64;
    out.write_all(&signal.to_le_bytes())
        .and_then(|_| out.write_all(bytes))
        .and_then(|_| out.flush())
        .map_err(|_| "无法通知主进程，请稍后重试")
}
pub(crate) fn receive(pid: u32, size: usize, reader: &mut impl Read) -> io::Result<()> {
    let change = if size & RESTORE != 0 {
        let len = size & !RESTORE;
        if len == 0 || len > RESTORE_LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; len];
        reader.read_exact(&mut bytes)?;
        Change::Restore(serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?)
    } else if size > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    } else if size == 0 {
        Change::Reset
    } else {
        let mut bytes = vec![0; size];
        reader.read_exact(&mut bytes)?;
        Change::Move(decode(&bytes)?)
    };
    if let Ok(mut request) = REQUEST.lock() {
        *request = Some((pid, Instant::now(), change));
    }
    Ok(())
}
pub(crate) fn take() -> Option<Change> {
    let (pid, time, change) = REQUEST.lock().ok()?.take()?;
    (time.elapsed() < Duration::from_secs(15) && crate::home::owns(pid)).then_some(change)
}
fn keep(folder: &str, name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let hex = |n| stem.len() == n && stem.bytes().all(|c| c.is_ascii_hexdigit());
    match folder {
        "History-v1" => {
            matches!(
                name,
                "records.bin" | "pictures.bin" | "sources.bin" | "summaries.bin"
            ) || (hex(16) && matches!(ext, "dat" | "thumb"))
        }
        "Conversations-v1" => hex(32) && ext == "hln",
        "Captures-v1" => crate::gallery::managed_capture(name),
        _ => false,
    }
}
fn copy_file(source: &Path, dest: &Path) -> io::Result<()> {
    let mut input = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(source)?;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut output = fs::File::create_new(dest)?;
    if io::copy(&mut input, &mut output)? != meta.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    // Capture OCR indexes and the recent conversation list depend on this.
    output.set_modified(meta.modified()?)?;
    output.sync_all()
}
fn migrate(to: &Path) -> io::Result<()> {
    let root = data_root()?;
    ensure_directory(&root)?;
    for folder in ["Captures-v1", "Conversations-v1", "History-v1"] {
        let src = root.join(folder);
        if !src.try_exists()? {
            continue;
        }
        if !directory(&src)? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let dst = to.join(folder);
        fs::create_dir(&dst)?;
        for item in fs::read_dir(src)? {
            let item = item?;
            let name = item.file_name();
            if name.to_str().is_some_and(|n| keep(folder, n)) {
                copy_file(&item.path(), &dst.join(name))?;
            }
        }
    }
    if root.join("run.log").try_exists()? {
        copy_file(&root.join("run.log"), &to.join("run.log"))?;
    }
    if !preferences::set_binary(KEY, &encode(to)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
pub(crate) fn finish(change: Change) {
    let result = match change {
        Change::Move(path) => destination(&path).and_then(|_| migrate(&path).map_err(|_| BROKEN)),
        Change::Restore(request) => backup::restore(request),
        Change::Reset => profile::reset(),
    };
    if let Err(message) = result {
        unsafe {
            MessageBoxW(
                null_mut(),
                platform_win::wide(message).as_ptr(),
                w!("Highlighter Native"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}
