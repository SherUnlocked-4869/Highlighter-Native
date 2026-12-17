//! Main window appearance. Only the local path is saved, never the image.
use super::*;
use std::path::{Component, Prefix};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_CSS_BYTES: usize = 16 * 1024;
const LOCAL: &str = "请选择本地磁盘上的图片文件";
const FORMAT: &str = "请选择 PNG、JPG、WebP 或 BMP 图片";

fn text(key: &str, max: usize) -> Result<String, &'static str> {
    let bytes = preferences::binary(key, max)
        .map_err(|_| "无法读取外观设置")?
        .unwrap_or_default();
    String::from_utf8(bytes).map_err(|_| "外观设置已损坏，请重新设置")
}

pub fn path() -> Result<String, &'static str> {
    text("SkinPath", MAX_PATH_BYTES)
}

pub fn css() -> Result<String, &'static str> {
    text("CustomCss", MAX_CSS_BYTES)
}

pub fn opacity() -> u32 {
    preferences::get("SkinOpacity").unwrap_or(18).min(100)
}

pub fn set_opacity(percent: u32) -> bool {
    percent <= 100 && preferences::set("SkinOpacity", percent)
}

pub fn set_css(value: &str) -> bool {
    value.len() <= MAX_CSS_BYTES && preferences::set_binary("CustomCss", value.as_bytes())
}

pub fn set_path(value: &str) -> bool {
    value.len() <= MAX_PATH_BYTES && preferences::set_binary("SkinPath", value.as_bytes())
}

// The stored path is reopened on launch. Reject mapped drives, device paths,
// alternate data streams and reparse points before reading any pixels.
pub fn open_image(value: &str) -> Result<fs::File, &'static str> {
    if value.len() > MAX_PATH_BYTES || value.chars().any(char::is_control) {
        return Err("图片路径过长或包含无效字符");
    }
    let path = Path::new(value);
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
    {
        return Err(LOCAL);
    }
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(LOCAL)?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if name.contains([':', '*', '?', '"', '<', '>', '|'])
        || name.ends_with([' ', '.'])
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric))
    {
        return Err(LOCAL);
    }
    let ext = path
        .extension()
        .and_then(|p| p.to_str())
        .unwrap_or_default();
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "bmp"
    ) {
        return Err(FORMAT);
    }
    let parent = path.parent().ok_or(LOCAL)?;
    if parent.parent().is_some() {
        crate::gallery::checked_local(parent).map_err(|_| LOCAL)?;
    } else if !matches!(
        unsafe { GetDriveTypeW(platform_win::wide(parent.to_str().ok_or(LOCAL)?).as_ptr()) },
        2 | 3
    ) {
        return Err(LOCAL);
    }
    let file = fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| "无法打开皮肤图片，请检查文件路径和读取权限")?;
    let info = file.metadata().map_err(|_| LOCAL)?;
    if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(LOCAL);
    }
    if info.len() > 32 * 1024 * 1024 {
        return Err("皮肤图片不能超过 32 MiB");
    }
    Ok(file)
}
