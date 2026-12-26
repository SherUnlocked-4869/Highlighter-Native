use std::{fs, os::windows::fs::MetadataExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW};

fn valid_component(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*/".contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|tail| tail.chars().count() == 1 && "0123456789¹²³".contains(tail))
    })
}

fn disk_file(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && value[3..].split('\\').all(valid_component)
        && value.encode_utf16().count() <= 32_767
}

/// Neither shell namespace objects, UNC/mapped network paths, DOS devices
/// nor paths reached through a reparse point are local file references.
pub fn local_file(value: &str) -> Result<(), &'static str> {
    const GONE: &str = "文件已移动、删除或无法访问";
    const UNSUPPORTED: &str = "仅支持本地磁盘上的普通文件";
    if !disk_file(value)
        || !matches!(
            unsafe { GetDriveTypeW(platform_win::wide(&value[..3]).as_ptr()) },
            2 | 3
        )
    {
        return Err(UNSUPPORTED);
    }
    let path = Path::new(value);
    for part in path
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .skip(1)
    {
        let meta = fs::symlink_metadata(part).map_err(|_| GONE)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(UNSUPPORTED);
        }
        if (part == path && !meta.is_file()) || (part != path && !meta.is_dir()) {
            return Err(GONE);
        }
    }
    Ok(())
}

#[test]
fn excludes_non_file_targets_lexically_before_access() {
    assert!(disk_file(r"D:\工作 资料\待复核 & 验收.docx"));
    for path in [
        "",
        "relative.txt",
        r"C:",
        r"C:\",
        r"\\host\share\doc",
        r"\\?\C:\doc",
        r"\\.\pipe\name",
        r"C:\..\outside",
        r"C:\dir\.\item",
        r"C:\dir\\item",
        r"C:\dir\file:secret",
        r"C:\dir\file. ",
        r"C:\nul.txt",
        r"C:\com2",
        r"C:\lpt².csv",
        r"D:\con",
        r"D:\aux.jpg",
        "https://example.test",
        "shell:Downloads",
        "C:\\unsafe\0name",
        "C:/some/path",
    ] {
        assert!(!disk_file(path), "{path:?}");
    }
}
