//! Send window messages to an owned test host only. No global F1 or mouse capture.
use super::*;
use windows_sys::core::w;

pub(super) fn belongs(hwnd: HWND, pid: u32) -> bool {
    let mut found = 0;
    unsafe { !hwnd.is_null() && GetWindowThreadProcessId(hwnd, &mut found) != 0 && found == pid }
}
fn send(hwnd: HWND, pid: u32, msg: u32, wp: usize, lp: isize) -> io::Result<usize> {
    let mut answer = 0;
    if !belongs(hwnd, pid)
        || unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                wp,
                lp,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                1500,
                &mut answer,
            )
        } == 0
    {
        return Err(io::Error::other("target changed or message timeout"));
    }
    Ok(answer)
}
fn find(pid: u32, class: *const u16) -> io::Result<HWND> {
    let start = Instant::now();
    unsafe {
        let mut h = null_mut();
        while start.elapsed() < LIMIT {
            h = FindWindowExW(null_mut(), h, class, null_mut());
            if belongs(h, pid) {
                return Ok(h);
            }
            if h.is_null() {
                sleep(Duration::from_millis(1));
            }
        }
    }
    Err(io::Error::other("missing lab window"))
}
pub(super) fn reopen(p: &mut Probe) -> io::Result<()> {
    let pid = p.child.id();
    p.host = find(pid, platform_win::LAYOUT_HOST)?;
    send(p.host, pid, platform_win::REOPEN, 0, 0)?;
    let ui = send(p.host, pid, platform_win::UI_PID, 0, 0)?;
    if ui == 0 || ui == pid as usize {
        return Err(io::Error::other("missing UI child"));
    }
    p.ui_pid = ui as u32;
    Ok(())
}

/// Cover both a cancelled idle timer and a reopen after GPU release in
/// a single UI process. The observer is a sibling, outside the sampled tree.
pub(super) fn warm_graphics(no_transitions: bool) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut args = vec!["--warm", "--trim-gpu"];
    if no_transitions {
        args.push("--no-transitions");
    }
    let mut p = Probe::start_with_args(true, &args)?;
    let original_pid = p.ui_pid;
    let (empty, filtered) = p.search_references()?;

    for path in ["immediate", "after_idle"] {
        p.post(WM_CLOSE, 0, 0)?;
        let until = Instant::now() + LIMIT;
        while p.owned() {
            if Instant::now() >= until {
                return Err(io::Error::other("warm close timeout"));
            }
            sleep(Duration::from_millis(5));
        }
        if path == "immediate" {
            sleep(Duration::from_millis(600));
        } else {
            let observer = std::env::current_exe()?.with_file_name("hl-bench.exe");
            let output = Command::new(observer)
                .arg("observe")
                .arg(p.child.id().to_string())
                .arg("3")
                .creation_flags(0x08000000)
                .output()?;
            print!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            if !output.status.success() {
                return Err(io::Error::other("warm observer failed"));
            }
        }
        let start = Instant::now();
        reopen(&mut p)?;
        if p.ui_pid != original_pid {
            return Err(io::Error::other("warm UI process replaced"));
        }
        p.wait_window()?;
        let visible = start.elapsed().as_micros();
        p.wait(&empty)?;
        let initial = start.elapsed().as_micros();
        p.filter()?;
        p.wait(&filtered)?;
        let interactive = start.elapsed().as_micros();
        let foreground = unsafe { GetForegroundWindow() };
        if belongs(foreground, p.child.id()) || belongs(foreground, p.ui_pid) {
            return Err(io::Error::other("foreground stolen"));
        }
        eprintln!("{path} hwnd_us={visible} count_us={initial} filtered_us={interactive}");
        if no_transitions {
            // Isolate the immediate reopen from the GPU reattachment cost.
            break;
        }
    }
    Ok(())
}

