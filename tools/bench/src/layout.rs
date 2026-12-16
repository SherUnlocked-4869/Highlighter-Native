use super::{Command, Duration, Instant, io, sleep, snapshot};
use platform_win::{LAYOUT_HOST, REOPEN, UI_PID, secondary, wide};
use std::{os::windows::process::CommandExt, ptr::null_mut};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

fn find(pid: u32, host: bool) -> HWND {
    find_after(pid, host, null_mut())
}

fn find_after(pid: u32, host: bool, mut hwnd: HWND) -> HWND {
    let title = wide("Highlighter");
    unsafe {
        loop {
            hwnd = if host {
                FindWindowExW(null_mut(), hwnd, LAYOUT_HOST, null_mut())
            } else {
                FindWindowExW(null_mut(), hwnd, null_mut(), title.as_ptr())
            };
            let mut actual = 0;
            if hwnd.is_null()
                || (GetWindowThreadProcessId(hwnd, &mut actual) != 0
                    && actual == pid
                    && (host || IsWindowVisible(hwnd) != 0))
            {
                return hwnd;
            }
        }
    }
}

fn wait_window(pid: u32, host: bool) -> io::Result<HWND> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let hwnd = find(pid, host);
        if !hwnd.is_null() {
            return Ok(hwnd);
        }
        sleep(Duration::from_millis(3))
    }
    Err(io::Error::other("visible window timed out"))
}

fn reopen(host: HWND, burst: usize) -> io::Result<u32> {
    let mut reply = 0;
    for msg in std::iter::repeat_n(REOPEN, burst).chain([UI_PID]) {
        if unsafe {
            SendMessageTimeoutW(
                host,
                msg,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                1500,
                &mut reply,
            )
        } == 0
        {
            return Err(io::Error::other("host timeout"));
        }
    }
    Ok(reply as u32)
}

fn in_bounds(window: HWND, screen: &RECT) -> io::Result<()> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut rect) } == 0
        || rect.left < screen.left
        || rect.top < screen.top
        || rect.right > screen.right
        || rect.bottom > screen.bottom
    {
        return Err(io::Error::other("outside secondary"));
    }
    Ok(())
}

