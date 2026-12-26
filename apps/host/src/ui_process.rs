//! Each UI gets its own kernel-owned lifetime. Assigning a job after spawn
//! would leave a race if the tray host died before it could make the call.
use std::{
    io::{self, PipeReader, PipeWriter},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{JobObjects::*, Threading::*},
};

pub(super) struct UiChild {
    pid: u32,
    process: OwnedHandle,
    job: OwnedHandle,
    pub stdin: Option<PipeWriter>,
    pub stdout: Option<PipeReader>,
}

// One short-lived waiter per toolbar, never a resident poll loop. Both
// cancellation and timeout close the same job, never one from a later launch.
pub(super) struct TimedChild {
    pub pid: u32,
    process: Arc<OwnedHandle>,
    job: Arc<Mutex<Option<OwnedHandle>>>,
}
impl TimedChild {
    #[cfg(feature = "session-probe")]
    pub(super) fn succeeded(&self) -> bool {
        let mut code = 1;
        !self.running()
            && unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) != 0 }
            && code == 0
    }

    pub fn running(&self) -> bool {
        // Closing the job requests termination. Only a signalled process
        // handle proves that the old UI has gone away.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) != WAIT_OBJECT_0 }
    }
    // A slow panel launch must never keep a cancelled toolbar alive. Observe
    // the original job, even if a new toolbar has since been launched.
    pub fn running_check(&self) -> impl Fn() -> bool + Send + 'static {
        let job = Arc::downgrade(&self.job);
        move || {
            job.upgrade()
                .is_some_and(|j| j.lock().unwrap_or_else(|e| e.into_inner()).is_some())
        }
    }
}
impl Drop for TimedChild {
    fn drop(&mut self) {
        self.job.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

fn create_job() -> io::Result<OwnedHandle> {
    // No name and no inheritable handle. The UI cannot hold its own job open.
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

fn inheritable(handle: &impl AsRawHandle) -> io::Result<OwnedHandle> {
    let source = handle.as_raw_handle();
    if source.is_null() || source == INVALID_HANDLE_VALUE {
        return Err(io::Error::from_raw_os_error(ERROR_INVALID_HANDLE as i32));
    }
    let mut copy = null_mut();
    unsafe {
        let current = GetCurrentProcess();
        if DuplicateHandle(
            current,
            source,
            current,
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(copy))
    }
}

// Pointer-aligned backing store for STARTUPINFOEXW. The attribute values
// themselves are borrowed until DeleteProcThreadAttributeList.
struct Attributes(Vec<usize>);
impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes);
            if bytes == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(storage))
        }
    }

    unsafe fn add(&mut self, key: u32, handles: &[HANDLE]) -> io::Result<()> {
        if unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                key as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

impl UiChild {
    pub fn spawn(program: &Path, flags: &[&str], warm: bool) -> io::Result<Self> {
        // Only the quoted executable path and fixed, space-free lab flags.
        let mut exe: Vec<_> = program.as_os_str().encode_wide().collect();
        let mut line = vec![b'"' as u16];
        line.extend_from_slice(&exe);
        line.push(b'"' as u16);
        exe.push(0);
        for flag in flags {
            if flag.is_empty()
                || !flag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid UI flag",
                ));
            }
            line.push(b' ' as u16);
            line.extend(flag.encode_utf16());
        }
        line.push(0);

        let job = create_job()?;
        let jobs = [job.as_raw_handle()];
        let (stdin, stdout, inherited) = if warm {
            let (input, wake) = io::pipe()?;
            let (events, output) = io::pipe()?;
            // GUI launches can lack stderr. Never mix diagnostics into the
            // eight-byte acknowledgements sent over stdout.
            let err = inheritable(&io::stderr()).or_else(|_| {
                inheritable(&std::fs::File::options().write(true).open(r"\\.\NUL")?)
            })?;
            (
                Some(wake),
                Some(events),
                Some([inheritable(&input)?, inheritable(&output)?, err]),
            )
        } else {
            (None, None, None)
        };
        let handles = inherited
            .as_ref()
            .map(|values| values.each_ref().map(AsRawHandle::as_raw_handle));
        let mut attrs = Attributes::new(if warm { 2 } else { 1 })?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        let mut info = PROCESS_INFORMATION::default();
        // Both attribute arrays and the handles they reference outlive attrs.
        // No fallback to an unowned process on restrictive parent jobs.
        unsafe {
            attrs.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
            if let Some(list) = &handles {
                attrs.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, list)?;
                startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                startup.StartupInfo.hStdInput = list[0];
                startup.StartupInfo.hStdOutput = list[1];
                startup.StartupInfo.hStdError = list[2];
            }
            startup.lpAttributeList = attrs.0.as_mut_ptr().cast();
            if CreateProcessW(
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                warm.into(),
                CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                null(),
                &startup.StartupInfo,
                &mut info,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            CloseHandle(info.hThread);
            Ok(Self {
                pid: info.dwProcessId,
                process: OwnedHandle::from_raw_handle(info.hProcess),
                job,
                stdin,
                stdout,
            })
        }
    }

    pub fn id(&self) -> u32 {
        self.pid
    }

    /// The returned handle belongs to this job's child, never to the host.
    /// Use the original process handle so PID reuse cannot redirect the crop.
    pub fn share_readonly_mapping(&self, mapping: &OwnedHandle) -> io::Result<usize> {
        let mut remote = null_mut();
        if unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                mapping.as_raw_handle(),
                self.process.as_raw_handle(),
                &mut remote,
                windows_sys::Win32::System::Memory::FILE_MAP_READ,
                0,
                0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(remote as usize)
    }

    #[cfg(feature = "session-probe")]
    pub fn counters_handle(&self) -> HANDLE {
        self.process.as_raw_handle()
    }

    pub fn expire_at(
        self,
        until: Instant,
        exited: impl FnOnce(u32) + Send + 'static,
    ) -> io::Result<TimedChild> {
        let pid = self.pid;
        let owner = TimedChild {
            pid,
            process: Arc::new(self.process),
            job: Arc::new(Mutex::new(Some(self.job))),
        };
        let lease = owner.job.clone();
        let process = owner.process.clone();
        std::thread::Builder::new()
            .name("toolbar-lifetime".into())
            .spawn(move || {
                let ms = until.saturating_duration_since(Instant::now()).as_millis();
                let done = unsafe {
                    WaitForSingleObject(
                        process.as_raw_handle(),
                        ms.min(u128::from(u32::MAX - 1)) as u32,
                    ) == WAIT_OBJECT_0
                };
                lease.lock().unwrap_or_else(|e| e.into_inner()).take();
                if done
                    || unsafe {
                        WaitForSingleObject(process.as_raw_handle(), 1000) == WAIT_OBJECT_0
                    }
                {
                    exited(pid);
                }
            })?;
        Ok(owner)
    }

    pub fn exited(&self) -> bool {
        self.wait_ms(0)
    }

    pub fn wait_ms(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), ms) == WAIT_OBJECT_0 }
    }

    pub fn wait_all(children: &[Self], ms: u32) -> bool {
        wait_all(children.iter().map(|child| &child.process), ms)
    }

    pub fn terminate_all(children: Vec<Self>) {
        // Release all jobs before waiting for any one process to exit. The
        // remaining process handles still identify the exact original children.
        let processes: Vec<_> = children.into_iter().map(|child| child.process).collect();
        if !wait_all(processes.iter(), 1000) {
            eprintln!("UI exit not confirmed after job closure");
        }
    }

    pub fn terminate(self) {
        drop(self.job);
        if unsafe { WaitForSingleObject(self.process.as_raw_handle(), 1000) } != WAIT_OBJECT_0 {
            eprintln!("UI exit not confirmed after job closure");
        }
    }
}

