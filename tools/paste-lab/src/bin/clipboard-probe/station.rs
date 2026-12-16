use super::*;
use std::{os::windows::process::CommandExt, process::Command};
use windows::Win32::System::Com::CoCreateGuid;
use windows_sys::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, SECURITY_MAX_SID_SIZE, WinBuiltinAdministratorsSid,
};

const MINIMUM: i32 = WINSTA_READATTRIBUTES | WINSTA_CREATEDESKTOP | WINSTA_ACCESSCLIPBOARD;
const PASTE: i32 = MINIMUM | WINSTA_ACCESSGLOBALATOMS;
const MASKS: [i32; 4] = [
    WINSTA_READATTRIBUTES,
    MINIMUM,
    PASTE,
    PASTE | WINSTA_ENUMDESKTOPS,
];
const NAMES: [&str; 3] = ["uuid", "null", "empty"];
const CASES: usize = MASKS.len() * NAMES.len();
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const MODES: [(&str, u32, bool); 4] = [
    ("hidden", CREATE_NO_WINDOW, false),
    ("hidden", CREATE_NO_WINDOW, true),
    ("detached", DETACHED_PROCESS, false),
    ("detached", DETACHED_PROCESS, true),
];
const TOTAL: usize = CASES * MODES.len();

pub fn visible(station: HWINSTA) -> io::Result<bool> {
    let mut flags = USEROBJECTFLAGS::default();
    if station.is_null()
        || unsafe {
            GetUserObjectInformationW(
                station,
                UOI_FLAGS,
                (&mut flags as *mut USEROBJECTFLAGS).cast(),
                size_of_val(&flags) as _,
                null_mut(),
            )
        } == 0
    {
        return Err(failure("query station flags"));
    }
    Ok(flags.dwFlags & WSF_VISIBLE as u32 != 0)
}

fn trusted(name: &str, requested: &str, original: &str, visible: bool) -> bool {
    !visible
        && !original.is_empty()
        && distinct_station(name, original)
        && (requested.is_empty() || requested.eq_ignore_ascii_case(name))
}

fn create(kind: &str, access: i32, original: Option<&str>) -> io::Result<(HWINSTA, String)> {
    let requested = match kind {
        "uuid" => format!(
            "HighlighterTest{:?}",
            unsafe { CoCreateGuid() }.map_err(io::Error::other)?
        ),
        "null" | "empty" => String::new(),
        _ => return Err(io::Error::other("unknown name case")),
    };
    let buf = wide(&requested);
    let ptr = if kind == "null" { null() } else { buf.as_ptr() };
    // Never open an existing station, even if the system assigned its name.
    let (handle, code) = unsafe {
        SetLastError(ERROR_SUCCESS);
        let h = CreateWindowStationW(ptr, CWF_CREATE_ONLY, access as _, null());
        (h, GetLastError())
    };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    let validate = || {
        if code == ERROR_ALREADY_EXISTS {
            return Err(io::Error::other("refusing existing station handle"));
        }
        let current = unsafe { GetProcessWindowStation() };
        let source = station_name(current)?;
        let name = station_name(handle)?;
        if current == handle
            || original.is_some_and(|s| s != source)
            || !trusted(&name, &requested, &source, visible(handle)?)
        {
            return Err(io::Error::other("refusing unverified station"));
        }
        Ok(name)
    };
    match validate() {
        Ok(name) => Ok((handle, name)),
        Err(e) => {
            unsafe {
                CloseWindowStation(handle);
            }
            Err(e)
        }
    }
}

pub(super) fn uuid_only(original: &str) -> io::Result<(HWINSTA, String)> {
    create("uuid", PASTE, Some(original))
}

pub fn for_paste(original: &str) -> io::Result<(HWINSTA, String)> {
    match uuid_only(original) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            eprintln!("uuid station error=5; trying OS-assigned name with CREATE_ONLY");
            create("null", PASTE, Some(original))
        }
        result => result,
    }
}

fn effective_admin() -> io::Result<bool> {
    let mut buf = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut len = size_of_val(&buf) as u32;
    let sid = buf.as_mut_ptr().cast();
    let mut member = 0;
    unsafe {
        if CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid, &mut len) == 0
            || CheckTokenMembership(null_mut(), sid, &mut member) == 0
        {
            return Err(failure("effective token group check"));
        }
    }
    Ok(member != 0)
}

// Each child only creates, inspects and closes one station. No desktop binding or clipboard API.
pub fn child(index: &std::ffi::OsStr) -> io::Result<()> {
    let i = index
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&i| i < TOTAL)
        .ok_or(io::Error::other("invalid station case"))?;
    if MODES[i / CASES].2 {
        platform_win::initialize().map_err(io::Error::other)?;
    }
    match create(
        NAMES[i % NAMES.len()],
        MASKS[(i % CASES) / NAMES.len()],
        None,
    ) {
        Ok((station, _)) => {
            if unsafe { CloseWindowStation(station) } == 0 {
                return Err(failure("close test station"));
            }
            println!("verified");
        }
        Err(e) if e.raw_os_error().is_some() => println!("error={}", e.raw_os_error().unwrap()),
        Err(e) => return Err(e),
    }
    Ok(())
}

pub fn diagnose() -> io::Result<()> {
    println!(
        "effective_admin={} source_visible={} create_only=true",
        effective_admin()?,
        visible(unsafe { GetProcessWindowStation() })?
    );
    let mut successes = 0;
    for i in 0..TOTAL {
        let (mode, flags, init) = MODES[i / CASES];
        let result = Command::new(std::env::current_exe()?)
            .arg("--station-case")
            .arg(i.to_string())
            .creation_flags(flags)
            .output()?;
        if !result.status.success() {
            return Err(io::Error::other(format!(
                "case {i} failed: {}",
                String::from_utf8_lossy(&result.stderr)
            )));
        }
        let status = std::str::from_utf8(&result.stdout)
            .map_err(io::Error::other)?
            .trim();
        let mask = MASKS[(i % CASES) / NAMES.len()];
        let kind = NAMES[i % NAMES.len()];
        println!("mode={mode} init={init} name={kind} access=0x{mask:02x} {status}");
        if status == "verified" {
            successes += 1;
        } else if status
            .strip_prefix("error=")
            .and_then(|n| n.parse::<u32>().ok())
            .is_none()
        {
            return Err(io::Error::other("invalid diagnostic child output"));
        }
    }
    println!("cases={TOTAL} verified_creations={successes} scope=creation_only");
    if successes == 0 {
        return Err(io::Error::other("no independent station created"));
    }
    Ok(())
}

#[test]
fn reject_visibility_and_name_mismatch_before_binding() {
    assert!(!trusted("lab", "lab", "WinSta0", true));
    assert!(!trusted("lab", "different", "WinSta0", false));
    assert!(!trusted("lab", "lab", "", false));
    assert!(!trusted("WinSta0", "", "source", false));
    assert!(!trusted("source", "", "Source", false));
    assert!(trusted("lab", "lab", "WinSta0", false));
    assert!(trusted("lab", "", "WinSta0", false));
}

#[test]
fn reject_invalid_child_cases_without_windows_calls() {
    for input in ["", "-1", &TOTAL.to_string(), "WinSta0"] {
        assert!(child(input.as_ref()).is_err());
    }
}
