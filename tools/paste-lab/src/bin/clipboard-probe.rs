// Dedicated short-lived process. Never switch the interactive desktop. All handles die with it.
use platform_win::wide;
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{DataExchange::*, Memory::*, StationsAndDesktops::*},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

struct Lab {
    station: HWINSTA,
    name: String,
    edit: [HWND; 2],
}
fn station_name(station: HWINSTA) -> io::Result<String> {
    let mut buf = [0u16; 128];
    unsafe {
        if station.is_null()
            || GetUserObjectInformationW(
                station,
                UOI_NAME,
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as _,
                null_mut(),
            ) == 0
        {
            return Err(failure("query station name"));
        }
    }
    let end = buf
        .iter()
        .position(|&x| x == 0)
        .ok_or(io::Error::other("unterminated name"))?;
    String::from_utf16(&buf[..end]).map_err(io::Error::other)
}
impl Lab {
    fn verify(&self) -> io::Result<()> {
        let current = unsafe { GetProcessWindowStation() };
        let mut flags = USEROBJECTFLAGS::default();
        if current != self.station
            || station_name(current)? != self.name
            || unsafe {
                GetUserObjectInformationW(
                    current,
                    UOI_FLAGS,
                    (&mut flags as *mut USEROBJECTFLAGS).cast(),
                    size_of_val(&flags) as _,
                    null_mut(),
                )
            } == 0
            || flags.dwFlags & WSF_VISIBLE as u32 != 0
        {
            return Err(io::Error::other("private station not confirmed"));
        }
        Ok(())
    }
    fn create() -> io::Result<Self> {
        unsafe {
            let original = station_name(GetProcessWindowStation())?;
            let access = WINSTA_CREATEDESKTOP
                | WINSTA_ACCESSCLIPBOARD
                | WINSTA_READATTRIBUTES
                | WINSTA_ENUMDESKTOPS;
            // Windows restricts caller-supplied names. Keep CREATE_ONLY on both paths.
            let requested = wide(&format!("HighlighterTest{}", std::process::id()));
            let mut station =
                CreateWindowStationW(requested.as_ptr(), CWF_CREATE_ONLY, access as _, null());
            if station.is_null() && GetLastError() == ERROR_ACCESS_DENIED {
                station = CreateWindowStationW(null(), CWF_CREATE_ONLY, access as _, null());
            }
            if station.is_null() {
                return Err(failure("create station"));
            }
            let name = station_name(station)?;
            if !distinct_station(&name, &original) {
                return Err(io::Error::other("refusing shared station"));
            }
            if SetProcessWindowStation(station) == 0 {
                return Err(failure("bind station"));
            }
            let desk = CreateDesktopW(
                w!("Target"),
                null(),
                null(),
                0,
                DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS | DESKTOP_CREATEWINDOW,
                null(),
            );
            if desk.is_null() {
                return Err(failure("create desktop"));
            }
            if SetThreadDesktop(desk) == 0 {
                return Err(failure("bind desktop"));
            }
            let mut lab = Lab {
                station,
                name,
                edit: [null_mut(); 2],
            };
            lab.verify()?;
            for field in &mut lab.edit {
                *field = CreateWindowExW(
                    0,
                    w!("EDIT"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    300,
                    40,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                );
                if field.is_null() {
                    return Err(failure("create EDIT"));
                }
            }
            Ok(lab)
        }
    }
    fn publish(&self, text: &str) -> io::Result<u32> {
        self.verify()?;
        let value = wide(text);
        unsafe {
            let mem = GlobalAlloc(GMEM_MOVEABLE, value.len() * 2);
            if mem.is_null() {
                return Err(io::Error::last_os_error());
            }
            let dest = GlobalLock(mem);
            if dest.is_null() {
                GlobalFree(mem);
                return Err(io::Error::other("lock"));
            }
            std::ptr::copy_nonoverlapping(value.as_ptr(), dest.cast(), value.len());
            GlobalUnlock(mem);
            if OpenClipboard(self.edit[0]) == 0 {
                GlobalFree(mem);
                return Err(io::Error::other("open"));
            }
            let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
            CloseClipboard();
            if !ok {
                GlobalFree(mem);
                return Err(io::Error::other("publish"));
            }
            Ok(GetClipboardSequenceNumber())
        }
    }
    fn paste(&self, pending: &mut Option<(usize, u32)>, active: usize) -> bool {
        let Some((target, seq)) = pending.take() else {
            return false;
        };
        unsafe {
            if target != active
                || GetClipboardSequenceNumber() != seq
                || IsWindow(self.edit[target]) == 0
            {
                return false;
            }
            SendMessageW(self.edit[target], WM_PASTE, 0, 0);
            true
        }
    }
    fn check(&self) -> io::Result<()> {
        for i in 0..100 {
            let target = i % 2;
            let text = format!("副屏😀 / A{i}");
            unsafe {
                for field in self.edit {
                    SetWindowTextW(field, w!(""));
                }
            }
            let seq = self.publish(&text)?;
            let mut pending = Some((target, seq));
            assert!(!self.paste(&mut Some((target, seq)), 1 - target));
            assert!(self.paste(&mut pending, target));
            assert!(!self.paste(&mut pending, target));
            let old = self.publish("old")?;
            self.publish("new")?;
            assert!(!self.paste(&mut Some((target, old)), target));
            let mut buf = [0u16; 128];
            unsafe {
                let n = GetWindowTextW(self.edit[target], buf.as_mut_ptr(), 128);
                assert_eq!(String::from_utf16_lossy(&buf[..n as _]), text);
                assert_eq!(GetWindowTextLengthW(self.edit[1 - target]), 0);
            }
        }
        Ok(())
    }
}
fn failure(op: &str) -> io::Error {
    io::Error::other(format!("{op}: {}", io::Error::last_os_error()))
}
fn distinct_station(name: &str, original: &str) -> bool {
    !name.is_empty()
        && !name.eq_ignore_ascii_case(original)
        && !name.eq_ignore_ascii_case("WinSta0")
}

#[test]
fn reject_shared_stations() {
    for name in ["", "wInStA0", "ORIGINAL"] {
        assert!(!distinct_station(name, "original"))
    }
    assert!(distinct_station("separate", "WinSta0"))
}
fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    let lab = Lab::create()?;
    lab.check()?;
    unsafe {
        for field in lab.edit {
            DestroyWindow(field);
        }
    }
    println!(
        "private_station WM_PASTE matches=100 target_switch=100 duplicate=100 stale_clipboard=100"
    );
    Ok(())
}
