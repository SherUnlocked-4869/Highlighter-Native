//! Local, bounded tray soak. The process handle is not inherited by the host.
use super::{Command, Duration, Instant, Write, idle, io, probe, sleep};
use std::{
    fs::File,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    ptr::null,
    time::SystemTime,
};
use windows_sys::Win32::System::JobObjects::*;

fn job() -> io::Result<OwnedHandle> {
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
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
        Ok(handle)
    }
}

pub fn run(smoke: bool) -> io::Result<()> {
    let seconds = if smoke { 3 } else { 8 * 3600 };
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    let base = format!("tray-{stamp}");
    let mut csv = File::create_new(format!("{base}.csv"))?;
    let mut state = File::create_new(format!("{base}.txt"))?;
    writeln!(state, "duration_s={seconds} start_unix={stamp}")?;
    let job = job()?;
    let exe = std::env::current_exe()?.with_file_name("highlighter-host.exe");
    let mut launch = Command::new(exe);
    launch
        .args(["--bench", "--soak"])
        .creation_flags(0x08000000);
    if smoke {
        launch.arg("--smoke");
    }
    let mut child = launch.spawn()?;
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        let error = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let pid = child.id();
    let result = (|| {
        let start = Instant::now();
        while probe(pid, false) != Some(1) {
            if child.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(5) {
                return Err(io::Error::other("tray unavailable"));
            }
            sleep(Duration::from_millis(20));
        }
        writeln!(state, "ready")?;
        idle(pid, seconds, None, &mut csv, true)?;
        if probe(pid, false) != Some(1) {
            return Err(io::Error::other("final probe failed"));
        }
        Ok(())
    })();
    if child.try_wait()?.is_none() {
        let _ = probe(pid, true);
    }
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(3) {
            writeln!(state, "exit_timeout")?;
            return Err(io::Error::other("host did not exit"));
        }
        sleep(Duration::from_millis(20));
    };
    writeln!(state, "host_exit={status} sampling={result:?}")?;
    result?;
    if !status.success() {
        return Err(io::Error::other("abnormal host exit"));
    }
    writeln!(state, "samples_complete={}", seconds + 1)
}