fn point(x: i32, y: i32) -> isize {
    ((y as u16 as isize) << 16) | x as u16 as isize
}
fn visible(p: &Probe, h: HWND, x: i32, y: i32, label: &[u32], pin: bool) -> io::Result<()> {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        unsafe {
            if DwmFlush() < 0 || !belongs(h, p.child.id()) {
                return Err(io::Error::other("capture window lost"));
            }
            if WindowFromPoint(POINT { x, y }) != h {
                continue;
            }
            let screen = platform_win::secondary().ok_or(io::Error::other("secondary lost"))?;
            if x - 8 < screen.left
                || y - 48 < screen.top
                || x + 312 > screen.right
                || y + 88 > screen.bottom
            {
                return Err(io::Error::other("unexpected coordinates"));
            }
            let dc = GetDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::other("DC missing"));
            }
            let copied = BitBlt(p.scratch.dc, 0, 0, W, H, dc, x, y, SRCCOPY);
            let stroke = !pin || GetPixel(dc, x + 232, y + 58) == 0x1644cd;
            let caption = !pin || (0..25).any(|j| GetPixel(dc, x + 5, y - 42 + j) == 0x1644cd);
            ReleaseDC(null_mut(), dc);
            if copied != 0 && stroke && caption && p.scratch.label(0, 0)? == label {
                return Ok(());
            }
        }
    }
    Err(io::Error::other(if pin {
        "annotated pin pixel timeout"
    } else {
        "capture pixel timeout"
    }))
}

fn cycle(p: &Probe, initial: &[u32], next: &[u32], filter: bool) -> io::Result<[u128; 3]> {
    let pid = p.child.id();
    let r = p.rect()?;
    let (dx, dy) = Probe::origin(r);
    let (x, y) = (r.left + dx, r.top + dy);
    let (u, v) = (x - 8 - p.screen.left, y - 48 - p.screen.top);
    if u < 0
        || v < 0
        || u + 320 > p.screen.right - p.screen.left
        || v + 136 > p.screen.bottom - p.screen.top
    {
        return Err(io::Error::other("sample does not fit"));
    }
    let start = Instant::now();
    send(p.host, pid, WM_HOTKEY, 1, 0x70 << 16)?;
    let h = find(pid, w!("Highlighter.Native.A.Surface"))?;
    if unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0 } {
        return Err(io::Error::other("unexpected active surface"));
    }
    visible(p, h, x, y, initial, false)?;
    let capture = start.elapsed().as_micros();
    for (msg, lp) in [
        (WM_LBUTTONDOWN, point(u, v)),
        (WM_LBUTTONUP, point(u + 320, v + 136)),
        (WM_LBUTTONDOWN, point(u + 240, v + 106)),
        (WM_LBUTTONUP, point(u + 240, v + 106)),
    ] {
        send(h, pid, msg, 0, lp)?;
    }
    for ch in "中文".encode_utf16() {
        send(h, pid, WM_CHAR, ch as _, 1)?;
    }
    let t = Instant::now();
    send(h, pid, WM_KEYDOWN, 13, 1)?;
    visible(p, h, x, y, initial, true)?;
    let pin = t.elapsed().as_micros();
    let mut bounds = RECT::default();
    if unsafe { GetWindowRect(h, &mut bounds) } == 0
        || (bounds.left, bounds.top, bounds.right, bounds.bottom)
            != (x - 8, y - 48, x + 312, y + 88)
    {
        return Err(io::Error::other("pin shifted"));
    }
    let t = Instant::now();
    send(h, pid, WM_KEYDOWN, 27, 1)?;
    if belongs(h, pid) {
        return Err(io::Error::other("surface not closed"));
    }
    if filter {
        p.filter()?;
    } else {
        p.clear()?;
    }
    p.wait(next)?;
    let back = t.elapsed().as_micros();
    let foreground = unsafe { GetForegroundWindow() };
    if belongs(foreground, pid) || belongs(foreground, p.ui_pid) {
        return Err(io::Error::other("foreground stolen"));
    }
    Ok([capture, pin, back])
}
pub(super) fn series(empty: &[u32], filtered: &[u32]) -> io::Result<()> {
    println!("round,index,capture_us,pin_us,close_to_search_us,status");
    for round in 1..=3 {
        let p = Probe::start(true)?;
        p.wait(empty)?;
        for index in 0..if round == 3 { 34 } else { 33 } {
            let filter = index % 2 == 0;
            let (before, after) = if filter {
                (empty, filtered)
            } else {
                (filtered, empty)
            };
            match cycle(&p, before, after, filter) {
                Ok([a, b, c]) => println!("{round},{index},{a},{b},{c},ok"),
                Err(e) => {
                    println!("{round},{index},,,,failed");
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}