fn wait_all<'a>(handles: impl Iterator<Item = &'a OwnedHandle>, ms: u32) -> bool {
    let raw: Vec<_> = handles.map(AsRawHandle::as_raw_handle).collect();
    match raw.as_slice() {
        [] => true,
        [one] => unsafe { WaitForSingleObject(*one, ms) == WAIT_OBJECT_0 },
        _ => unsafe {
            WaitForMultipleObjects(raw.len() as u32, raw.as_ptr(), 1, ms) == WAIT_OBJECT_0
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::Duration,
    };

    const OWNER: &str = "HL_TEST_UI_JOB_OWNER";

    #[test]
    fn editor_shutdown_waits_for_the_whole_group_on_one_deadline() {
        // Manual-reset events stand in for process handles. No app is started.
        let events: Vec<_> = (0..8)
            .map(|_| {
                let event = unsafe { CreateEventW(null(), 1, 0, null()) };
                assert!(!event.is_null());
                unsafe { OwnedHandle::from_raw_handle(event) }
            })
            .collect();
        assert!(wait_all(events[..0].iter(), 0));
        for event in &events {
            assert!(!wait_all(events.iter(), 0));
            assert_ne!(unsafe { SetEvent(event.as_raw_handle()) }, 0);
        }
        assert!(wait_all(events[..1].iter(), 0));
        assert!(wait_all(events.iter(), 0));
    }

    #[test]
    fn review_mapping_handle_is_readonly_and_not_inherited() {
        use crate::comparison::image::{self, Image, ImageRef};
        use windows_sys::Win32::System::Memory::{FILE_MAP_WRITE, MapViewOfFile};
        // Duplicate into our own process for a synthetic handoff. No UI runs.
        let pid = unsafe { GetCurrentProcessId() };
        let raw = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, pid) };
        assert!(!raw.is_null());
        let target = UiChild {
            pid,
            process: unsafe { OwnedHandle::from_raw_handle(raw) },
            job: create_job().unwrap(),
            stdin: None,
            stdout: None,
        };
        let section = image::create(1, 1, |_, _| Ok(())).unwrap();
        let handle = target.share_readonly_mapping(&section).unwrap();
        drop(section);
        let mut flags = 0;
        assert_ne!(
            unsafe { GetHandleInformation(handle as HANDLE, &mut flags) },
            0
        );
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
        let view = unsafe { MapViewOfFile(handle as HANDLE, FILE_MAP_WRITE, 0, 0, 1) };
        assert!(view.Value.is_null());
        let image = Image::open(ImageRef {
            handle,
            width: 1,
            height: 1,
        })
        .unwrap();
        assert_eq!(image.pixels().len(), 4);
    }

    // Only invoked as the isolated stand-in below. A finite lifetime also
    // protects the runner if it discovers a broken ownership contract.
    #[test]
    #[ignore = "child of owner_exit_reaps_ui"]
    fn ui_stub() {
        if std::env::var_os(OWNER).is_none() {
            return;
        }
        if std::env::args().any(|v| v == "--nocapture") {
            let mut bytes = [0; 2];
            io::stdin().read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, b"A1");
            println!("\nawake");
        }
        std::thread::sleep(Duration::from_secs(12));
    }

    fn owner(exe: &Path) {
        let mut args = vec!["--exact", "ui_process::tests::ui_stub", "--ignored"];
        let plain = UiChild::spawn(exe, &args, false).unwrap();
        args.push("--nocapture");
        let mut warm = UiChild::spawn(exe, &args, true).unwrap();
        warm.stdin.as_mut().unwrap().write_all(b"A1").unwrap();
        assert!(
            BufReader::new(warm.stdout.as_mut().unwrap())
                .lines()
                .any(|line| line.unwrap() == "awake")
        );
        // A second UI can already be live while the first one is retiring.
        for ui in [&plain, &warm] {
            let check = |process| unsafe {
                let mut member = 0;
                assert_ne!(
                    IsProcessInJob(process, ui.job.as_raw_handle(), &mut member),
                    0
                );
                member != 0
            };
            assert!(check(ui.process.as_raw_handle()));
            assert!(!check(unsafe { GetCurrentProcess() }));
        }
        println!("\nchildren {} {}", plain.id(), warm.id());
        io::stdout().flush().unwrap();
        std::thread::sleep(Duration::from_secs(8));
    }

    #[test]
    fn owner_exit_reaps_ui() {
        let exe = std::env::current_exe().unwrap();
        if std::env::var_os(OWNER).is_some() {
            return owner(&exe);
        }
        let mut host = Command::new(exe)
            .args([
                "--exact",
                "ui_process::tests::owner_exit_reaps_ui",
                "--nocapture",
            ])
            .env(OWNER, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let children = BufReader::new(host.stdout.take().unwrap())
            .lines()
            .find_map(|line| line.unwrap().strip_prefix("children ").map(str::to_owned));
        let Some(children) = children else {
            panic!("owner failed before handshake: {:?}", host.wait());
        };
        let processes: Vec<_> = children
            .split_whitespace()
            .map(|id| unsafe {
                let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, id.parse().unwrap());
                assert!(!process.is_null());
                assert_eq!(WaitForSingleObject(process, 0), WAIT_TIMEOUT);
                OwnedHandle::from_raw_handle(process)
            })
            .collect();
        host.kill().unwrap();
        assert!(!host.wait().unwrap().success());
        assert_eq!(processes.len(), 2);
        for process in processes {
            assert_eq!(
                unsafe { WaitForSingleObject(process.as_raw_handle(), 1000) },
                WAIT_OBJECT_0
            );
        }
    }
}
