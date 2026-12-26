//! Only the authenticated home child can request a revision. Each revision owns
//! one immutable section. Readers never retain a mapping or send a remote pointer.
use super::*;
use platform_win::selection::ToolbarSettings;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
    System::Memory::*,
};

pub(super) const COMMAND_ID: usize = 71;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision {
    pid: u32,
    token: usize,
}

impl Revision {
    fn name(self) -> Vec<u16> {
        wide(&format!(
            r"Local\Highlighter.Home.v1.{}.{:016x}",
            self.pid, self.token
        ))
    }

    pub fn same_host(self, other: Self) -> bool {
        self.pid == other.pid
    }
}

// Native x64 on both ends. No references, enums, or uninitialized padding.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Values {
    states: usize,
    toolbar: usize,
    keys: [usize; KEY_COMMANDS.len()],
}

pub struct Settings {
    pub states: usize,
    pub toolbar: ToolbarSettings,
    pub keys: [usize; KEY_COMMANDS.len()],
}

impl Values {
    fn decode(self) -> Option<Settings> {
        if self.states & 64 == 0
            || self.states >> 28 != 0
            || (self.states & super::TRAY_PENDING != 0 && self.states & super::TRAY_UNAVAILABLE == 0)
            || self
                .keys
                .iter()
                .any(|&key| key >> 35 != 0 || key & (1 << 33) == 0 || !valid_chord(key as u32))
        {
            return None;
        }
        Some(Settings {
            states: self.states,
            toolbar: ToolbarSettings::decode(u32::try_from(self.toolbar).ok()?)?,
            keys: self.keys,
        })
    }
}

struct Published {
    revision: Revision,
    values: Values,
    _section: OwnedHandle,
}

thread_local! {
    static CURRENT: RefCell<Option<Published>> = const { RefCell::new(None) };
}

pub(super) fn publish(tools: &tools::Tools, game_mode: bool, states: usize) -> isize {
    let (toolbar, keys) = tools.home_bindings(game_mode);
    let values = Values {
        states,
        toolbar: toolbar as usize,
        keys,
    };
    CURRENT
        .with_borrow_mut(|slot| update(slot, values))
        .map_or(0, |r| r.token as isize)
}

fn update(slot: &mut Option<Published>, values: Values) -> Option<Revision> {
    if let Some(current) = slot
        && current.values == values
    {
        return Some(current.revision);
    }
    // Fresh even after a restart or PID reuse. A colliding name must never
    // cause the host to write into somebody else's existing section.
    let mut bytes = [0; size_of::<usize>()];
    unsafe {
        if BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        ) < 0
        {
            return None;
        }
        let revision = Revision {
            pid: std::process::id(),
            token: usize::from_ne_bytes(bytes),
        };
        if revision.token == 0 {
            return None;
        }
        let name = revision.name();
        let raw = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            size_of::<Values>() as u32,
            name.as_ptr(),
        );
        if raw.is_null() {
            return None;
        }
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let section = OwnedHandle::from_raw_handle(raw);
        if existing {
            return None;
        }
        let view = MapViewOfFile(
            section.as_raw_handle(),
            FILE_MAP_WRITE,
            0,
            0,
            size_of::<Values>(),
        );
        if view.Value.is_null() {
            return None;
        }
        view.Value.cast::<Values>().write(values);
        UnmapViewOfFile(view);
        *slot = Some(Published {
            revision,
            values,
            _section: section,
        });
        Some(revision)
    }
}

fn read(revision: Revision) -> Option<Settings> {
    unsafe {
        let raw = OpenFileMappingW(FILE_MAP_READ, 0, revision.name().as_ptr());
        if raw.is_null() {
            return None;
        }
        let section = OwnedHandle::from_raw_handle(raw);
        let view = MapViewOfFile(
            section.as_raw_handle(),
            FILE_MAP_READ,
            0,
            0,
            size_of::<Values>(),
        );
        if view.Value.is_null() {
            return None;
        }
        let values = view.Value.cast::<Values>().read();
        UnmapViewOfFile(view);
        values.decode()
    }
}

pub enum Reply {
    Unchanged,
    Changed(Revision, Settings),
}

fn resolve(revision: Revision, known: Option<Revision>) -> Option<Reply> {
    if Some(revision) == known {
        Some(Reply::Unchanged)
    } else {
        Some(Reply::Changed(revision, read(revision)?))
    }
}

/// Background only. A timeout, disappearing host, or replaced section yields
/// no update. Commands that consume state (notably TAKE_ROUTE) stay separate.
pub fn fetch(owner: usize, known: Option<Revision>) -> Option<Reply> {
    fetch_from(unsafe { FindWindowW(HOST, std::ptr::null()) }, owner, known)
}

