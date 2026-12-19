use platform_win::probe;
mod disk;
mod gpu;
mod layout;
mod review;
mod soak;
mod soak_audit;
use std::{
    io::{self, Write},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Diagnostics::ToolHelp::*, ProcessStatus::*, Threading::*},
};

#[derive(Default)]
struct Totals {
    identities: Vec<(u32, u64)>,
    private: usize,
    working: usize,
    handles: u32,
    threads: u32,
    processes: u32,
    cpu: u64,
}
fn ticks(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) + f.dwLowDateTime as u64
}

fn snapshot(root: u32) -> io::Result<Totals> {
    let mut total = Totals::default();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut row = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut rows = vec![];
        let mut ok = Process32FirstW(snap, &mut row);
        while ok != 0 {
            rows.push((row.th32ProcessID, row.th32ParentProcessID, row.cntThreads));
            ok = Process32NextW(snap, &mut row);
        }
        let end = GetLastError();
        CloseHandle(snap);
        if end != ERROR_NO_MORE_FILES {
            return Err(io::Error::from_raw_os_error(end as i32));
        }
        let mut ids = vec![(root, 0)];
        let mut index = 0;
        while index < ids.len() {
            let (id, parent_created) = ids[index];
            index += 1;
            let p = OpenProcess(
                PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE,
                0,
                id,
            );
            if p.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
            let mut times = [FILETIME::default(); 4];
            let mut n = 0;
            let success = K32GetProcessMemoryInfo(
                p,
                (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                size_of_val(&mem) as u32,
            ) != 0
                && GetProcessHandleCount(p, &mut n) != 0
                && GetProcessTimes(
                    p,
                    &mut times[0],
                    &mut times[1],
                    &mut times[2],
                    &mut times[3],
                ) != 0;
            let err = io::Error::last_os_error();
            let state = WaitForSingleObject(p, 0);
            let wait_error = io::Error::last_os_error();
            CloseHandle(p);
            if !success {
                return Err(err);
            }
            // Holding a handle keeps a process object queryable even after exit.
            // Its remaining memory counters cannot represent an idle sample.
            if state == WAIT_FAILED {
                return Err(wait_error);
            }
            if state != WAIT_TIMEOUT {
                return Err(io::Error::other("process exited during sampling"));
            }
            let created = ticks(times[0]);
            if created < parent_created {
                // Stale parent PID from an earlier process with the same ID.
                continue;
            }
            let threads = rows.iter().find(|r| r.0 == id).map(|r| r.2).unwrap_or(0);
            if threads == 0 {
                return Err(io::Error::other(
                    "process missing from live thread snapshot",
                ));
            }
            total.threads += threads;
            for &(pid, parent, _) in &rows {
                if parent == id && !ids.iter().any(|entry| entry.0 == pid) {
                    ids.push((pid, created));
                }
            }
            total.processes += 1;
            total.identities.push((id, created));
            total.cpu += ticks(times[2]) + ticks(times[3]);
            total.handles += n;
            total.private += mem.PrivateUsage;
            total.working += mem.PrivateWorkingSetSize;
        }
    }
    total.identities.sort_unstable();
    Ok(total)
}

fn idle(
    pid: u32,
    seconds: u64,
    temp: Option<&std::path::Path>,
    output: &mut impl Write,
    strict: bool,
) -> io::Result<()> {
    if let Some(path) = temp {
        disk::validate(path)?;
    }
    let mut gpu = gpu::Query::new()
        .map_err(|code| eprintln!("GPU unavailable 0x{code:08x}"))
        .ok();
    let start = Instant::now();
    let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as f64;
    let mut previous = None;
    let mut root = None;
    let wall = std::time::SystemTime::now();
    writeln!(
        output,
        "elapsed_ms,private_bytes,private_ws,cpu_pct,threads,handles,processes,cpu_ticks,gpu_dedicated_bytes,gpu_shared_bytes,gpu_busiest_pct,temp_file_bytes"
    )?;
    for i in 0..=seconds {
        sleep(Duration::from_secs(i).saturating_sub(start.elapsed()));
        if strict
            && wall
                .elapsed()
                .map_err(io::Error::other)?
                .abs_diff(Duration::from_secs(i))
                > Duration::from_secs(1)
        {
            return Err(io::Error::other(format!("clock discontinuity at {i}s")));
        }
        let t = snapshot(pid)?;
        let identity = t.identities.iter().find(|p| p.0 == pid).copied();
        if i > 0 && root != identity {
            return Err(io::Error::other("root process changed"));
        }
        root = identity;
        let now = start.elapsed().as_secs_f64();
        let ids: Vec<_> = t.identities.iter().map(|p| p.0).collect();
        let [dedicated, shared, mut engine] = gpu
            .as_mut()
            .and_then(|g| {
                g.collect(&ids)
                    .map_err(|code| eprintln!("GPU sample {i} 0x{code:08x}"))
                    .ok()
            })
            .unwrap_or([f64::NAN; 3]);
        let bytes = temp.map_or(f64::NAN, |p| {
            disk::usage(p).map(|n| n as f64).unwrap_or_else(|e| {
                eprintln!("disk sample {i}: {e}");
                f64::NAN
            })
        });
        let cpu = match previous {
            Some((old, time, identities))
                if identities == t.identities && t.cpu >= old && now > time =>
            {
                (t.cpu - old) as f64 / 100000.0 / (now - time) / cores
            }
            _ => {
                engine = f64::NAN;
                f64::NAN
            }
        };
        writeln!(
            output,
            "{:.2},{},{},{:.6},{},{},{},{},{dedicated:.0},{shared:.0},{engine:.6},{bytes:.0}",
            now * 1000.,
            t.private,
            t.working,
            cpu,
            t.threads,
            t.handles,
            t.processes,
            t.cpu
        )?;
        previous = Some((t.cpu, now, t.identities));
        output.flush()?;
    }
    Ok(())
}

