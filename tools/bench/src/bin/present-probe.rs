//! Measure a rendered change from an owned UI process at the compositor boundary.
//! Only in-memory RGB comparisons. Never posts to other windows or activates the app.
use std::{
    io,
    process::{Child, Command},
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmFlush, Gdi::*},
    Storage::Xps::PrintWindow,
    UI::WindowsAndMessaging::*,
};
const LIMIT: Duration = Duration::from_secs(4);
const W: i32 = 184;
const H: i32 = 44;
struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    ptr: *const u32,
    w: i32,
    h: i32,
}
impl Buffer {
    fn new(w: i32, h: i32) -> io::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let buf = Self {
                dc,
                bmp,
                old,
                ptr: bits.cast(),
                w,
                h,
            };
            if bits.is_null() || old.is_null() {
                return Err(io::Error::other("DIB failed"));
            }
            Ok(buf)
        }
    }
    fn label(&self, x: i32, y: i32) -> io::Result<Vec<u32>> {
        if x < 0 || y < 0 || x + W > self.w || y + H > self.h {
            return Err(io::Error::other("label outside window"));
        }
        let mut rgb = Vec::with_capacity((W * H) as usize);
        unsafe {
            if GdiFlush() == 0 {
                return Err(io::Error::other("flush failed"));
            }
            for row in y..y + H {
                let line = std::slice::from_raw_parts(
                    self.ptr.add((row * self.w + x) as usize),
                    W as usize,
                );
                rgb.extend(line.iter().map(|p| p & 0xffffff));
            }
        }
        Ok(rgb)
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
#[path = "present/flow.rs"]
mod flow;
struct Probe {
    child: Child,
    host: HWND,
    ui_pid: u32,
    window: HWND,
    screen: RECT,
    scratch: Buffer,
}
impl Drop for Probe {
    fn drop(&mut self) {
        if !self.host.is_null() && flow::belongs(self.host, self.child.id()) {
            unsafe {
                PostMessageW(self.host, WM_CLOSE, 0, 0);
            }
        } else if self.owned() {
            unsafe {
                PostMessageW(self.window, WM_CLOSE, 0, 0);
            }
        }
        let start = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && start.elapsed() < Duration::from_secs(4)
        {
            sleep(Duration::from_millis(10));
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Probe {
    fn owned(&self) -> bool {
        let mut pid = 0;
        unsafe {
            !self.window.is_null()
                && GetWindowThreadProcessId(self.window, &mut pid) != 0
                && pid == self.ui_pid
        }
    }
    fn start(hosted: bool) -> io::Result<Self> {
        Self::start_with_args(hosted, &[])
    }
    fn start_with_args(hosted: bool, flags: &[&str]) -> io::Result<Self> {
        use std::os::windows::process::CommandExt;
        let screen = platform_win::secondary().ok_or(io::Error::other("no secondary"))?;
        let scratch = Buffer::new(W, H)?;
        let (name, flag) = if hosted {
            ("highlighter-host.exe", "--layout-probe")
        } else {
            ("highlighter-native.exe", "--secondary")
        };
        let exe = std::env::current_exe()?.with_file_name(name);
        let child = Command::new(exe)
            .arg(flag)
            .args(flags)
            .creation_flags(0x08000000)
            .spawn()?;
        let mut p = Self {
            ui_pid: child.id(),
            host: null_mut(),
            child,
            window: null_mut(),
            screen,
            scratch,
        };
        if hosted {
            flow::reopen(&mut p)?;
        }
        p.wait_window()?;
        Ok(p)
    }
    fn wait_window(&mut self) -> io::Result<()> {
        let until = Instant::now() + LIMIT;
        let title = platform_win::wide("Highlighter");
        self.window = null_mut();
        unsafe {
            while Instant::now() < until && self.child.try_wait()?.is_none() {
                self.window = FindWindowExW(null_mut(), self.window, null_mut(), title.as_ptr());
                if self.owned() && IsWindowVisible(self.window) != 0 {
                    self.rect()?;
                    return Ok(());
                }
                sleep(Duration::from_millis(2));
            }
        }
        Err(io::Error::other("window timeout or exit"))
    }
    fn rect(&self) -> io::Result<RECT> {
        let mut r = RECT::default();
        if !self.owned()
            || unsafe { GetWindowRect(self.window, &mut r) } == 0
            || r.left < self.screen.left
            || r.right > self.screen.right
            || r.top < self.screen.top
            || r.bottom > self.screen.bottom
        {
            return Err(io::Error::other("target changed or outside secondary"));
        }
        Ok(r)
    }
    fn origin(r: RECT) -> (i32, i32) {
        (24, (r.bottom - r.top) * 225 / 1000)
    }
    fn reference(&self) -> io::Result<Vec<u32>> {
        let r = self.rect()?;
        let buffer = Buffer::new(r.right - r.left, r.bottom - r.top)?;
        if unsafe { PrintWindow(self.window, buffer.dc, 2) } == 0 {
            return Err(io::Error::other("reference unavailable"));
        }
        let (x, y) = Self::origin(r);
        buffer.label(x, y)
    }
    fn search_references(&self) -> io::Result<(Vec<u32>, Vec<u32>)> {
        sleep(Duration::from_millis(500));
        let empty = self.reference()?;
        self.wait(&empty)?;
        self.filter()?;
        sleep(Duration::from_millis(400));
        let filtered = self.reference()?;
        let changed = empty.iter().zip(&filtered).filter(|(a, b)| a != b).count();
        eprintln!("changed_label_pixels={changed}");
        if changed < 30 {
            return Err(io::Error::other("insufficient change"));
        }
        self.wait(&filtered)?;
        Ok((empty, filtered))
    }
    fn wait(&self, reference: &[u32]) -> io::Result<()> {
        let until = Instant::now() + LIMIT;
        while Instant::now() < until {
            unsafe {
                if DwmFlush() < 0 {
                    return Err(io::Error::other("DWM unavailable"));
                }
                let r = self.rect()?;
                let (x, y) = Self::origin(r);
                let (x, y) = (r.left + x, r.top + y);
                if x + W > r.right || y + H > r.bottom {
                    return Err(io::Error::other("label out of bounds"));
                }
                if [
                    (0, 0),
                    (W - 1, 0),
                    (0, H - 1),
                    (W - 1, H - 1),
                    (W / 2, H / 2),
                ]
                .into_iter()
                .any(|(dx, dy)| {
                    WindowFromPoint(POINT {
                        x: x + dx,
                        y: y + dy,
                    }) != self.window
                }) {
                    continue;
                }
                let dc = GetDC(null_mut());
                if dc.is_null() {
                    return Err(io::Error::other("screen DC unavailable"));
                }
                let ok = BitBlt(self.scratch.dc, 0, 0, W, H, dc, x, y, SRCCOPY);
                ReleaseDC(null_mut(), dc);
                if ok != 0 && self.scratch.label(0, 0)? == reference {
                    return Ok(());
                }
            }
        }
        Err(io::Error::other("visible label timeout"))
    }
    fn post(&self, msg: u32, w: usize, l: isize) -> io::Result<()> {
        self.rect()?;
        if unsafe { PostMessageW(self.window, msg, w, l) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn filter(&self) -> io::Result<()> {
        for unit in "中文".encode_utf16() {
            self.post(WM_CHAR, unit as _, 1)?;
        }
        Ok(())
    }
    fn clear(&self) -> io::Result<()> {
        for _ in 0..2 {
            self.post(WM_KEYDOWN, 8, 0x000e0001)?;
            self.post(WM_KEYUP, 8, 0xc00e0001u32 as _)?;
        }
        Ok(())
    }
}
fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    match std::env::args().nth(1).as_deref() {
        Some("--warm-graphics") => return flow::warm_graphics(false),
        Some("--warm-no-transitions") => return flow::warm_graphics(true),
        _ => {}
    }
    let full = std::env::args_os().nth(1).is_some_and(|s| s == "--series");
    let flow = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--surface-series");
    let (empty, filtered) = {
        let p = Probe::start(false)?;
        let (empty, filtered) = p.search_references()?;
        p.clear()?;
        p.wait(&empty)?;
        (empty, filtered)
    };
    if flow {
        return flow::series(&empty, &filtered);
    }
    println!("round,launch,action,elapsed_us,status");
    let mut failures = 0;
    for round in 0..if full { 3 } else { 1 } {
        for n in 0..if full { 10 } else { 1 } {
            let mut action = "initial";
            let mut start = Instant::now();
            let result = (|| -> io::Result<()> {
                let p = Probe::start(false)?;
                p.wait(&empty)?;
                println!("{round},{n},initial,{},ok", start.elapsed().as_micros());
                action = "interactive";
                p.filter()?;
                p.wait(&filtered)?;
                println!("{round},{n},interactive,{},ok", start.elapsed().as_micros());
                let repeats = if full {
                    3 + usize::from(n < 3 || (round == 2 && n == 3))
                } else {
                    2
                };
                for j in 0..repeats {
                    action = if j % 2 == 0 { "clear" } else { "filter" };
                    start = Instant::now();
                    if j % 2 == 0 {
                        p.clear()?;
                        p.wait(&empty)?;
                    } else {
                        p.filter()?;
                        p.wait(&filtered)?;
                    }
                    println!("{round},{n},{action},{},ok", start.elapsed().as_micros());
                }
                Ok(())
            })();
            if let Err(e) = result {
                failures += 1;
                println!(
                    "{round},{n},{action},{},failed",
                    start.elapsed().as_micros()
                );
                eprintln!("{round}/{n}/{action} {e}");
                if failures >= 3 {
                    return Err(io::Error::other("3 failures; series incomplete"));
                }
            }
        }
    }
    if failures != 0 {
        return Err(io::Error::other("series had failures"));
    }
    Ok(())
}