fn fetch_from(host: HWND, owner: usize, known: Option<Revision>) -> Option<Reply> {
    unsafe {
        let mut pid = 0;
        if host.is_null() || GetWindowThreadProcessId(host, &mut pid) == 0 {
            return None;
        }
        let mut token = 0;
        if SendMessageTimeoutW(
            host,
            COMMAND,
            COMMAND_ID,
            owner as isize,
            SMTO_BLOCK | SMTO_ABORTIFHUNG,
            350,
            &mut token,
        ) == 0
            || token == 0
        {
            return None;
        }
        let reply = resolve(Revision { pid, token }, known)?;
        let mut after = 0;
        (GetWindowThreadProcessId(host, &mut after) != 0 && after == pid).then_some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Values {
        Values {
            states: 64,
            keys: [1 << 33; KEY_COMMANDS.len()],
            toolbar: ToolbarSettings::default().encode() as usize,
        }
    }

    #[test]
    fn unchanged_uses_one_revision_and_tray_changes_replace_it() {
        let mut slot = None;
        let mut values = sample();
        let initial = update(&mut slot, values).unwrap();
        for _ in 0..50 {
            let same = update(&mut slot, values).unwrap();
            assert_eq!(same, initial);
            assert!(matches!(
                resolve(same, Some(initial)),
                Some(Reply::Unchanged)
            ));
        }
        values.states |= 1 << 13;
        values.toolbar = ToolbarSettings::from_legacy(true, true, 1).encode() as usize;
        values.keys[25] |= (0x72 << 16) | (1 << 32);
        let next = update(&mut slot, values).unwrap();
        assert!(read(initial).is_none());
        let Some(Reply::Changed(_, changed)) = resolve(next, Some(initial)) else {
            panic!()
        };
        assert_eq!(changed.states, values.states);
        assert_eq!(changed.toolbar.encode() as usize, values.toolbar);
        assert_eq!(changed.keys, values.keys);
    }

    #[test]
    fn restart_even_with_reused_pid_requires_full_read() {
        let prior = update(&mut None, sample()).unwrap();
        let mut new_host = None;
        let restarted = update(&mut new_host, sample()).unwrap();
        assert_ne!(prior, restarted);
        assert!(matches!(
            resolve(restarted, Some(prior)),
            Some(Reply::Changed(..))
        ));
        drop(new_host);
        assert!(resolve(restarted, None).is_none());
    }

    #[test]
    fn opt_ins_round_trip_but_reserved_bits_remain_invalid() {
        let mut values = sample();
        values.states |= 1 << 24;
        assert_eq!(values.decode().unwrap().states, values.states);
        values.states |= super::super::TRAY_INSTANT_STATE;
        assert_eq!(values.decode().unwrap().states, values.states);
        values.states |= super::super::TRAY_PENDING;
        assert!(values.decode().is_none());
        values.states |= super::super::TRAY_UNAVAILABLE;
        assert_eq!(values.decode().unwrap().states, values.states);
        values.states |= 1 << 28;
        assert!(values.decode().is_none());
    }

    #[test]
    fn incomplete_snapshot_cannot_clear_current_preferences() {
        let mut values = sample();
        values.keys[1] = 0;
        assert!(values.decode().is_none());
        assert!(
            Values {
                states: 0,
                ..sample()
            }
            .decode()
            .is_none()
        );
        assert!(
            Values {
                toolbar: 0,
                ..sample()
            }
            .decode()
            .is_none()
        );
    }

    #[test]
    fn unresponsive_message_only_host_recovers_without_per_key_requests() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn reply(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            _: usize,
        ) -> LRESULT {
            if msg == COMMAND {
                CALLS.fetch_add(1, Ordering::Relaxed);
                if wp == COMMAND_ID {
                    return CURRENT
                        .with_borrow_mut(|slot| update(slot, sample()))
                        .map_or(0, |r| r.token as isize);
                }
                return 0;
            }
            unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
        }

        // Never find or message an installed tray. Withhold the synthetic
        // thread's message pump until the first request has timed out.
        let (tx, rx) = mpsc::channel();
        let (start, ready) = mpsc::channel();
        let host = std::thread::spawn(move || unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null() && SetWindowSubclass(hwnd, Some(reply), 1, 0) != 0);
            tx.send(hwnd as usize).unwrap();
            if ready.recv().is_ok() {
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 && msg.message != WM_CLOSE {
                    DispatchMessageW(&msg);
                }
            }
            DestroyWindow(hwnd);
        });
        let hwnd = rx.recv().unwrap() as HWND;
        assert!(fetch_from(hwnd, 1, None).is_none());
        start.send(()).unwrap();
        let Some(Reply::Changed(revision, _)) = fetch_from(hwnd, 1, None) else {
            panic!()
        };
        let before = CALLS.load(Ordering::Relaxed);
        for _ in 0..50 {
            assert!(matches!(
                fetch_from(hwnd, 1, Some(revision)),
                Some(Reply::Unchanged)
            ));
        }
        assert_eq!(CALLS.load(Ordering::Relaxed) - before, 50);
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        host.join().unwrap();
    }
}
