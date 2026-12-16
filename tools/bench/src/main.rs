use platform_win::probe;
mod layout;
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
        CloseHandle(snap);
        let mut ids = vec![root];
        let mut index = 0;
        while index < ids.len() {
            let id = ids[index];
            index += 1;
            for &(pid, parent, count) in &rows {
                if pid == id {
                    total.threads += count
                }
                if parent == id && !ids.contains(&pid) {
                    ids.push(pid)
                }
            }
            let p = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, id);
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
            CloseHandle(p);
            if !success {
                return Err(err);
            }
            total.processes += 1;
            total.cpu += ticks(times[2]) + ticks(times[3]);
            total.handles += n;
            total.private += mem.PrivateUsage;
            total.working += mem.PrivateWorkingSetSize;
        }
    }
    Ok(total)
}

fn idle(pid: u32, seconds: u64) -> io::Result<()> {
    let start = Instant::now();
    let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as f64;
    let mut previous = None;
    println!("elapsed_ms,private_bytes,private_ws,cpu_pct,threads,handles,processes,cpu_ticks");
    for i in 0..=seconds {
        sleep(Duration::from_secs(i).saturating_sub(start.elapsed()));
        let t = snapshot(pid)?;
        let now = start.elapsed().as_secs_f64();
        let cpu = match previous {
            Some((old, time, count)) if count == t.processes && t.cpu >= old => {
                (t.cpu - old) as f64 / 100000.0 / (now - time) / cores
            }
            _ => f64::NAN,
        };
        println!(
            "{:.2},{},{},{:.6},{},{},{},{}",
            now * 1000.,
            t.private,
            t.working,
            cpu,
            t.threads,
            t.handles,
            t.processes,
            t.cpu
        );
        previous = Some((t.cpu, now, t.processes));
        io::stdout().flush()?;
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
                idle(pid, seconds)?;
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
    platform_win::initialize().map_err(io::Error::other)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [v] if v == "warm" => layout::warm(),
        [v, n] if v == "layouts" => layout::compare(n.parse().map_err(io::Error::other)?),
        [v] if v == "launch" => runs(None),
        [v, s] if v == "idle" => runs(Some(s.parse().map_err(io::Error::other)?)),
        [v, pid, s] if v == "observe" => idle(
            pid.parse().map_err(io::Error::other)?,
            s.parse().map_err(io::Error::other)?,
        ),
        _ => Err(io::Error::other(
            "launch | idle SECONDS | observe PID SECONDS",
        )),
    }
}
#[test]
fn self_sample() {
    let t = snapshot(std::process::id()).unwrap();
    assert!(t.private > 0 && t.working > 0 && t.handles > 0 && t.threads > 0);
    assert_ne!(status(3), "ok");
}