enum Mode {
    Inline,
    Split,
    Warm,
    Boundary,
}
fn measure(mode: Mode, round: u32, attempts: u32, expire: bool) -> io::Result<()> {
    let inline = matches!(mode, Mode::Inline);
    let warm = matches!(mode, Mode::Warm | Mode::Boundary);
    let boundary = matches!(mode, Mode::Boundary);
    let screen = secondary().ok_or(io::Error::other("no secondary"))?;
    let label = if inline {
        "inline"
    } else if warm {
        "warm"
    } else {
        "split"
    };
    let path = std::env::current_exe()?.with_file_name(if inline {
        "highlighter-native.exe"
    } else {
        "highlighter-host.exe"
    });
    let mut child = Command::new(path)
        .creation_flags(0x08000000)
        .arg("--layout-probe")
        .args(inline.then_some("--embedded"))
        .args(warm.then_some("--warm"))
        .args(boundary.then_some("--expiry-probe"))
        .spawn()?;
    let pid = child.id();
    let result = unsafe {
        (|| {
            let host = wait_window(pid, true)?;
            sleep(Duration::from_millis(100));
            let base = snapshot(pid)?;
            let mut previous_ui = None;
            let mut reused_prior = false;
            let mut replaced_prior = false;
            let mut gpu = if warm && !boundary {
                super::gpu::Query::new().ok()
            } else {
                None
            };
            for attempt in 0..attempts {
                let delay_ms = if boundary && attempt != 0 {
                    [5, 270, 335, 345, 349, 350, 351, 356, 370, 440][(attempt as usize - 1) % 10]
                } else {
                    0
                };
                let before_wait = Instant::now();
                sleep(Duration::from_millis(delay_ms));
                let waited = before_wait.elapsed().as_micros();
                let start = Instant::now();
                let reply = reopen(host, if boundary { 16 } else { 1 })?;
                if warm
                    && (reply == 0
                        || reply == pid
                        || (!boundary && previous_ui.is_some_and(|p| p != reply)))
                {
                    return Err(io::Error::other("unexpected warm process change"));
                }
                let reused = previous_ui.replace(reply) == Some(reply);
                let window = wait_window(reply, false)?;
                let elapsed = start.elapsed().as_micros();
                in_bounds(window, &screen)?;
                if boundary {
                    if attempt > 0 {
                        reused_prior |= reused;
                        replaced_prior |= !reused;
                    }
                    // Remain visible beyond the previous expiry on every trial.
                    sleep(Duration::from_millis(410));
                    if find(reply, false) != window
                        || !find_after(reply, false, window).is_null()
                        || snapshot(pid)?.processes != 2
                    {
                        return Err(io::Error::other("lost or duplicate UI"));
                    }
                    if PostMessageW(window, WM_CLOSE, 0, 0) == 0 {
                        return Err(io::Error::other("close failed"));
                    }
                    let close = Instant::now();
                    while IsWindow(window) != 0 {
                        if close.elapsed() > Duration::from_secs(2) {
                            return Err(io::Error::other("close timeout"));
                        }
                        sleep(Duration::from_millis(1));
                    }
                    println!("{round},{attempt},{delay_ms},{waited},{reused},{elapsed}");
                    continue;
                }
                sleep(Duration::from_millis(300));
                let opened = snapshot(pid)?;
                PostMessageW(window, WM_CLOSE, 0, 0);
                sleep(Duration::from_millis(600));
                let closed = snapshot(pid)?;
                if IsWindow(window) != 0 || closed.processes != if warm { 2 } else { 1 } {
                    return Err(io::Error::other("window still present"));
                }
                print!(
                    "{label},{round},{attempt},{elapsed},{},{},{},{}",
                    base.private, opened.private, closed.private, opened.processes
                );
                if warm {
                    let [dedicated, shared, _] = gpu
                        .as_mut()
                        .and_then(|g| g.collect(&[pid, reply]).ok())
                        .unwrap_or([f64::NAN; 3]);
                    print!(
                        ",{},{},{},{dedicated:.0},{shared:.0}",
                        closed.working, closed.handles, closed.threads
                    );
                }
                println!();
            }
            if boundary {
                sleep(Duration::from_millis(1000));
                if snapshot(pid)?.processes != 1 {
                    return Err(io::Error::other("idle process not retired"));
                }
                if !reused_prior || !replaced_prior {
                    return Err(io::Error::other("both sides of expiry must be exercised"));
                }
            }
            if expire {
                sleep(Duration::from_secs(61));
                let end = snapshot(pid)?;
                eprintln!(
                    "after_61s_private_bytes={} processes={}",
                    end.private, end.processes
                );
                if end.processes != 1 {
                    return Err(io::Error::other("UI did not expire"));
                }
            }
            Ok(())
        })()
    };
    unsafe {
        let h = find(pid, true);
        if !h.is_null() {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(4) {
            child.kill()?;
            child.wait()?;
            return Err(io::Error::other("host shutdown timeout"));
        }
        sleep(Duration::from_millis(10))
    }
    result
}
pub fn compare(rounds: u32) -> io::Result<()> {
    println!("mode,round,attempt,visible_us,before_bytes,opened_bytes,closed_bytes,process_count");
    for round in 0..rounds {
        let order = if round % 2 == 0 {
            [Mode::Inline, Mode::Split]
        } else {
            [Mode::Split, Mode::Inline]
        };
        for mode in order {
            measure(mode, round, 2, false)?;
        }
    }
    Ok(())
}
pub fn warm() -> io::Result<()> {
    measure(Mode::Warm, 0, 2, true)
}
pub fn warm_cycles() -> io::Result<()> {
    println!(
        "mode,round,attempt,visible_us,before_bytes,opened_bytes,closed_bytes,process_count,closed_private_ws,closed_handles,closed_threads,gpu_dedicated_bytes,gpu_shared_bytes"
    );
    for (round, hot) in [33, 33, 34].into_iter().enumerate() {
        measure(Mode::Warm, round as u32, hot + 1, round == 2)?;
    }
    Ok(())
}
pub fn warm_boundary() -> io::Result<()> {
    println!("round,attempt,requested_ms,waited_us,reused,visible_us");
    for round in 0..3 {
        measure(Mode::Boundary, round, 11, false)?;
    }
    Ok(())
}
