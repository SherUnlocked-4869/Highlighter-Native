//! One recyclable thumbnail shared by the capture and presentation threads.
//! A late preview drops its own sample and never holds up the encoder.
use super::{WIDTH, chart, marker};
#[path = "replay.rs"]
mod replay;
pub(super) use replay::play;
use std::{
    io::{self, Write},
    ptr::null_mut,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const W: usize = 320;
const H: usize = 180;
const STEP: u32 = 4;
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Window {
    fn open(chart: Option<RECT>) -> io::Result<Self> {
        let screen =
            platform_win::secondary().ok_or(io::Error::other("preview requires secondary"))?;
        let (x, y) = match chart {
            Some(chart) => ((chart.left + chart.right - W as i32) / 2, chart.bottom + 12),
            None => (
                (screen.left + screen.right - W as i32) / 2,
                (screen.top + screen.bottom - H as i32) / 2,
            ),
        };
        if x < screen.left
            || x + W as i32 > screen.right
            || y < screen.top
            || y + H as i32 > screen.bottom
        {
            return Err(io::Error::other("no room for preview on secondary"));
        }
        unsafe {
            // Reuse the producer's nonactivating window class.
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                chart::CLASS,
                w!("Highlighter · Preview"),
                WS_POPUP,
                x,
                y,
                W as i32,
                H as i32,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = Self(hwnd);
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r) == 0
                || r.left != x
                || r.top != y
                || r.right != x + W as i32
                || r.bottom != y + H as i32
            {
                return Err(io::Error::other("unexpected preview placement"));
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(window)
        }
    }
    fn pump(&self) -> io::Result<()> {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if IsWindow(self.0) == 0 {
                return Err(io::Error::other("preview window closed"));
            }
        }
        Ok(())
    }
    fn paint(&self, pixels: &[u32]) -> io::Result<()> {
        if pixels.len() != W * H {
            return Err(io::Error::other("incomplete preview buffer"));
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: W as _,
                biHeight: -(H as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = GetDC(self.0);
            if dc.is_null() {
                return Err(io::Error::other("preview DC unavailable"));
            }
            let rows = SetDIBitsToDevice(
                dc,
                0,
                0,
                W as _,
                H as _,
                0,
                0,
                0,
                H as _,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
            let flushed = GdiFlush();
            ReleaseDC(self.0, dc);
            if rows != H as i32 || flushed == 0 || DwmFlush() < 0 || GetForegroundWindow() == self.0
            {
                return Err(io::Error::other("preview paint or activation failure"));
            }
        }
        Ok(())
    }
}

struct Frame {
    id: u32,
    begin: Instant,
    pixels: Vec<u32>,
}
fn present(
    chart: RECT,
    queue: Receiver<Frame>,
    recycle: SyncSender<Vec<u32>>,
) -> io::Result<Vec<u128>> {
    let window = Window::open(Some(chart))?;
    recycle.send(vec![0; W * H]).map_err(io::Error::other)?;
    let mut costs = Vec::new();
    let mut last = None;
    loop {
        window.pump()?;
        let frame = match queue.recv_timeout(Duration::from_millis(40)) {
            Ok(frame) => frame,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if last.is_some_and(|id| frame.id <= id)
            || marker(|x| frame.pixels[(64 / 6) * W + x / 6] as u8) != Some(frame.id)
        {
            return Err(io::Error::other("preview marker mismatch"));
        }
        window.paint(&frame.pixels)?;
        last = Some(frame.id);
        costs.push(frame.begin.elapsed().as_micros());
        recycle.send(frame.pixels).map_err(io::Error::other)?;
    }
    Ok(costs)
}

pub(super) struct Preview {
    queue: Option<SyncSender<Frame>>,
    buffers: Receiver<Vec<u32>>,
    worker: Option<JoinHandle<io::Result<Vec<u128>>>>,
    copy_us: Vec<u128>,
    busy: usize,
}
impl Preview {
    pub fn start(hwnd: HWND) -> io::Result<Self> {
        let mut chart = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut chart) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let (recycle, buffers) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("motion-preview".into())
            .spawn(move || present(chart, rx, recycle))?;
        Ok(Self {
            queue: Some(tx),
            buffers,
            worker: Some(worker),
            copy_us: Vec::new(),
            busy: 0,
        })
    }

    pub fn submit(&mut self, id: u32, bgra: &[u8]) -> io::Result<()> {
        if !id.is_multiple_of(STEP) {
            return Ok(());
        }
        let begin = Instant::now();
        let mut pixels = match self.buffers.try_recv() {
            Ok(pixels) => pixels,
            Err(mpsc::TryRecvError::Empty) => {
                self.busy += 1;
                return Ok(());
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(io::Error::other("preview worker exited"));
            }
        };
        // Rotate clockwise like the encoder and sample the center of each 6x6 cell.
        let rows = bgra.as_chunks::<4>().0.as_chunks::<{ WIDTH as usize }>().0;
        for (x, row) in rows.iter().rev().skip(3).step_by(6).enumerate() {
            for y in 0..H {
                pixels[y * W + x] = u32::from_le_bytes(row[y * 6 + 3]);
            }
        }
        self.queue
            .as_ref()
            .unwrap()
            .try_send(Frame { id, begin, pixels })
            .map_err(|_| io::Error::other("preview submission failed"))?;
        self.copy_us.push(begin.elapsed().as_micros());
        Ok(())
    }

    fn stop(&mut self) -> io::Result<Vec<u128>> {
        self.queue.take();
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| io::Error::other("preview thread failed"))?
    }
    pub fn finish(mut self, count: u32, log: &mut impl Write) -> io::Result<()> {
        let mut costs = self.stop()?;
        let n = costs.len();
        let expected = count.div_ceil(STEP) as usize;
        if n == 0 || n != self.copy_us.len() || n + self.busy > expected {
            return Err(io::Error::other("incomplete preview receipts"));
        }
        writeln!(
            log,
            "preview=320x180 planned={expected} draws={n} busy={} missing_source={}",
            self.busy,
            expected - n - self.busy
        )?;
        for (name, times) in [("copy", &mut self.copy_us), ("through_dwm", &mut costs)] {
            times.sort_unstable();
            writeln!(
                log,
                "preview_{name}_us p50={} p95={} max={}",
                times[(n - 1) / 2],
                times[(n * 95).div_ceil(100) - 1],
                times[n - 1]
            )?;
        }
        Ok(())
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.stop();
        }
    }
}
