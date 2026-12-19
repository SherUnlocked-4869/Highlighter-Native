//! An explicit, local snapshot. Only fixed application files are statted.
//! No directory enumeration, file contents, user/device IDs, paths or process data.
use crate::{build_id, surface::export::file, table};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::SystemInformation::OSVERSIONINFOW,
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::MONITORINFOF_PRIMARY,
    },
};

const NAME: &str = "Highlighter Native";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const ARCH: &str = std::env::consts::ARCH;
const MAX_DISPLAYS: usize = 32;
const INVALID: &str = "诊断信息无效，请重新预览";
const SCHEMA: u8 = 2;
const README: &str = "Highlighter Native 本地诊断包\r\n\r\nsummary.json 仅包含应用版本、构建编号与源码版本状态、系统版本、屏幕尺寸和缩放比例、程序组件及运行日志大小。unknown 或空值表示来源未知、未找到或无法读取。\r\n不含日志正文、崩溃转储、配置、凭据或用户内容。软件不会自动上传诊断包。\r\n";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Build {
    number: String,
    revision: Option<u16>,
    source_commit: String,
    source_state: String,
}

impl Build {
    fn current() -> Self {
        let id = build_id::current();
        Self {
            number: id.number.into(),
            revision: (id.revision != 0).then_some(id.revision),
            source_commit: id.commit.into(),
            source_state: id.state.into(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    schema_version: u8,
    application: String,
    version: String,
    build: Build,
    architecture: String,
    windows: Option<Release>,
    displays: Vec<Display>,
    component_bytes: Components,
    run_log_bytes: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    major: u32,
    minor: u32,
    build: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Display {
    primary: bool,
    width_px: i32,
    height_px: i32,
    scale_percent: Option<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Components {
    host: Option<u64>,
    interface: Option<u64>,
    selection_toolbar: Option<u64>,
}

fn release() -> Option<Release> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    (unsafe { RtlGetVersion(&mut info) } >= 0).then_some(Release {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
    })
}

unsafe extern "system" fn display(monitor: HMONITOR, _: HDC, _: *mut RECT, context: LPARAM) -> i32 {
    // EnumDisplayMonitors invokes the callback synchronously and does not
    // retain this reference. Never report a device name, ID or desktop origin.
    let screens = unsafe { &mut *(context as *mut Vec<Display>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        let (mut x, mut y) = (0, 0);
        let ok = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        screens.push(Display {
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            width_px: info.rcMonitor.right.saturating_sub(info.rcMonitor.left),
            height_px: info.rcMonitor.bottom.saturating_sub(info.rcMonitor.top),
            scale_percent: (ok >= 0 && x > 0)
                .then_some((x.saturating_mul(100).saturating_add(48)) / 96),
        });
    }
    i32::from(screens.len() < MAX_DISPLAYS)
}

fn size(dir: Option<&Path>, name: &'static str) -> Option<u64> {
    let dir = dir?;
    let folder = fs::symlink_metadata(dir).ok()?;
    if !folder.is_dir() || folder.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let meta = fs::symlink_metadata(dir.join(name)).ok()?;
    (meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        .then_some(meta.len())
}

pub fn preview() -> String {
    let mut displays = Vec::<Display>::with_capacity(MAX_DISPLAYS);
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(display),
            (&mut displays as *mut Vec<Display>) as LPARAM,
        );
    }
    let exe = std::env::current_exe().ok();
    let dir = exe.as_deref().and_then(Path::parent);
    let report = Report {
        schema_version: SCHEMA,
        application: NAME.into(),
        version: VERSION.into(),
        build: Build::current(),
        architecture: ARCH.into(),
        windows: release(),
        displays,
        component_bytes: Components {
            host: size(dir, "highlighter-host.exe"),
            interface: size(dir, "highlighter-native.exe"),
            selection_toolbar: size(dir, "selection-toolbar.exe"),
        },
        run_log_bytes: size(super::data_root().ok().as_deref(), "run.log"),
    };
    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
}

pub fn export(owner: isize, report: &str) -> Result<bool, &'static str> {
    // Export exactly the preview. The export button also works before the
    // first preview. Never let an arbitrary string become an archive member.
    let fresh;
    let source = if report.trim().is_empty() {
        fresh = preview();
        fresh.as_str()
    } else {
        report
    };
    let summary = checked_summary(source)?;
    let Some(path) = file::choose_format(owner as HWND, "zip")? else {
        return Ok(false);
    };
    let bytes = table::zip(&[("summary.json", &summary), ("README.txt", README)]);
    file::write_to(path, |mut output| {
        output.write_all(&bytes)?;
        output.flush()
    })?;
    Ok(true)
}

fn checked_summary(source: &str) -> Result<String, &'static str> {
    if source.len() > 16 * 1024 {
        return Err(INVALID);
    }
    let checked: Report = serde_json::from_str(source).map_err(|_| INVALID)?;
    if checked.schema_version != SCHEMA
        || checked.application != NAME
        || checked.version != VERSION
        || checked.build != Build::current()
        || checked.architecture != ARCH
        || checked.displays.len() > MAX_DISPLAYS
    {
        return Err(INVALID);
    }
    let mut summary = serde_json::to_string_pretty(&checked).map_err(|_| INVALID)?;
    summary.push('\n');
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn export_matches_current_build_and_rejects_stale_or_extra_data() {
        let mut sample = json!({
            "schemaVersion": SCHEMA, "application": NAME, "version": VERSION,
            "build": Build::current(), "architecture": ARCH,
            "windows": null, "displays": [], "componentBytes": {}, "runLogBytes": null
        });
        let source = checked_summary(&sample.to_string()).unwrap();
        let summary: Value = serde_json::from_str(&source).unwrap();
        let id = build_id::current();
        assert_eq!(summary["build"]["number"], id.number);
        assert_eq!(summary["build"]["sourceCommit"], id.commit);
        assert_eq!(summary["build"]["sourceState"], id.state);
        assert_eq!(checked_summary(&source).unwrap(), source);
        for field in ["number", "sourceCommit", "sourceState", "path"] {
            let mut changed = sample.clone();
            changed["build"][field] = json!("different");
            assert_eq!(checked_summary(&changed.to_string()), Err(INVALID));
        }
        sample["build"]["revision"] = json!(0);
        assert_eq!(checked_summary(&sample.to_string()), Err(INVALID));
    }
}
