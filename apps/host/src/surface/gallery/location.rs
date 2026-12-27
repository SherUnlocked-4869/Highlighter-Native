//! A custom folder may already contain arbitrary images, including copies of
//! exported Native captures. Only filenames in its own namespace are managed.
use super::*;
use std::path::{Component, Prefix};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

const KEY: &str = "ScreenshotHistoryDirectory";
const MARKER: &str = ".highlighter-native-captures-v1";
const LIMIT: usize = 65_534;
const ACCESS: &str = "请选择可读写的本地文件夹，不能使用链接或原版 Highlighter 目录";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) path: PathBuf,
    pub(super) prefix: String,
}

pub(super) fn custom() -> io::Result<Option<PathBuf>> {
    let Some(bytes) = preferences::binary(KEY, LIMIT).map_err(|_| io::ErrorKind::InvalidData)?
    else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    let value = std::str::from_utf8(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Some(normalize(value)?))
}

fn default_path() -> io::Result<PathBuf> {
    Ok(crate::settings::data_root()?.join("Captures-v1"))
}

pub fn history_directory() -> Option<PathBuf> {
    custom().ok()?.or_else(|| default_path().ok())
}

fn normalize(value: &str) -> io::Result<PathBuf> {
    let path = Path::new(value.strip_prefix(r"\\?\").unwrap_or(value));
    let mut parts = path.components();
    if value.len() > LIMIT
        || !path.is_absolute()
        || path.parent().is_none()
        || !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        || !matches!(parts.next(), Some(Component::RootDir))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let name = name.to_str().ok_or(io::ErrorKind::InvalidInput)?;
        if name.ends_with([' ', '.'])
            || name
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
            || name.eq_ignore_ascii_case("Highlighter")
            || name.eq_ignore_ascii_case("highlighter-snowshot")
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(path.components().collect())
}

#[test]
fn managed_folders_exclude_original_app_roots_and_descendants() {
    for value in [
        r"C:\Highlighter",
        r"D:\Apps\HIGHlighter\images",
        r"\\?\D:\AppData\Highlighter-Snowshot\images",
        r"C:/Apps/highlighter/cache",
    ] {
        assert_eq!(
            normalize(value).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "{value}"
        );
    }
    assert!(normalize(r"D:\Apps\Highlighter-Native\images").is_ok());
    assert!(normalize(r"\\?\D:\Apps\Highlighter Native").is_ok());
}

fn check_folder(path: &Path, create: bool) -> io::Result<()> {
    if create
        && let Err(e) = fs::create_dir(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn local(path: &Path, create: bool) -> io::Result<()> {
    let chain: Vec<_> = path.ancestors().collect();
    let drive = chain
        .last()
        .and_then(|p| p.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    // DRIVE_REMOVABLE or DRIVE_FIXED. Never send history to mapped shares.
    if !matches!(
        unsafe { GetDriveTypeW(platform_win::wide(drive).as_ptr()) },
        2 | 3
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut checked = false;
    for dir in chain.into_iter().rev().skip(1) {
        if create && !checked && !dir.try_exists()? {
            // Resolve short-name aliases before creating anything in a
            // user-selected parent. The drive root alone needs no lookup.
            if let Some(parent) = dir.parent().filter(|p| p.parent().is_some()) {
                validate_resolved(parent)?;
            }
            checked = true;
        }
        check_folder(dir, create)?;
    }
    if create && !checked {
        validate_resolved(path)?;
    }
    Ok(())
}

fn validate_resolved(path: &Path) -> io::Result<()> {
    let resolved = path.canonicalize()?;
    normalize(resolved.to_str().ok_or(io::ErrorKind::InvalidData)?)?;
    Ok(())
}

pub(crate) fn checked_local(path: &Path) -> io::Result<PathBuf> {
    let path = normalize(path.to_str().ok_or(io::ErrorKind::InvalidData)?)?;
    local(&path, false)?;
    validate_resolved(&path)?;
    Ok(path)
}

pub(super) fn external_library(path: &Path) -> io::Result<(PathBuf, String)> {
    let path = checked_local(path)?;
    let prefix = namespace(&path)?;
    Ok((path, prefix))
}

fn namespace(path: &Path) -> io::Result<String> {
    let data = bounded(&path.join(MARKER), 32).ok_or(io::ErrorKind::InvalidData)?;
    if data.len() != 32 || !data.iter().all(u8::is_ascii_hexdigit) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(format!("HN2-{}-", String::from_utf8_lossy(&data)))
}

pub fn set_history_directory(path: &str) -> Result<(), &'static str> {
    let input = path.trim();
    if input.is_empty() {
        return Err("截图历史存储目录不能为空");
    }
    let path = normalize(input).map_err(|_| ACCESS)?;
    let value = path.to_str().ok_or(ACCESS)?;
    let default = default_path().map_err(|_| "无法读取默认历史目录")?;
    let raw_default = default.to_string_lossy();
    let setting =
        if value.eq_ignore_ascii_case(raw_default.strip_prefix(r"\\?\").unwrap_or(&raw_default)) {
            check_folder(default.parent().ok_or(ACCESS)?, true).map_err(|_| ACCESS)?;
            check_folder(&default, true).map_err(|_| ACCESS)?;
            ""
        } else {
            local(&path, true).map_err(|_| ACCESS)?;
            let marker = path.join(MARKER);
            match fs::File::create_new(&marker) {
                Ok(mut file) => {
                    let stamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default();
                    if write!(file, "{:032x}", stamp.as_nanos())
                        .and_then(|_| file.sync_all())
                        .is_err()
                    {
                        drop(file);
                        let _ = fs::remove_file(marker);
                        return Err(ACCESS);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    namespace(&path).map_err(|_| "此目录的截图历史标记无效，请选择其他目录")?;
                }
                Err(_) => return Err(ACCESS),
            }
            value
        };
    preferences::set_binary(KEY, setting.as_bytes())
        .then_some(())
        .ok_or("未能保存截图历史目录，原目录保持不变")
}

pub(super) fn directory(create: bool) -> io::Result<Folder> {
    #[cfg(test)]
    if let Some(path) = tests::ROOT.with_borrow(Clone::clone) {
        return Ok(Folder {
            path,
            prefix: "HN1-".into(),
        });
    }
    if let Some(path) = custom()? {
        // Only an explicit folder change can initialize a new location. Never
        // fall back or claim a replacement drive after a move or disconnect.
        local(&path, false).map_err(|_| io::ErrorKind::PermissionDenied)?;
        let prefix = namespace(&path)?;
        return Ok(Folder { path, prefix });
    }
    let path = default_path()?;
    check_folder(path.parent().ok_or(io::ErrorKind::InvalidData)?, create)?;
    check_folder(&path, create)?;
    Ok(Folder {
        path,
        prefix: "HN1-".into(),
    })
}
