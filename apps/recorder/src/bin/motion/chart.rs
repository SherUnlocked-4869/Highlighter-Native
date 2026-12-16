//! A standalone Win32 producer. It does not wait for WGC, the encoder or the decoder.
use super::{HEIGHT, WARMUP, WIDTH, code};
use std::{
    io,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(super) const CLASS: *const u16 = w!("Highlighter.Motion.Secondary");
pub(super) fn register_class() -> io::Result<HINSTANCE> {
    unsafe {
        let inst = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: CLASS,
            hInstance: inst,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(inst)
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_DISPLAYCHANGE => {
                DestroyWindow(hwnd);
                PostQuitMessage(WM_DISPLAYCHANGE as i32);
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
struct Canvas {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}

fn fill(dc: HDC, left: i32, top: i32, right: i32, bottom: i32, rgb: u32) {
    unsafe {
        SetDCBrushColor(dc, rgb);
        FillRect(
            dc,
            &RECT {
                left,
                top,
                right,
                bottom,
            },
            GetStockObject(DC_BRUSH),
        );
    }
}
impl Canvas {
    fn open() -> io::Result<Self> {
        let r = platform_win::secondary().ok_or(io::Error::other("secondary required"))?;
        if r.right - r.left < WIDTH || r.bottom - r.top < HEIGHT {
            return Err(io::Error::other(
                "secondary must fit 1080x1920 physical pixels",
            ));
        }
        unsafe {
            let inst = register_class()?;
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Highlighter · WGC 1080p"),
                WS_POPUP,
                (r.left + r.right - WIDTH) / 2,
                (r.top + r.bottom - HEIGHT) / 2,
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
            let screen = GetDC(hwnd);
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, WIDTH, HEIGHT);
            ReleaseDC(hwnd, screen);
            let old = SelectObject(dc, bmp);
            let mut canvas = Self { hwnd, dc, bmp, old };
            if dc.is_null() || bmp.is_null() || old.is_null() {
                return Err(io::Error::other("backbuffer unavailable"));
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            canvas.draw(WARMUP, 60)?;
            Ok(canvas)
        }
    }
    fn draw(&mut self, id: u32, fps: u32) -> io::Result<()> {
        let dc = self.dc;
        let n = if id == WARMUP { 0 } else { id as i32 };
        fill(dc, 0, 0, WIDTH, HEIGHT, 0x241911);
        // 24 frame bits and a check byte. Vertical order here becomes horizontal
        // after a clockwise transpose to the landscape encode raster.
        let bits = code(id);
        for bit in 0..32 {
            let y = HEIGHT - 48 - bit * 32;
            fill(
                dc,
                48,
                y - 24,
                88,
                y,
                if bits & (1 << bit) != 0 { 0xffffff } else { 0 },
            );
        }
        if id != WARMUP && id.is_multiple_of(fps) {
            fill(dc, 112, HEIGHT - 112, 184, HEIGHT - 40, 0xffffff);
        }
        for i in 0..18 {
            let left = 216 + i * 46;
            let y = (n * (6 + i % 5) + i * 101) % 2160 - 240;
            fill(
                dc,
                left,
                y,
                left + 32,
                y + 240,
                if i % 3 == 0 { 0xecc050 } else { 0x946333 },
            );
        }
        let label = platform_win::wide(&format!(
            "Highlighter Native    /    1080p {fps}    /    Frame {id:06}"
        ));
        unsafe {
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as _);
            TextOutW(dc, 210, 62, label.as_ptr(), label.len() as i32 - 1);
            let screen = GetDC(self.hwnd);
            if screen.is_null() {
                return Err(io::Error::other("window closed"));
            }
            let ok = BitBlt(screen, 0, 0, WIDTH, HEIGHT, dc, 0, 0, SRCCOPY);
            let flushed = GdiFlush();
            ReleaseDC(self.hwnd, screen);
            if ok == 0 || flushed == 0 {
                return Err(io::Error::other("chart paint failed"));
            }
        }
        Ok(())
    }
}

pub struct Producer {
    pub hwnd: HWND,
    start: mpsc::SyncSender<Instant>,
    stop: Arc<AtomicBool>,
    last_drawn: Arc<AtomicU32>,
    worker: Option<JoinHandle<io::Result<u32>>>,
}
impl Producer {
    pub fn new(fps: u32, count: u32) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let (start, go) = mpsc::sync_channel::<Instant>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let last_drawn = Arc::new(AtomicU32::new(WARMUP));
        let progress = last_drawn.clone();
        let worker = thread::spawn(move || {
            let mut canvas = match Canvas::open() {
                Ok(view) => view,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return Ok(0);
                }
            };
            if tx.send(Ok(canvas.hwnd as usize)).is_err() {
                return Ok(0);
            }
            let mut origin = None;
            let mut last = None;
            let mut drawn = 0;
            while !cancel.load(Ordering::Relaxed) {
                unsafe {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if msg.message == WM_QUIT {
                            return Err(io::Error::other(
                                if msg.wParam == WM_DISPLAYCHANGE as usize {
                                    "chart display changed"
                                } else {
                                    "chart quit"
                                },
                            ));
                        }
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    if IsWindow(canvas.hwnd) == 0 {
                        return Err(io::Error::other("chart closed"));
                    }
                }
                if origin.is_none() {
                    match go.try_recv() {
                        Ok(t) => origin = Some(t),
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }
                if let Some(t) = origin
                    && let Some(dt) = Instant::now().checked_duration_since(t)
                {
                    let id = ((dt.as_nanos() * fps as u128 / 1_000_000_000) as u32).min(count - 1);
                    if last != Some(id) {
                        canvas.draw(id, fps)?;
                        progress.store(id, Ordering::Relaxed);
                        drawn += 1;
                        last = Some(id);
                    }
                    let next = t + Duration::from_secs_f64((id + 1) as f64 / fps as f64);
                    if id + 1 < count {
                        thread::sleep(next.saturating_duration_since(Instant::now()));
                        continue;
                    }
                }
                thread::sleep(Duration::from_millis(4));
            }
            Ok(drawn)
        });
        let hwnd = rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(io::Error::other)?? as HWND;
        Ok(Self {
            hwnd,
            start,
            stop,
            last_drawn,
            worker: Some(worker),
        })
    }
    pub fn begin(&self, t: Instant) -> io::Result<()> {
        self.start.send(t).map_err(io::Error::other)
    }
    pub fn last_drawn(&self) -> Option<u32> {
        let id = self.last_drawn.load(Ordering::Relaxed);
        (id != WARMUP).then_some(id)
    }
    pub fn finish(&mut self) -> io::Result<u32> {
        self.stop.store(true, Ordering::Relaxed);
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| io::Error::other("producer failed"))?
    }
}
impl Drop for Producer {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.finish();
        }
    }
}
