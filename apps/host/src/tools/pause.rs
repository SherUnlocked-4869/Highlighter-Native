//! A tray pause belongs to one running process. Persistent exclusions match
//! the complete image path. Bind an allowed gesture to the process handle
//! only when a list is configured. Never query a title or poll processes.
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

fn image(pid: u32) -> Option<(OwnedHandle, String)> {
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
        let mut path = vec![0u16; 512];
        loop {
            let mut size = path.len() as u32;
            if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut size)
                != 0
            {
                let path = String::from_utf16(&path[..size as usize]).ok()?;
                return Some((handle, path));
            }
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER || path.len() == 32768 {
                return None;
            }
            path.resize(32768, 0);
        }
    }
}

fn live(handle: &OwnedHandle) -> bool {
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
}

impl Process {
    fn open(pid: u32) -> Option<Rc<Self>> {
        let (handle, path) = image(pid)?;
        let label = basename(&path)?;
        Some(Rc::new(Self { pid, handle, label }))
    }

    fn live(&self) -> bool {
        live(&self.handle)
    }
}

#[derive(Default)]
pub(super) struct Policy {
    generation: u64,
    rules: Option<home::manual::List>,
}

pub(super) struct Permit<Handle = OwnedHandle> {
    pub(super) pid: u32,
    generation: u64,
    process: Option<Handle>,
}

impl Policy {
    pub(super) fn replace(&mut self, rules: Option<home::manual::List>) {
        self.generation = self.generation.wrapping_add(1);
        self.rules = rules;
    }

    // This runs on the host window thread after the low-level hook has
    // returned. No process enumeration, disk lookup or stored PID.
    pub(super) fn permit(&self, target: Target) -> Option<Permit> {
        self.inspect(target.pid, || {
            let (process, path) = image(target.pid)?;
            let original = Origin(target.window, target.pid, target.thread);
            (live(&process) && Origin::read(target.window as HWND) == Some(original))
                .then_some((process, path))
        })
    }

    fn inspect<H>(
        &self,
        pid: u32,
        image: impl FnOnce() -> Option<(H, String)>,
    ) -> Option<Permit<H>> {
        let rules = self.rules.as_ref()?;
        let process = if rules.is_empty() {
            None
        } else {
            let (handle, path) = image()?;
            if !rules.allows(&path) {
                return None;
            }
            Some(handle)
        };
        Some(Permit {
            pid,
            process,
            generation: self.generation,
        })
    }

    fn valid<H>(&self, permit: &Permit<H>, pid: u32, running: impl FnOnce(&H) -> bool) -> bool {
        self.generation == permit.generation
            && permit.pid == pid
            && self
                .rules
                .as_ref()
                .is_some_and(|rules| match &permit.process {
                    Some(handle) => running(handle),
                    None => rules.is_empty(),
                })
    }

    pub(super) fn accepts(&self, permit: &Permit, pid: u32) -> bool {
        self.valid(permit, pid, live)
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
    fn manual_list_binds_the_original_process_and_revokes_every_old_generation() {
        use home::manual::List;
        const EXCLUDED: &str = r"D:\Synthetic\Private\app.exe";
        const OTHER: &str = r"D:\Synthetic\Public\app.exe";
        let mut policy = Policy::default();
        // Unreadable storage is distinct from a missing (empty) value.
        assert!(policy.inspect::<u32>(71, || panic!()).is_none());
        policy.replace(Some(List::default()));
        let prior = policy
            .inspect::<u32>(71, || panic!("empty list must not open a process"))
            .unwrap();
        assert!(policy.valid(&prior, 71, |_| panic!()));
        let configured = List::synthetic(EXCLUDED);
        policy.replace(Some(configured.clone()));
        assert!(!policy.valid(&prior, 71, |_| true));
        assert!(policy.inspect::<u32>(71, || None).is_none());
        assert!(policy.inspect(71, || Some((1, "app.exe".into()))).is_none());
        assert!(policy.inspect(71, || Some((1, EXCLUDED.into()))).is_none());
        let permit = policy.inspect(71, || Some((1, OTHER.into()))).unwrap();
        assert!(policy.valid(&permit, 71, |handle| *handle == 1));
        assert!(!policy.valid(&permit, 72, |_| true));
        // A new process with the same PID cannot make the old handle live.
        assert!(!policy.valid(&permit, 71, |handle| *handle == 2));
        assert!(policy.inspect(71, || Some((2, EXCLUDED.into()))).is_none());
        policy.replace(None);
        assert!(!policy.valid(&permit, 71, |_| true));
        policy.replace(Some(configured));
        assert!(!policy.valid(&permit, 71, |_| true));
        policy.replace(Some(List::default()));
        assert!(policy.inspect::<u32>(71, || panic!()).is_some());
    }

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
        let mut queued = NextToolbar::Replace(
            target,
            now + RESELECT_LIMIT,
            Some(Drag::sample(target, [0; 4])),
        );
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
