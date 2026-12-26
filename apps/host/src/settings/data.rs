//! The host owns changes that require quiescent writers. A new location is
//! published only after all selected files have been copied and flushed.
use super::*;
pub mod backup;
pub mod clipboard_index;
mod profile;
use std::{
    ffi::OsString,
    io::Read,
    os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
    },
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

// The home child owns backup I/O. A host-only busy flag would miss it and
// would also leave a gap between accepting Setup and closing the child.
pub fn try_operation() -> Result<OwnedHandle, &'static str> {
    #[cfg(test)]
    return reserve(&format!("Local\\Highlighter.Test.Setup.{}", std::process::id()));
    #[cfg(not(test))]
    reserve("Local\\Highlighter.Native.DataOperation")
}

fn reserve(name: &str) -> Result<OwnedHandle, &'static str> {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    unsafe {
        // Object lifetime, not thread ownership, is the lock. It can be
        // handed to a worker and is also released if that process exits.
        let name = platform_win::wide(name);
        let handle = CreateMutexW(null_mut(), 0, name.as_ptr());
        if handle.is_null() {
            return Err("无法确认数据操作状态，请稍后重试。");
        }
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let guard = OwnedHandle::from_raw_handle(handle);
        if existed {
            return Err("正在处理数据或安装更新，请稍后重试。");
        }
        Ok(guard)
    }
}

#[test]
fn backup_and_setup_cannot_both_begin() {
    let name = format!("Local\\Highlighter.Test.Operation.{}", std::process::id());
    let backup = reserve(&name).unwrap();
    assert!(reserve(&name).is_err());
    std::thread::spawn(move || drop(backup)).join().unwrap();
    let setup = reserve(&name).unwrap();
    assert!(reserve(&name).is_err());
    drop(setup);
    assert!(reserve(&name).is_ok());
}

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
pub(crate) fn pending() -> bool {
    REQUEST
        .lock()
        .ok()
        .is_some_and(|request| {
            request
                .as_ref()
                .is_some_and(|(_, time, _)| time.elapsed() < Duration::from_secs(15))
        })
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
        crate::todo::FOLDER => name == crate::todo::FILE,
        "usage" => matches!(name, "usage.json" | "usage.json.bak" | "snapshots.json"),
        _ => false,
    }
}
// The restart carries only a presentation hint. It cannot authorize work
// and never contains a filesystem path or any settings data.
const RESULTS: [(&str, &str); 4] = [
    (
        "--after-data-error",
        "操作未完成，请检查当前设置和数据目录。",
    ),
    ("--after-data-move", "已切换软件数据目录，原目录已保留。"),
    ("--after-backup-restore", "已恢复备份。"),
    (
        "--after-settings-reset",
        "已恢复默认设置，数据目录和历史文件已保留。",
    ),
];
const RESULT_BASE: usize = 1 << 28;

pub(crate) fn startup_route() -> usize {
    std::env::args_os()
        .find_map(|arg| RESULTS.iter().position(|(flag, _)| arg == *flag))
        .map_or(0, |index| RESULT_BASE + index)
}

pub fn is_reset_result(route: usize) -> bool {
    RESULTS.get(route.wrapping_sub(RESULT_BASE)).is_some_and(|(flag, _)| *flag == "--after-settings-reset")
}

pub fn result_message(route: usize) -> Option<&'static str> {
    RESULTS.get(route.checked_sub(RESULT_BASE)?).map(|v| v.1)
}

pub(crate) fn finish(change: Change) -> &'static str {
    let (index, result) = match change {
        Change::Move(path) => (1, backup::migrate(&path)),
        Change::Restore(request) => (2, backup::restore(request)),
        Change::Reset => (3, profile::reset()),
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
        return RESULTS[0].0;
    }
    RESULTS[index].0
}
