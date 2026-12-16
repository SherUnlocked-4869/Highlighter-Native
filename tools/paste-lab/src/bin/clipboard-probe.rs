// Dedicated short-lived process. Never switch the interactive desktop. All handles die with it.
#[path = "clipboard-probe/packet.rs"]
mod packet;
#[path = "clipboard-probe/receiver.rs"]
mod receiver;
use packet::{Block, FORMATS, Packet};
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    sequence: u32,
    owner: HWND,
}
struct Ticket {
    target: HWND,
    stamp: Stamp,
}
impl Ticket {
    fn valid(&self, active: HWND, current: Stamp) -> bool {
        if self.target != active
            || self.stamp != current
            || current.sequence == 0
            || current.owner.is_null()
        {
            return false;
        }
        let mut pid = 0;
        unsafe {
            IsWindow(active) != 0
                && GetWindowThreadProcessId(active, &mut pid) != 0
                && pid == std::process::id()
        }
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

struct Lab {
    desktop: HDESK,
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
                | WINSTA_ACCESSGLOBALATOMS
                | WINSTA_ACCESSCLIPBOARD
                | WINSTA_READATTRIBUTES
                | WINSTA_ENUMDESKTOPS;
            // Windows restricts caller-supplied names. Keep CREATE_ONLY on both paths.
            let requested = wide(&format!("HighlighterTest{}", std::process::id()));
            let mut station =
                CreateWindowStationW(requested.as_ptr(), CWF_CREATE_ONLY, access as _, null());
            if station.is_null() && GetLastError() == ERROR_ACCESS_DENIED {
                eprintln!("named station error=5; trying OS-assigned name with CREATE_ONLY");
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
                desktop: desk,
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
    fn stamp(&self) -> io::Result<Stamp> {
        self.verify()?;
        unsafe {
            Ok(Stamp {
                sequence: GetClipboardSequenceNumber(),
                owner: GetClipboardOwner(),
            })
        }
    }
    fn open(&self, owner: HWND) -> io::Result<Open> {
        self.verify()?;
        let mut pid = 0;
        unsafe {
            let thread = GetWindowThreadProcessId(owner, &mut pid);
            if thread == 0 || pid != std::process::id() || GetThreadDesktop(thread) != self.desktop
            {
                return Err(io::Error::other("clipboard window outside private desktop"));
            }
            if OpenClipboard(owner) == 0 {
                return Err(failure("open"));
            }
        }
        Ok(Open)
    }
    // Recheck sequence and owner while holding the clipboard lock, before EmptyClipboard.
    fn publish(&self, owner: HWND, sample: &Packet, prior: Stamp) -> io::Result<Option<Stamp>> {
        let block = sample.allocate()?;
        {
            let _lock = self.open(owner)?;
            if self.stamp()? != prior {
                return Ok(None);
            }
            unsafe {
                if EmptyClipboard() == 0 || SetClipboardData(sample.format, block.0).is_null() {
                    return Err(failure("publish"));
                }
                // Ownership passed to Windows only on successful SetClipboardData.
                std::mem::forget(block);
            }
        }
        let stamp = self.stamp()?;
        if stamp.sequence == 0
            || stamp.sequence == prior.sequence
            || stamp.owner != owner
            || !self.matches(stamp, sample)
        {
            return Err(io::Error::other("unable to verify publication"));
        }
        Ok(Some(stamp))
    }
    fn matches(&self, stamp: Stamp, sample: &Packet) -> bool {
        let Ok(_lock) = self.open(stamp.owner) else {
            return false;
        };
        self.stamp().ok() == Some(stamp)
            && sample.matches(unsafe { GetClipboardData(sample.format) })
    }
    fn paste(&self, pending: &mut Option<Ticket>, active: HWND) -> io::Result<bool> {
        let Some(ticket) = pending.take() else {
            return Ok(false);
        };
        if !ticket.valid(active, self.stamp()?) {
            return Ok(false);
        }
        unsafe {
            SendMessageW(active, WM_PASTE, 0, 0);
        }
        Ok(true)
    }
    fn check(&self) -> io::Result<()> {
        for i in 0..100 {
            let [target, other] = [self.edit[i % 2], self.edit[1 - i % 2]];
            let text = format!("副屏😀 / A{i}");
            unsafe {
                for field in self.edit {
                    SetWindowTextW(field, w!(""));
                }
            }
            let stamp = self
                .publish(self.edit[0], &Packet::text(&text), self.stamp()?)?
                .ok_or(io::Error::other("private text publication cancelled"))?;
            let mut pending = Some(Ticket { target, stamp });
            if self.paste(&mut Some(Ticket { target, stamp }), other)?
                || !self.paste(&mut pending, target)?
                || self.paste(&mut pending, target)?
            {
                return Err(io::Error::other("unexpected EDIT delivery"));
            }
            let newer = Packet::text("new");
            let changed = self
                .publish(self.edit[1], &newer, stamp)?
                .ok_or(io::Error::other("second publication cancelled"))?;
            if self.paste(&mut Some(Ticket { target, stamp }), target)?
                || !self.matches(changed, &newer)
            {
                return Err(io::Error::other("newer copy not preserved"));
            }
            let mut buf = [0u16; 128];
            unsafe {
                let n = GetWindowTextW(target, buf.as_mut_ptr(), 128);
                if String::from_utf16_lossy(&buf[..n as usize]) != text
                    || GetWindowTextLengthW(other) != 0
                {
                    return Err(io::Error::other("EDIT receipt mismatch; no retry"));
                }
            }
        }
        Ok(())
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        for field in self.edit {
            if !field.is_null() {
                unsafe {
                    DestroyWindow(field);
                }
            }
        }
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
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {
            let lab = Lab::create()?;
            lab.check()?;
            println!(
                "private_station EDIT WM_PASTE matches=100 target_switch=100 duplicate=100 stale_clipboard=100"
            );
            receiver::run(receiver::Store::Private(lab))
        }
        [arg] if arg == "--memory" => receiver::run(receiver::Store::memory()),
        _ => Err(io::Error::other("usage: clipboard-probe [--memory]")),
    }
}
