// Stage A. Monitor capture is opt-in and only the verified chart can leave memory.
mod capture;
use platform_win::{secondary, wide};
mod playback;
mod recovery;
use std::{
    cell::Cell,
    fs,
    io::{self, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, Storage::Xps::PrintWindow, System::LibraryLoader::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};
const WIDTH: i32 = 640;
const HEIGHT: i32 = 360;
const FPS: u32 = 15;
const CLASS: *const u16 = w!("Highlighter.Native.MediaChart");
thread_local! {static FRAME:Cell<u32>=const{Cell::new(0)};}

fn paint(dc: HDC) {
    let n = FRAME.get();
    let text = wide(&format!(
        "Highlighter    /    {n:05}     {:02}:{:02}",
        n / FPS / 60,
        n / FPS % 60
    ));
    unsafe {
        let old = SelectObject(dc, GetStockObject(DC_BRUSH));
        let mut r = RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        SetDCBrushColor(dc, 0x302216);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        SetTextColor(dc, 0xffffff);
        SetBkMode(dc, TRANSPARENT as _);
        TextOutW(dc, 40, 100, text.as_ptr(), text.len() as i32 - 1);
        r.left = 40;
        r.right = 600;
        r.top = 160;
        r.bottom = 180;
        SetDCBrushColor(dc, 0x5d4731);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        r.right = 40 + ((n % FPS) * 560 / FPS) as i32;
        SetDCBrushColor(dc, 0x55cfff);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        if n.is_multiple_of(FPS) {
            PatBlt(dc, 40, 210, 40, 40, WHITENESS);
        }
        for bit in 0..24 {
            if n & (1 << bit) != 0 {
                PatBlt(dc, 40 + bit * 20, 280, 16, 16, WHITENESS);
            }
        }
        SelectObject(dc, old);
    }
}
unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_PRINTCLIENT => paint(wp as HDC),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(dc);
                EndPaint(hwnd, &ps);
            }
            WM_DISPLAYCHANGE => {
                DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
struct Chart {
    hwnd: HWND,
    dc: HDC,
    old: HGDIOBJ,
    bmp: HBITMAP,
    bits: *mut u8,
}
impl Chart {
    fn new() -> io::Result<Self> {
        let screen = secondary().ok_or(io::Error::other("secondary required"))?;
        if screen.right - screen.left < WIDTH || screen.bottom - screen.top < HEIGHT {
            return Err(io::Error::other("secondary too small"));
        }
        unsafe {
            let inst = GetModuleHandleW(null_mut());
            let wc = WNDCLASSW {
                hInstance: inst,
                lpszClassName: CLASS,
                lpfnWndProc: Some(callback),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Highlighter · Media"),
                WS_POPUP,
                (screen.left + screen.right - WIDTH) / 2,
                (screen.top + screen.bottom - HEIGHT) / 2,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                inst,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biWidth: WIDTH,
                    biHeight: -HEIGHT,
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biBitCount: 32,
                    biPlanes: 1,
                    ..Default::default()
                },
                ..Default::default()
            };
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let chart = Self {
                hwnd,
                dc,
                old,
                bmp,
                bits: bits.cast(),
            };
            if old.is_null() || bits.is_null() {
                return Err(io::Error::other("DIB allocation failed"));
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(chart)
        }
    }
    fn capture(&mut self, n: u32) -> io::Result<&[u8]> {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if IsWindow(self.hwnd) == 0 {
                return Err(io::Error::other("source closed"));
            }
            FRAME.set(n);
            InvalidateRect(self.hwnd, null_mut(), 0);
            UpdateWindow(self.hwnd);
            if PrintWindow(self.hwnd, self.dc, 1) == 0 {
                return Err(io::Error::other("window capture failed"));
            }
            GdiFlush();
            let bytes = std::slice::from_raw_parts(self.bits, (WIDTH * HEIGHT * 4) as usize);
            if (bytes[((220 * WIDTH + 50) * 4) as usize] > 230) != n.is_multiple_of(FPS) {
                return Err(io::Error::other("flash mismatch"));
            }
            Ok(bytes)
        }
    }
}
impl Drop for Chart {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}
fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.creation_flags(0x08000000)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
    c
}
fn verify(path: &str) -> io::Result<()> {
    let status = Command::new("ffprobe")
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height,start_time:format=duration",
            "-of",
            "compact",
            path,
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::other("probe failed"));
    }
    if !ffmpeg()
        .args([
            "-xerror", "-i", path, "-map", "0:v", "-map", "0:a", "-f", "null", "-",
        ])
        .status()?
        .success()
    {
        return Err(io::Error::other("decode failed"));
    }
    Ok(())
}
fn scheduled(frame: u32) -> Duration {
    Duration::from_secs_f64(frame as f64 / FPS as f64)
}
fn run(seconds: u32, interrupt: bool, monitor: Option<bool>) -> io::Result<()> {
    let _runtime = monitor.map(|_| capture::Runtime::start()).transpose()?;
    let mut chart = Chart::new()?;
    let mut source = monitor
        .map(|m| capture::Source::open(chart.hwnd, m))
        .transpose()?;
    let mut stamps = Vec::new();
    if let Some(s) = &mut source {
        s.read(chart.capture(0xffffff)?)?;
    }
    let root = format!(".tmp-record-{}", std::process::id());
    fs::create_dir(&root)?;
    let path = format!("{root}/capture.webm");
    let mut journal = recovery::Journal::create(&root)?;
    println!("recording={path}");
    let mut enc = ffmpeg()
        .args([
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
            "640x360",
            "-framerate",
            "15",
            "-i",
            "pipe:0",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.2*sin(2*PI*880*t)*lt(mod(t\\,1)\\,0.067):s=48000",
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-threads",
            "2",
            "-lag-in-frames",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "15",
            "-c:a",
            "libopus",
            // Limit the span of one unflushed cluster. Encoder and pipe queues
            // can still lose frames, so measure the decoded prefix after repair.
            "-cluster_time_limit",
            "50",
            "-flush_packets",
            "1",
            "-shortest",
            "-t",
            &seconds.to_string(),
            &path,
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    let mut pipe = enc.stdin.take().unwrap();
    let start = Instant::now();
    let mut paused = Duration::ZERO;
    let mut late = 0;
    let mut pauses = 0;
    let mut submitted = 0;
    let result = (|| -> io::Result<()> {
        for n in 0..seconds * FPS {
            if n > 0 && n.is_multiple_of(seconds * FPS / 11) && pauses < 10 {
                let p = Instant::now();
                sleep(Duration::from_millis(100));
                paused += p.elapsed();
                pauses += 1;
            }
            let deadline = start + paused + scheduled(n);
            sleep(deadline.saturating_duration_since(Instant::now()));
            let frame = chart.capture(n)?;
            let frame = if let Some(s) = &mut source {
                let (verified, stamp) = s.read(frame)?;
                stamps.push((n, stamp, paused.as_micros(), deadline.elapsed().as_micros()));
                verified
            } else {
                frame
            };
            if deadline.elapsed() > scheduled(1) {
                late += 1;
            }
            pipe.write_all(frame)?;
            submitted = n + 1;
            if submitted.is_multiple_of(FPS) {
                journal.checkpoint(&path, submitted)?;
            }
        }
        Ok(())
    })();
    if interrupt || result.is_err() {
        let _ = enc.kill();
    }
    drop(pipe);
    if let Some(s) = source.take() {
        println!("wgc_rejected={}", s.rejected);
        drop(s);
    }
    drop(chart);
    let stop = Instant::now();
    let status = loop {
        if let Some(status) = enc.try_wait()? {
            break status;
        }
        if stop.elapsed() > Duration::from_secs(10) {
            let _ = enc.kill();
            enc.wait()?;
            journal.checkpoint(&path, submitted)?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "encoder shutdown timed out",
            ));
        }
        sleep(Duration::from_millis(5));
    };
    journal.checkpoint(&path, submitted)?;
    result?;
    if let Some(&(_, origin, _, _)) = stamps.first() {
        let mut file = fs::File::create_new(format!("{root}/timing.csv"))?;
        writeln!(file, "frame,source_us,pause_us,ready_late_us")?;
        for (n, t, p, late) in stamps {
            writeln!(file, "{n},{},{p},{late}", (t - origin) / 10)?;
        }
    }
    println!(
        "path={path} frames={} late={late} pauses={pauses} wall_ms={} pause_ms={}",
        seconds * FPS,
        start.elapsed().as_millis(),
        paused.as_millis()
    );
    if interrupt {
        let recovered = recovery::restore(&path, Some(submitted))?;
        let missing = submitted
            .checked_sub(recovered)
            .ok_or(io::Error::other("unexpected extra frames"))?;
        println!(
            "submitted={submitted} verified_ids={recovered} missing={missing} video_tail_ms={:.3}",
            scheduled(missing).as_secs_f64() * 1000.
        );
        Ok(())
    } else if status.success() {
        verify(&path)?;
        playback::sequence(&path, seconds * FPS)
    } else {
        Err(io::Error::other("encode failed"))
    }
}
fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    match std::env::args().nth(1).as_deref() {
        Some("--replay") => playback::replay(),
        Some("--sync") => playback::sync(),
        Some("--recover") => {
            let recovered = recovery::restore(&playback::source()?, None)?;
            println!("verified_ids={recovered}");
            Ok(())
        }
        Some("--short") => run(4, false, None),
        Some("--interrupt") => run(7, true, None),
        Some("--wgc-interrupt") => run(7, true, Some(false)),
        Some("--ten-minutes") => run(600, false, None),
        Some("--wgc-window") => run(4, false, Some(false)),
        Some("--wgc-region") => run(4, false, Some(true)),
        Some("--wgc-ten-minutes") => run(600, false, Some(false)),
        _ => Err(io::Error::other(
            "--short | --interrupt | --ten-minutes | --wgc-window | --wgc-region | --wgc-ten-minutes | --wgc-interrupt | --recover FILE",
        )),
    }
}
#[test]
fn timeline() {
    assert_eq!(scheduled(9000), Duration::from_secs(600));
    assert!(scheduled(1) < scheduled(2))
}
