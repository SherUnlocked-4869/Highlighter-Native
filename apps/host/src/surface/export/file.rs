use super::*;
use crate::file_identity::Identity;
use std::{
    fs::OpenOptions,
    io::{self, BufWriter},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::UI::Controls::Dialogs::*;

pub(super) fn choose(hwnd: HWND, pdf: bool) -> Result<Option<PathBuf>, &'static str> {
    choose_format(hwnd, if pdf { "pdf" } else { "png" })
}
pub(crate) fn choose_format(hwnd: HWND, ext: &str) -> Result<Option<PathBuf>, &'static str> {
    choose_named(hwnd, ext, false)
}
pub(in crate::surface) fn choose_named(
    hwnd: HWND,
    ext: &str,
    long: bool,
) -> Result<Option<PathBuf>, &'static str> {
    let mut path = vec![0u16; 32768];
    let mut local = SYSTEMTIME::default();
    unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local);
    }
    let name = if ext == "zip" {
        wide(&format!(
            "Highlighter-Diagnostics-{:04}-{:02}-{:02}.zip",
            local.wYear, local.wMonth, local.wDay
        ))
    } else if matches!(ext, "md" | "html") {
        wide(&format!("Highlighter_convert.{ext}"))
    } else {
        wide(&format!(
            "{}.{ext}",
            crate::settings::output::file_stem(long)
        ))
    };
    path[..name.len()].copy_from_slice(&name);
    let (kind, title) = match ext {
        "pdf" => ("PDF 文档", "导出 PDF"),
        "xlsx" => ("Excel 工作簿", "保存表格"),
        "zip" => ("ZIP 诊断包", "导出 Highlighter 诊断包"),
        "md" => ("Markdown", "保存转换结果"),
        "html" => ("HTML", "保存转换结果"),
        _ => ("PNG 图片", "保存截图"),
    };
    let title = wide(tr(title));
    let kind = tr(kind);
    let suffix = wide(ext);
    let filter = wide(&format!("{kind} (*.{ext})\0*.{ext}\0"));
    let mut documents = [0u16; 260];
    // This only seeds the PNG picker. The user's final choice still wins,
    // and cancelling the dialog neither creates a folder nor changes settings.
    let capture_dir = if ext == "png" {
        crate::settings::output::preferred()
            .ok()
            .flatten()
            .map(|path| {
                path.as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>()
            })
    } else {
        None
    };
    let initial = if ext == "zip" {
        use windows_sys::Win32::UI::Shell::{
            CSIDL_FLAG_DONT_VERIFY, CSIDL_PERSONAL, SHGFP_TYPE_CURRENT, SHGetFolderPathW,
        };
        let code = unsafe {
            SHGetFolderPathW(
                hwnd,
                (CSIDL_PERSONAL | CSIDL_FLAG_DONT_VERIFY) as i32,
                null_mut(),
                SHGFP_TYPE_CURRENT as u32,
                documents.as_mut_ptr(),
            )
        };
        (code == 0).then_some(documents.as_ptr())
    } else {
        capture_dir.as_ref().map(|path| path.as_ptr())
    };
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as _,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: suffix.as_ptr(),
        lpstrTitle: title.as_ptr(),
        lpstrInitialDir: initial.unwrap_or(std::ptr::null()),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as _,
        Flags: OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe {
        if GetSaveFileNameW(&mut dialog) == 0 {
            return if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err("无法打开保存对话框")
            };
        }
    }
    let end = path.iter().position(|&n| n == 0).ok_or("无效的文件名")?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    if !path
        .extension()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(ext))
    {
        return Err(match ext {
            "pdf" => "请使用 .pdf 扩展名",
            "xlsx" => "请使用 .xlsx 扩展名",
            "zip" => "请使用 .zip 扩展名",
            "md" => "请使用 .md 扩展名",
            "html" => "请使用 .html 扩展名",
            _ => "请使用 .png 扩展名",
        });
    }
    Ok(Some(path))
}

pub(super) fn write(image: &Snapshot, path: PathBuf, pdf: bool) -> Outcome {
    write_to(path, |output| {
        if pdf {
            pdf::encode(image, output)
        } else {
            save::encode_png(image, output)
        }
    })
}
pub(crate) fn write_to(
    path: PathBuf,
    encode: impl FnOnce(BufWriter<&fs::File>) -> std::io::Result<()>,
) -> Result<(), &'static str> {
    publish(path, true, encode)
}

pub(in crate::surface) fn publish(
    path: PathBuf,
    replace: bool,
    encode: impl FnOnce(BufWriter<&fs::File>) -> std::io::Result<()>,
) -> Result<(), &'static str> {
    stage(&path, encode, |temp| {
        install(temp, &path, replace).map_err(|_| SAVE_FAILED)
    })
}

const SAVE_FAILED: &str = "保存失败，请检查文件占用和目录权限";
const RESELECT: &str = "保存目标已变化或无法核对，请重新选择文件名";

/// Bind a single Save As choice to the destination seen when the picker
/// returned. Capture before expensive source validation, encoding or sync.
pub(in crate::surface) struct SelectedOutput<'a> {
    path: &'a Path,
    existing: Option<(u64, Identity)>,
}

impl<'a> SelectedOutput<'a> {
    pub(in crate::surface) fn capture(path: &'a Path) -> Result<Self, &'static str> {
        Ok(Self {
            path,
            existing: Self::version(path)?,
        })
    }

    fn version(path: &Path) -> Result<Option<(u64, Identity)>, &'static str> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        };
        let file = match OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(RESELECT),
        };
        let (length, id) = Identity::read(&file, false).map_err(|_| RESELECT)?;
        if id.index == 0 || id.changed == 0 {
            return Err(RESELECT);
        }
        Ok(Some((length, id)))
    }

    pub(in crate::surface) fn publish<E: From<&'static str>>(
        self,
        encode: impl FnOnce(BufWriter<&fs::File>) -> io::Result<()>,
        verify_sources: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        stage(self.path, encode, |temp| {
            // Two in-process exporters cannot both recheck the same old
            // file and then replace each other's result. Other processes
            // can still race the final OS rename after the identity check.
            static REPLACE: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = self
                .existing
                .map(|_| REPLACE.lock().unwrap_or_else(|e| e.into_inner()));
            // The old PNG may still be readable while another editor saves
            // a newer revision during the flush. Recheck after sync_all.
            verify_sources()?;
            if let Some(expected) = self.existing
                && Self::version(self.path)? != Some(expected)
            {
                return Err(E::from(RESELECT));
            }
            install(temp, self.path, self.existing.is_some()).map_err(|error| {
                E::from(if error.kind() == io::ErrorKind::AlreadyExists {
                    RESELECT
                } else {
                    SAVE_FAILED
                })
            })
        })
    }
}

fn install(temp: &Path, path: &Path, replace: bool) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    if replace {
        return fs::rename(temp, path);
    }
    // No overwrite approval for a new file or a numbered sibling.
    let utf16 = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    if unsafe { MoveFileW(utf16(temp).as_ptr(), utf16(path).as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn stage<E: From<&'static str>>(
    path: &Path,
    encode: impl FnOnce(BufWriter<&fs::File>) -> io::Result<()>,
    commit: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let parent = path.parent().ok_or("未选择保存位置")?;
    let temp = parent.join(format!(
        ".highlighter-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| "无法写入所选文件夹")?;
    let output = BufWriter::with_capacity(65536, &file);
    let result = encode(output).and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = result
        .map_err(|_| E::from(SAVE_FAILED))
        .and_then(|_| commit(&temp))
    {
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        crate::settings::output::remember(parent);
    }
    Ok(())
}
