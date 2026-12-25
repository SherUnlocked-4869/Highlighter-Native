//! A pause belongs to a running process, not to a file name or a persisted PID.
//! Only an explicit tray request opens process handles. No polling or title capture.
use super::*;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    rc::Rc,
};

const FIRST: usize = 650;
const LIMIT: usize = 64;

struct Process {
    pid: u32,
    handle: OwnedHandle,
    label: String,
}

fn basename(path: &str) -> Option<String> {
    let label = path
        .rsplit(['\\', '/'])
        .next()?
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(96)
        .collect::<String>();
    (!label.trim().is_empty()).then(|| label.replace('&', "&&"))
}

impl Process {
    fn open(pid: u32) -> Option<Rc<Self>> {
        unsafe {
            let handle = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            );
            if handle.is_null() {
                return None;
            }
            let handle = OwnedHandle::from_raw_handle(handle);
            let mut path = vec![0u16; 32768];
            let mut size = path.len() as u32;
            if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut size)
                == 0
            {
                return None;
            }
            let label = basename(&String::from_utf16_lossy(&path[..size as usize]))?;
            Some(Rc::new(Self { pid, handle, label }))
        }
    }

    fn live(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Origin(usize, u32, u32);
impl Origin {
    fn read(window: HWND) -> Option<Self> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if thread == 0 || pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut name = [0u16; 128];
        let n = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
        if n == 0
            || matches!(
                &*String::from_utf16_lossy(&name[..n as usize]),
                "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "NotifyIconOverflowWindow"
                    | "TopLevelWindowForOverflowXamlIsland"
                    | "Progman"
                    | "WorkerW"
                    | "#32768"
            )
        {
            return None;
        }
        Some(Self(window as usize, pid, thread))
    }

    fn open(self) -> Option<Rc<Process>> {
        let process = Process::open(self.1)?;
        (Some(self) == Self::read(self.0 as HWND) && process.live()).then_some(process)
    }
}

#[derive(Default)]
pub(super) struct Session {
    last: Option<Origin>,
    paused: Vec<Rc<Process>>,
}

impl Session {
    pub(super) fn remember(&mut self, target: Target) {
        self.last = Some(Origin(target.window, target.pid, target.thread));
    }

    pub(super) fn blocked(&self, pid: u32) -> bool {
        self.paused.iter().any(|app| app.pid == pid && app.live())
    }

    fn add(&mut self, app: Rc<Process>) -> bool {
        self.paused.retain(|p| p.live());
        if self.paused.len() >= LIMIT || !app.live() || self.blocked(app.pid) {
            return false;
        }
        self.paused.push(app);
        true
    }

    fn resume(&mut self, app: &Rc<Process>) {
        self.paused.retain(|p| !Rc::ptr_eq(app, p) && p.live());
    }
}

#[derive(Default)]
pub(crate) struct Menu {
    enabled: bool,
    candidate: Option<(Rc<Process>, bool)>,
    paused: Vec<Rc<Process>>,
}

pub(crate) fn snapshot() -> Menu {
    let foreground = Origin::read(unsafe { GetForegroundWindow() });
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return Menu::default();
        };
        let session = &mut tools.pauses;
        session.paused.retain(|p| p.live());
        let enabled = tools.automatic.enabled;
        let candidate = if enabled && session.paused.len() < LIMIT {
            let external = foreground.filter(|origin| {
                let pid = origin.1;
                !s.child.as_ref().is_some_and(|p| p.id() == pid)
                    && !tools.clipboard.as_ref().is_some_and(|p| p.id() == pid)
                    && !tools
                        .toolbar
                        .as_ref()
                        .is_some_and(|bar| bar.child.pid == pid)
                    && !tools.relay.answers.owns(pid)
            });
            external
                .or(session.last)
                .filter(|origin| !session.blocked(origin.1))
                .and_then(Origin::open)
                .map(|app| (app, external.is_none()))
        } else {
            None
        };
        Menu {
            enabled,
            candidate,
            paused: session.paused.clone(),
        }
    })
}

