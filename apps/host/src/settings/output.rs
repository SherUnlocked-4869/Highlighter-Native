//! Only the user-selected image export folder. Empty means the existing
//! Screenshots default; selecting a folder never relocates capture history.
use crate::preferences;
use std::path::{Component, PathBuf, Prefix};

const KEY: &str = "ScreenshotExportDirectory";
const MAX_UNITS: usize = 32_766;

fn parse(text: &str) -> Result<Option<PathBuf>, &'static str> {
    let value = text.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.encode_utf16().count() > MAX_UNITS || value.chars().any(char::is_control) {
        return Err("截图导出目录过长或包含无效字符");
    }
    let path = PathBuf::from(value);
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err("请输入完整的截图导出目录");
    };
    if !path.is_absolute()
        || !matches!(
            prefix.kind(),
            Prefix::Disk(_) | Prefix::UNC(..) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(..)
        )
    {
        return Err("请输入完整的截图导出目录");
    }
    for component in components {
        if let Component::Normal(part) = component
            && part
                .to_string_lossy()
                .contains([':', '*', '?', '"', '<', '>', '|'])
        {
            return Err("截图导出目录包含无效字符");
        }
    }
    Ok(Some(path))
}

pub fn configured() -> Result<Option<PathBuf>, &'static str> {
    let Some(data) =
        preferences::binary(KEY, MAX_UNITS * 3).map_err(|_| "无法读取截图导出目录，请重新设置")?
    else {
        return Ok(None);
    };
    parse(std::str::from_utf8(&data).map_err(|_| "截图导出目录无效，请重新设置")?)
}

pub fn save(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    parse(value)?;
    if !preferences::set_binary(KEY, value.as_bytes()) {
        return Err("无法保存截图导出目录，请检查当前账户权限");
    }
    Ok(())
}
