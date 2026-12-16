use super::{Command, Duration, Instant, io, sleep, snapshot};
use platform_win::{LAYOUT_HOST, REOPEN, UI_PID, secondary, wide};
use std::{os::windows::process::CommandExt, ptr::null_mut};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

fn find(pid: u32, host: bool) -> HWND {
    let title = wide("Highlighter");
    let mut hwnd = null_mut();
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

fn measure(inline: bool, round: u32, warm: bool, attempts: u32, expire: bool) -> io::Result<()> {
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
        .spawn()?;
    let pid = child.id();
    let result = unsafe {
        (|| {
            let host = wait_window(pid, true)?;
            sleep(Duration::from_millis(100));
            let base = snapshot(pid)?;
            let mut previous_ui = None;
            for attempt in 0..attempts {
                let start = Instant::now();
                let mut reply = 0;
                for msg in [REOPEN, UI_PID] {
                    if SendMessageTimeoutW(
                        host,
                        msg,
                        0,
                        0,
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        1500,
                        &mut reply,
                    ) == 0
                    {
                        return Err(io::Error::other("host timeout"));
                    }
                }
                if warm
                    && (reply == 0
                        || reply == pid as usize
                        || previous_ui.is_some_and(|p| p != reply))
                {
                    return Err(io::Error::other("unexpected warm process change"));
                }
                previous_ui = Some(reply);
                let window = wait_window(reply as _, false)?;
                let elapsed = start.elapsed().as_micros();
                let mut rect = RECT::default();
                if GetWindowRect(window, &mut rect) == 0
                    || rect.left < screen.left
                    || rect.top < screen.top
                    || rect.right > screen.right
                    || rect.bottom > screen.bottom
                {
                    return Err(io::Error::other("outside secondary"));
                }
                sleep(Duration::from_millis(300));
                let opened = snapshot(pid)?;
                PostMessageW(window, WM_CLOSE, 0, 0);
                sleep(Duration::from_millis(600));
                let closed = snapshot(pid)?;
                if IsWindow(window) != 0 || closed.processes != if warm { 2 } else { 1 } {
                    return Err(io::Error::other("window still present"));
                }
                println!(
                    "{label},{round},{attempt},{elapsed},{},{},{},{}",
                    base.private, opened.private, closed.private, opened.processes
                );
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
        let first = round % 2 == 0;
        measure(first, round, false, 2, false)?;
        measure(!first, round, false, 2, false)?;
    }
    Ok(())
}
pub fn warm() -> io::Result<()> {
    measure(false, 0, true, 2, true)
}
pub fn warm_cycles() -> io::Result<()> {
    println!("mode,round,attempt,visible_us,before_bytes,opened_bytes,closed_bytes,process_count");
    for (round, hot) in [33, 33, 34].into_iter().enumerate() {
        measure(false, round as u32, true, hot + 1, round == 2)?;
    }
    Ok(())
}