impl Menu {
    pub(crate) fn append(&self, parent: HMENU) -> bool {
        if !self.enabled && self.paused.is_empty() {
            return true;
        }
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return false;
            }
            let add = |command, key, app: &Process| {
                let text = format!("{}  {}  (PID {})", locale::tr(key), app.label, app.pid);
                AppendMenuW(menu, MF_STRING, command, wide(&text).as_ptr()) != 0
            };
            let top = if let Some((app, recent)) = &self.candidate {
                add(
                    FIRST,
                    if *recent {
                        "暂停最近划词的应用"
                    } else {
                        "暂停当前应用"
                    },
                    app,
                )
            } else if self.paused.is_empty() {
                AppendMenuW(
                    menu,
                    MF_GRAYED,
                    0,
                    caption("请先选中文字，再从这里暂停").as_ptr(),
                ) != 0
            } else {
                true
            };
            if top
                && self
                    .paused
                    .iter()
                    .enumerate()
                    .all(|(i, app)| add(FIRST + 1 + i, "恢复自动划词", app))
                && AppendMenuW(
                    parent,
                    MF_POPUP,
                    menu as usize,
                    caption("按应用暂停自动划词").as_ptr(),
                ) != 0
            {
                return true;
            }
            DestroyMenu(menu);
            false
        }
    }

    pub(crate) fn handles(&self, command: usize) -> bool {
        (FIRST..=FIRST + self.paused.len()).contains(&command)
    }

    pub(crate) fn apply(&self, hwnd: HWND, command: usize) {
        STATE.with_borrow_mut(|s| {
            let Some(tools) = s.tools.as_mut() else {
                return;
            };
            if command == FIRST {
                if let Some((app, _)) = &self.candidate
                    && tools.automatic.enabled
                    && tools.pauses.add(app.clone())
                {
                    tools.cancel_automatic(hwnd, app.pid);
                }
            } else if let Some(app) = self.paused.get(command - FIRST - 1) {
                tools.pauses.resume(app);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_requests_and_other_processes_survive_cancellation() {
        let target = Target {
            pid: 71,
            thread: 1,
            window: 2,
            focus: 3,
            sequence: 4,
            owner: 0,
        };
        let now = Instant::now();
        let mut manual = NextToolbar::hotkey(Some(target), now);
        manual.cancel_automatic(71, Some(71));
        assert!(manual.take_fresh(true, now, || Some(target)) == Some(target));
        let mut queued = NextToolbar::Replace(target, now + RESELECT_LIMIT, Some([0; 4]));
        queued.cancel_automatic(99, Some(99));
        assert_eq!(queued.automatic_pid(), Some(71));
        queued.cancel_automatic(71, None);
        assert!(matches!(queued, NextToolbar::Dismiss));
        let mut open = NextToolbar::Idle;
        open.cancel_automatic(71, None);
        assert!(matches!(open, NextToolbar::Idle));
        open.cancel_automatic(71, Some(71));
        assert!(matches!(open, NextToolbar::Dismiss));
    }

    #[test]
    fn escaped_menu_label_has_no_path_or_control_text() {
        assert_eq!(
            basename("C:\\hidden\\a&b\t\u{202e}.exe").as_deref(),
            Some("a&&b.exe")
        );
        assert!(basename("C:\\hidden\\").is_none());
    }

    #[test]
    fn pause_expires_with_the_exact_process_and_stale_menus_cannot_revoke_a_new_pause() {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::In.ReadLine() | Out-Null",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut session = Session::default();
        let old = Process::open(pid).unwrap();
        assert!(session.add(old.clone()));
        assert!(session.blocked(pid));
        assert!(!session.blocked(std::process::id()));
        assert!(!session.add(Process::open(pid).unwrap()));
        session.resume(&old);
        assert!(!session.blocked(pid));
        assert!(session.add(Process::open(pid).unwrap()));
        session.resume(&old);
        assert!(session.blocked(pid));
        assert!(child.wait().unwrap().success());
        assert!(!session.blocked(pid));
        assert!(!session.add(old));
        assert!(session.paused.is_empty());
    }
}
