use super::*;
use std::{fs::OpenOptions, io::BufWriter, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::UI::Controls::Dialogs::*;

pub(super) fn choose(hwnd: HWND, pdf: bool) -> Result<Option<PathBuf>, &'static str> {
    let mut path = vec![0u16; 32768];
    let ext = if pdf { "pdf" } else { "png" };
    let mut local = SYSTEMTIME::default();
    unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local);
    }
    let name = wide(&format!(
        "Highlighter-{:04}{:02}{:02}-{:02}{:02}{:02}.{ext}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    ));
    path[..name.len()].copy_from_slice(&name);
    let filter = wide(if pdf {
        "PDF 文档 (*.pdf)\0*.pdf\0"
    } else {
        "PNG 图片 (*.png)\0*.png\0"
    });
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as _,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: if pdf { w!("pdf") } else { w!("png") },
        lpstrTitle: if pdf {
            w!("导出 PDF")
        } else {
            w!("保存截图")
        },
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
        return Err(if pdf {
            "请使用 .pdf 扩展名"
        } else {
            "请使用 .png 扩展名"
        });
    }
    Ok(Some(path))
}

pub(super) fn write(image: Snapshot, path: PathBuf, pdf: bool) -> Outcome {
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
    let result = if pdf {
        pdf::encode(&image, output)
    } else {
        save::encode_png(&image, output)
    }
    .and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() || fs::rename(&temp, &path).is_err() {
        let _ = fs::remove_file(temp);
        return Err("保存失败，请检查文件占用和目录权限");
    }
    Ok(())
}
