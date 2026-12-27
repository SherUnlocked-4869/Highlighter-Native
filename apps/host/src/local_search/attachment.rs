//! Read-only, in-process file references for the search panel. No staging
//! directory, file data read, directory watcher or persisted path.
use crate::{file_identity::Identity, todo::ingress::local_file};
use std::{
    fs,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
};

const UNAVAILABLE: &str = "仅支持可核对的本地普通文件";
const CHANGED: &str = "文件已变化，请刷新后重新暂存";
const BUSY: &str = "文件已变化、被占用或不可访问";

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileVersion(u64, Identity);

pub struct HandoffGuard {
    _file: fs::File,
}

fn inspect(path: &str, delivering: bool) -> Result<(FileVersion, fs::File), &'static str> {
    // Search decodes UTF-16 strictly. The separate attachment API still
    // rejects any ambiguous replacement character at its own boundary.
    if path.contains(char::REPLACEMENT_CHARACTER) {
        return Err(UNAVAILABLE);
    }
    local_file(path).map_err(|_| UNAVAILABLE)?;
    let flags = fs::symlink_metadata(path)
        .map_err(|_| BUSY)?
        .file_attributes();
    if flags & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0 {
        return Err(UNAVAILABLE);
    }
    let mut options = fs::OpenOptions::new();
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    if delivering {
        // Deny competing writes and renames only for the hand-off. Never
        // keep an open handle in a basket or in a retained OLE data object.
        options.read(true).share_mode(FILE_SHARE_READ);
    } else {
        options.access_mode(FILE_READ_ATTRIBUTES);
    }
    let file = options.open(path).map_err(|_| BUSY)?;
    let (bytes, id) = Identity::read(&file, false).map_err(|_| BUSY)?;
    if id.index == 0 || id.changed == 0 {
        return Err(UNAVAILABLE);
    }
    Ok((FileVersion(bytes, id), file))
}

impl FileVersion {
    pub fn capture(path: &str, size: u64, modified_at: u64) -> Result<Self, &'static str> {
        let (version, _) = inspect(path, false)?;
        if version.0 != size
            || (modified_at != 0
                && super::filetime_to_unix_ms(version.1.modified) != Some(modified_at))
        {
            return Err(CHANGED);
        }
        Ok(version)
    }

    pub fn check(self, path: &str) -> Result<HandoffGuard, &'static str> {
        let (actual, guard) = inspect(path, true)?;
        if self != actual {
            return Err(CHANGED);
        }
        Ok(HandoffGuard { _file: guard })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_targets_stop_before_file_access() {
        for path in [
            "",
            "relative",
            r"\\server\share\file",
            r"C:\NUL.txt",
            r"C:\..\x",
            "D:\\�.pdf",
        ] {
            assert!(inspect(path, false).is_err());
        }
    }

    #[test]
    fn an_identically_sized_replacement_is_not_the_file_the_user_staged() {
        // A fresh repository-local sample. No clipboard, Shell or user data.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let dir = root.join(format!(
            ".tmp-search-attachment-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("合成 合同.txt");
        let old = dir.join("原文件.txt");
        let target = path.to_str().unwrap();
        fs::write(&path, b"old").unwrap();
        assert!(matches!(FileVersion::capture(target, 2, 0), Err(CHANGED)));
        let original = FileVersion::capture(target, 3, 0).unwrap();
        {
            let _held = original.check(target).unwrap();
            assert!(fs::rename(&path, &old).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"old");
        }
        fs::rename(&path, &old).unwrap();
        assert!(original.check(target).is_err());
        fs::write(&path, b"new").unwrap();
        assert!(original.check(target).is_err());
        assert!(
            FileVersion::capture(target, 3, 0)
                .unwrap()
                .check(target)
                .is_ok()
        );
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_file(&path).unwrap();
        fs::remove_file(&old).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
