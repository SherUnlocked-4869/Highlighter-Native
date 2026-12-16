//! A blocked rawvideo pipe cannot be timed out by the thread writing to it.
//! An independent watchdog bounds the encoder, decoder and window lifetime.
use std::{
    fs::File,
    io::{self, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Child, Command, Output, Stdio},
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    time::Duration,
};
use windows_sys::Win32::System::JobObjects::*;

pub struct Guard {
    job: Arc<OwnedHandle>,
    tx: SyncSender<()>,
    expired: Arc<AtomicBool>,
}
impl Guard {
    pub fn start(log: Option<File>) -> io::Result<Self> {
        Self::watch(log, Duration::from_secs(90), false)
    }
    pub fn watch(mut log: Option<File>, limit: Duration, repair: bool) -> io::Result<Self> {
        let handle = unsafe {
            let raw = CreateJobObjectW(null(), null());
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let owned = OwnedHandle::from_raw_handle(raw);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&info) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            owned
        };
        let job = Arc::new(handle);
        let active = job.clone();
        let expired = Arc::new(AtomicBool::new(false));
        let timer = expired.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("motion-timeout".into())
            .spawn(move || {
                loop {
                    match rx.recv_timeout(limit) {
                        Ok(()) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            timer.store(true, Ordering::Release);
                            unsafe {
                                TerminateJobObject(active.as_raw_handle(), 124);
                            }
                            if repair {
                                // A broken FFmpeg pipe normally unwinds the repair immediately.
                                // Keep a hard stop for an unresponsive filesystem or driver.
                                let until = std::time::Instant::now() + Duration::from_secs(2);
                                loop {
                                    match rx.recv_timeout(
                                        until.saturating_duration_since(std::time::Instant::now()),
                                    ) {
                                        Ok(()) => {}
                                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                                    }
                                }
                            }
                            // A blocked volume must not keep the watchdog alive.
                            if let Some(mut log) = log.take() {
                                let (done, wait) = mpsc::channel();
                                let _ = std::thread::Builder::new().spawn(move || {
                                    let _ = writeln!(
                                        log,
                                        "result=timeout idle_ms={}",
                                        limit.as_millis()
                                    );
                                    let _ = done.send(());
                                });
                                let _ = wait.recv_timeout(Duration::from_millis(250));
                            }
                            std::process::exit(124);
                        }
                    }
                }
            })?;
        Ok(Self { job, tx, expired })
    }
    pub fn check(&self) -> io::Result<()> {
        if self.expired.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "motion worker timed out",
            ));
        }
        Ok(())
    }
    pub fn progress(&self) {
        let _ = self.tx.try_send(());
    }
    pub fn spawn(&self, cmd: &mut Command) -> io::Result<Child> {
        self.check()?;
        self.progress();
        let mut child = cmd.spawn()?;
        if unsafe { AssignProcessToJobObject(self.job.as_raw_handle(), child.as_raw_handle()) } == 0
        {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if let Err(error) = self.check() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(child)
    }
    pub fn output(&self, cmd: &mut Command) -> io::Result<Output> {
        self.spawn(
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )?
        .wait_with_output()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    #[test]
    fn watchdog_stops_stalled_worker() {
        if std::env::var_os("MOTION_WATCHDOG_TEST").is_some() {
            let _guard = Guard::watch(None, Duration::from_millis(150), false).unwrap();
            std::thread::sleep(Duration::from_secs(3));
            panic!("worker did not time out");
        }
        let guard = Guard::start(None).unwrap();
        let mut child = guard
            .spawn(
                Command::new(std::env::current_exe().unwrap())
                    .creation_flags(0x08000000)
                    .args(["--exact", "guard::tests::watchdog_stops_stalled_worker"])
                    .env("MOTION_WATCHDOG_TEST", "1")
                    .stdout(Stdio::null()),
            )
            .unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(124));
    }
}
