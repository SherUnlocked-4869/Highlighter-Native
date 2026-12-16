//! User-selected image export folder and the last successful PNG save-as.
//! Both are independent of the managed screenshot history directory.
use crate::preferences;
use std::path::{Component, PathBuf, Prefix};

const KEY: &str = "ScreenshotExportDirectory";
const LAST: &str = "LastScreenshotDirectory";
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

fn load(key: &str) -> Result<Option<PathBuf>, &'static str> {
    let Some(data) =
        preferences::binary(key, MAX_UNITS * 3).map_err(|_| "无法读取截图导出目录，请重新设置")?
    else {
        return Ok(None);
    };
    parse(std::str::from_utf8(&data).map_err(|_| "截图导出目录无效，请重新设置")?)
}

pub fn configured() -> Result<Option<PathBuf>, &'static str> {
    load(KEY)
}

pub fn preferred() -> Result<Option<PathBuf>, &'static str> {
    match load(LAST)? {
        Some(path) => Ok(Some(path)),
        None => configured(),
    }
}

// Only after a successful explicit PNG save. A cancelled dialog, history
// output, PDF, or automatic copy must never redirect subsequent saves.
pub(crate) fn remember(folder: &std::path::Path) {
    let Some(text) = folder.to_str() else {
        return;
    };
    if parse(text).is_ok() && preferred().ok().flatten().as_deref() != Some(folder) {
        let _ = preferences::set_binary(LAST, text.as_bytes());
    }
}

pub fn save(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    parse(value)?;
    // A new manual selection supersedes a previous Save As location.
    if !preferences::set_binary(LAST, &[]) || !preferences::set_binary(KEY, value.as_bytes()) {
        return Err("无法保存截图导出目录，请检查当前账户权限");
    }
    Ok(())
}

const NAME_TEMPLATE: &str = "ScreenshotNameTemplate";

pub fn template() -> String {
    preferences::binary(NAME_TEMPLATE, 1024)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

pub fn set_template(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    if value.len() > 1024 || value.chars().any(char::is_control) {
        return Err("模板过长或包含控制字符");
    }
    preferences::set_binary(NAME_TEMPLATE, value.as_bytes())
        .then_some(())
        .ok_or("无法保存文件命名模板")
}

fn label(date: &str, time: &str) -> String {
    let input = template();
    let mut text = String::new();
    let mut rest = input.as_str();
    while let Some((left, tail)) = rest.split_once('{') {
        text.push_str(left);
        let Some((token, right)) = tail.split_once('}') else {
            rest = tail;
            break;
        };
        match token {
            "app" => text.push_str("Highlighter"),
            "date" => text.push_str(date),
            "time" => text.push_str(time),
            "datetime" => text.push_str(&format!("{date}_{time}")),
            _ => {}
        }
        rest = right;
    }
    text.push_str(rest);
    let text = text.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "-");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trim = |c: char| matches!(c, ' ' | '.' | '-');
    let text = text.trim_matches(trim);
    let head = text
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            head.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        );
    let mut out = if reserved {
        String::from("_")
    } else {
        String::new()
    };
    let mut units = out.len();
    for c in text.chars() {
        units += c.len_utf16();
        if units > 100 {
            break;
        }
        out.push(c);
    }
    out.trim_end_matches(trim).to_owned()
}

// The original capture writer always uses UTC+8, including milliseconds.
// Keep the ownership prefix outside the user-editable name component.
pub(crate) fn file_stem(long: bool) -> String {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTime(&mut t) };
    let mut year = t.wYear;
    let mut month = t.wMonth;
    let mut day = t.wDay;
    let hour = t.wHour + 8;
    if hour >= 24 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 => 28 + u16::from(leap),
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        day += 1;
        if day > days {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
    }
    let date = format!("{year:04}-{month:02}-{day:02}");
    let time = format!(
        "{:02}-{:02}-{:02}-{:03}",
        hour % 24,
        t.wMinute,
        t.wSecond,
        t.wMilliseconds
    );
    let prefix = if long {
        "Highlighter_Long"
    } else {
        "Highlighter"
    };
    let mut name = format!("{prefix}_{date}_{time}");
    let extra = label(&date, &time);
    if !extra.is_empty() {
        name.push('_');
        name.push_str(&extra);
    }
    name
}