fn runs(duration: Option<u64>) -> io::Result<()> {
    let host = std::env::current_exe()?.with_file_name("highlighter-host.exe");
    if duration.is_none() {
        println!("kind,round,index,us,status");
    }
    for i in 0..if duration.is_some() { 1 } else { 30 } {
        let start = Instant::now();
        let mut child = Command::new(&host)
            .arg("--bench")
            .args(duration.is_none().then_some("--test-hotkey"))
            .spawn()?;
        let pid = child.id();
        let result = (|| {
            let ready = loop {
                if let Some(r) = probe(pid, false) {
                    break r;
                }
                if child.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(5) {
                    break 0;
                }
                sleep(Duration::from_millis(1))
            };
            if let Some(seconds) = duration {
                if ready != 1 {
                    return Err(io::Error::other("host unavailable"));
                }
                idle(pid, seconds, None, &mut io::stdout(), false)?;
            } else {
                let round = i / 10 + 1;
                println!(
                    "launch,{round},{i},{},{}",
                    start.elapsed().as_micros(),
                    status(ready)
                );
                if ready == 2 && i % 10 == 9 {
                    for j in 0..if round == 3 { 34 } else { 33 } {
                        let t = Instant::now();
                        let r = probe(pid, false).unwrap_or_default();
                        println!("menu,{round},{j},{},{}", t.elapsed().as_micros(), status(r));
                    }
                }
            }
            Ok(())
        })();
        let _ = probe(pid, true);
        let until = Instant::now() + Duration::from_secs(2);
        while child.try_wait()?.is_none() {
            if Instant::now() > until {
                child.kill()?;
                child.wait()?;
                return Err(io::Error::other("exit timeout"));
            }
            sleep(Duration::from_millis(5));
        }
        result?;
    }
    Ok(())
}

fn status(r: usize) -> &'static str {
    match r {
        2 => "ok",
        3 => "conflict",
        0 => "timeout_or_exit",
        _ => "invalid",
    }
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    // Offline review must not initialize the desktop or start any probes.
    if let [command, paths @ ..] = args.as_slice()
        && command == "review"
    {
        return review::run(paths);
    }
    platform_win::initialize().map_err(io::Error::other)?;
    match args.as_slice() {
        [v] if v == "soak" || v == "soak-smoke" => soak::run(v == "soak-smoke"),
        [v, path] if v == "audit-soak" => soak_audit::run(std::path::Path::new(path)),
        [v] if v == "warm" => layout::warm(),
        [v] if v == "warm-cycles" => layout::warm_cycles(),
        [v] if v == "warm-boundary" => layout::warm_boundary(),
        [v, n] if v == "layouts" => layout::compare(n.parse().map_err(io::Error::other)?),
        [v] if v == "launch" => runs(None),
        [v, s] if v == "idle" => runs(Some(s.parse().map_err(io::Error::other)?)),
        [v, pid, s] if v == "observe" => idle(
            pid.parse().map_err(io::Error::other)?,
            s.parse().map_err(io::Error::other)?,
            None,
            &mut io::stdout(),
            false,
        ),
        [v, pid, s, path] if v == "observe" => idle(
            pid.parse().map_err(io::Error::other)?,
            s.parse().map_err(io::Error::other)?,
            Some(std::path::Path::new(path)),
            &mut io::stdout(),
            false,
        ),
        _ => Err(io::Error::other(
            "launch | idle SECONDS | observe PID SECONDS [.tmp-dir] | layouts N | warm | warm-cycles | warm-boundary | soak | soak-smoke | audit-soak FILE.csv | review CURRENT.json [BASELINE.json]",
        )),
    }
}
#[test]
fn self_sample() {
    let t = snapshot(std::process::id()).unwrap();
    assert!(t.private > 0 && t.working > 0 && t.handles > 0 && t.threads > 0);
    assert_ne!(status(3), "ok");
}

#[test]
fn an_exited_process_is_not_an_idle_sample() {
    use std::{os::windows::process::CommandExt, process::Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .creation_flags(0x08000000)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(snapshot(child.id()).is_err());
    drop(child);
}
