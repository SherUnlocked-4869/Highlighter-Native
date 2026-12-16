//! Capture only the test window or its exact physical rectangle on the secondary.
//! The caller supplies a validator and is responsible for rejecting untrusted pixels.
use super::{HEIGHT, WIDTH};
use std::{
    io,
    marker::PhantomData,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, DXGI_ERROR_WAS_STILL_DRAWING, IDXGIDevice},
            Gdi::HMONITOR,
        },
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, *},
    },
    core::{HRESULT, Interface, factory},
};
use windows_sys::Win32::{
    Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::GetWindowRect,
};

// RoUninitialize must run on the same thread as the matching RoInitialize.
pub struct Runtime(PhantomData<Rc<()>>);
impl Runtime {
    pub fn start() -> io::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[derive(Default)]
struct Activity {
    closing: bool,
    running: usize,
}

// Revoking an asynchronous event does not cancel a callback already dispatched.
// Never hold this lock across a WinRT call or while locking the frame slot.
#[derive(Default)]
struct CallbackGate {
    state: Mutex<Activity>,
    idle: Condvar,
}
struct Callback<'a>(&'a CallbackGate);
impl CallbackGate {
    fn enter(&self) -> Option<Callback<'_>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closing {
            return None;
        }
        state.running += 1;
        Some(Callback(self))
    }

    fn shutdown(&self, unsubscribe: impl FnOnce()) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closing = true;
        unsubscribe();
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _idle = self
            .idle
            .wait_while(state, |s| s.running != 0)
            .unwrap_or_else(|e| e.into_inner());
    }
}
impl Drop for Callback<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.running -= 1;
        if state.closing && state.running == 0 {
            self.0.idle.notify_all();
        }
    }
}

fn failure(stage: &str, code: HRESULT) -> io::Error {
    io::Error::other(format!("WGC {stage} HRESULT=0x{:08X}", code.0))
}

// Frame notifications may coalesce. The first actual failure must survive
// replacement, and any displaced frame has to be closed outside the mutex.
struct Pending<T> {
    latest: Option<T>,
    fault: Option<(&'static str, HRESULT)>,
    empty: usize,
}
impl<T> Pending<T> {
    fn new() -> Self {
        Self {
            latest: None,
            fault: None,
            empty: 0,
        }
    }

    fn arrive(&mut self, frame: Result<T, HRESULT>) -> Option<T> {
        match frame {
            // windows-core maps a successful null interface to Error::empty().
            Err(HRESULT(0)) => {
                self.empty += 1;
                None
            }
            Err(code) => {
                self.fault.get_or_insert(("TryGetNextFrame", code));
                self.latest.take()
            }
            Ok(frame) if self.fault.is_some() => Some(frame),
            Ok(frame) => self.latest.replace(frame),
        }
    }

    fn check(&self) -> io::Result<()> {
        match self.fault {
            Some((stage, code)) => Err(failure(stage, code)),
            None => Ok(()),
        }
    }
}

fn after_close<T>(copy: io::Result<T>, close: windows::core::Result<()>) -> io::Result<T> {
    match (copy, close) {
        (copy, Ok(())) => copy,
        (Ok(_), Err(e)) => Err(failure("Frame.Close", e.code())),
        (Err(cause), Err(e)) => Err(io::Error::new(
            cause.kind(),
            format!("{cause}, Frame.Close HRESULT=0x{:08X}", e.code().0),
        )),
    }
}

fn time_left(until: Instant, stage: &str) -> io::Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("WGC {stage}_timeout"),
        ));
    }
    Ok(left)
}

// Submit the copy once on a busy staging texture. Poll only STILL_DRAWING,
// with a bounded sleep and the original notification deadline.
fn map_ready(
    until: Instant,
    mut map: impl FnMut() -> windows::core::Result<()>,
    flush: impl FnOnce(),
) -> io::Result<()> {
    let mut flush = Some(flush);
    loop {
        time_left(until, "gpu_map")?;
        match map() {
            Ok(()) => return Ok(()),
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                if let Some(submit) = flush.take() {
                    submit();
                }
                std::thread::sleep(time_left(until, "gpu_map")?.min(Duration::from_micros(200)));
            }
            Err(e) => return Err(failure("Map", e.code())),
        }
    }
}

struct Mapping<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        unsafe { self.0.Unmap(self.1, 0) }
    }
}

// Per request, never reset the two-second budget when a wake is coalesced
// or a frame fails validation. A notification is not proof of a new frame.
#[derive(Default)]
struct FrameWait {
    wakes: usize,
    invalid: usize,
    repeated: usize,
    backwards: usize,
    last_bad_stamp: Option<i64>,
}
impl FrameWait {
    fn notified(
        &mut self,
        rx: &mpsc::Receiver<()>,
        closed: &AtomicBool,
        until: Instant,
        last: Option<i64>,
        total: usize,
    ) -> io::Result<()> {
        use mpsc::RecvTimeoutError::{Disconnected, Timeout};
        let wait = until.saturating_duration_since(Instant::now());
        let event = if wait.is_zero() || closed.load(Ordering::Acquire) {
            Err(Timeout)
        } else {
            rx.recv_timeout(wait)
        };
        let (kind, reason) = match event {
            _ if closed.load(Ordering::Acquire) => (io::ErrorKind::UnexpectedEof, "item_closed"),
            Err(Disconnected) => (io::ErrorKind::BrokenPipe, "channel_disconnected"),
            Err(Timeout) => (io::ErrorKind::TimedOut, "notification_timeout"),
            Ok(()) => {
                self.wakes += 1;
                return Ok(());
            }
        };
        Err(io::Error::new(
            kind,
            format!(
                "WGC {reason} wakes={} invalid={} repeated_stamp={} backwards_stamp={} last_bad_100ns={:?} last_valid_100ns={last:?} rejected_total={total}",
                self.wakes, self.invalid, self.repeated, self.backwards, self.last_bad_stamp
            ),
        ))
    }

    fn accept(&mut self, valid: bool, stamp: i64, last: Option<i64>) -> bool {
        if !valid {
            self.invalid += 1;
        }
        if let Some(previous) = last
            && stamp <= previous
        {
            self.repeated += usize::from(stamp == previous);
            self.backwards += usize::from(stamp < previous);
            self.last_bad_stamp = Some(stamp);
            return false;
        }
        valid
    }
}

pub struct Source {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    item: GraphicsCaptureItem,
    closed: Arc<AtomicBool>,
    closed_token: Option<i64>,
    token: i64,
    callbacks: Arc<CallbackGate>,
    rx: mpsc::Receiver<()>,
    pending: Arc<Mutex<Pending<Direct3D11CaptureFrame>>>,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    device: ID3D11Device,
    region: D3D11_BOX,
    size: SizeInt32,
    output: Vec<u8>,
    last: Option<i64>,
    pub rejected: usize,
    // Fields drop in declaration order. Keep a balanced WinRT reference alive
    // through the final COM Release even if the caller ends its outer scope.
    _runtime: Runtime,
}

impl Source {
    pub(super) fn start(
        hwnd: windows_sys::Win32::Foundation::HWND,
        monitor: bool,
        cadence: Option<Duration>,
    ) -> io::Result<Self> {
        let runtime = Runtime::start()?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(io::Error::other("WGC not supported"));
        }
        let rect = platform_win::secondary().ok_or(io::Error::other("secondary unavailable"))?;
        let mut r = RECT::default();
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let (item, x, y, width, height): (GraphicsCaptureItem, _, _, _, _) = unsafe {
            let mut owner = 0;
            if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                hwnd, &mut owner,
            ) == 0
                || owner != std::process::id()
                || GetWindowRect(hwnd, &mut r) == 0
                || r.left < rect.left
                || r.top < rect.top
                || r.right > rect.right
                || r.bottom > rect.bottom
            {
                return Err(io::Error::other("test chart outside secondary"));
            }
            let standard = r.right - r.left == WIDTH && r.bottom - r.top == HEIGHT;
            let full = monitor
                && r.left == rect.left
                && r.top == rect.top
                && r.right == rect.right
                && r.bottom == rect.bottom;
            if !standard
                && (!full || i64::from(r.right - r.left) * i64::from(r.bottom - r.top) > 8_294_400)
            {
                return Err(io::Error::other("unexpected chart dimensions"));
            }
            if monitor {
                let handle = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
                if handle.is_null() {
                    return Err(io::Error::other("no monitor"));
                }
                (
                    interop.CreateForMonitor(HMONITOR(handle))?,
                    r.left - rect.left,
                    r.top - rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                )
            } else {
                (interop.CreateForWindow(HWND(hwnd))?, 0, 0, WIDTH, HEIGHT)
            }
        };
        let size = item.Size()?;
        if size.Width != width || size.Height != height {
            return Err(io::Error::other("source size mismatch"));
        }
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or(io::Error::other("no D3D device"))?;
        let context = context.ok_or(io::Error::other("no D3D context"))?;
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()? };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w as u32,
            Height: h as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        }
        let staging = tex.ok_or(io::Error::other("no staging texture"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        // A 16 ms lower bound can round up to three refresh periods at 160 Hz.
        // Request faster delivery only for high-rate capture. The frame counter
        // remains authoritative on older Windows 11 builds without this option.
        if let Some(interval) = cadence {
            match session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
                Duration: (interval.as_nanos() / 100) as i64,
            }) {
                Ok(()) => eprintln!(
                    "WGC interval_100ns={}",
                    session.MinUpdateInterval()?.Duration
                ),
                Err(e) => eprintln!("WGC cadence request unavailable {e}"),
            }
        }
        let (tx, rx) = mpsc::sync_channel(1);
        // The item handler must not keep a lost FrameArrived channel alive.
        let tx = Arc::new(tx);
        let wake = Arc::downgrade(&tx);
        // Drain the pool even during pauses. A coalesced notification alone can
        // leave the latest frame waiting behind a stale one until the next tick.
        let pending = Arc::new(Mutex::new(Pending::new()));
        let slot = pending.clone();
        let callbacks = Arc::new(CallbackGate::default());
        let gate = callbacks.clone();
        let token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
            move |sender, _| {
                let Some(_callback) = gate.enter() else {
                    return Ok(());
                };
                let frame = sender
                    .ok()
                    .and_then(|pool| pool.TryGetNextFrame())
                    .map_err(|e| e.code());
                let previous = slot.lock().unwrap_or_else(|e| e.into_inner()).arrive(frame);
                if let Some(old) = previous
                    && let Err(error) = old.Close()
                {
                    slot.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .fault
                        .get_or_insert(("retired_frame.Close", error.code()));
                }
                let _ = tx.try_send(());
                Ok(())
            },
        ))?;
        let mut source = Self {
            pool,
            item,
            closed_token: None,
            closed: Arc::new(AtomicBool::new(false)),
            token,
            callbacks,
            session,
            rx,
            pending,
            context,
            staging,
            device,
            size,
            region: D3D11_BOX {
                left: x as _,
                top: y as _,
                front: 0,
                right: (x + w) as _,
                bottom: (y + h) as _,
                back: 1,
            },
            output: vec![0; (w * h * 4) as usize],
            last: None,
            rejected: 0,
            _runtime: runtime,
        };
        let closed = source.closed.clone();
        let gate = source.callbacks.clone();
        source.closed_token = Some(source.item.Closed(&TypedEventHandler::<
            GraphicsCaptureItem,
            _,
        >::new(move |_, _| {
            if let Some(_callback) = gate.enter() {
                closed.store(true, Ordering::Release);
                if let Some(tx) = wake.upgrade() {
                    let _ = tx.try_send(());
                }
            }
            Ok(())
        }))?);
        source.session.StartCapture()?;
        Ok(source)
    }

    // Keep all references derived from Surface inside this scope. Even on
    // failure, the caller returns the frame only after these are released.
    fn copy_frame(&self, frame: &Direct3D11CaptureFrame) -> io::Result<i64> {
        let size = frame
            .ContentSize()
            .map_err(|e| failure("ContentSize", e.code()))?;
        if size.Width != self.size.Width || size.Height != self.size.Height {
            return Err(io::Error::other("WGC size changed"));
        }
        let stamp = frame
            .SystemRelativeTime()
            .map_err(|e| failure("SystemRelativeTime", e.code()))?
            .Duration;
        let access: IDirect3DDxgiInterfaceAccess = frame
            .Surface()
            .and_then(|s| s.cast())
            .map_err(|e| failure("Surface", e.code()))?;
        unsafe {
            let tex: ID3D11Texture2D = access
                .GetInterface()
                .map_err(|e| failure("GetInterface", e.code()))?;
            self.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &tex,
                0,
                Some(&self.region),
            );
        }
        Ok(stamp)
    }

    pub(super) fn next_checked(
        &mut self,
        verify: impl FnMut(&[u8], usize, &mut [u8]) -> bool,
    ) -> io::Result<(&[u8], i64)> {
        let stamp = self.read_checked(verify).map_err(|cause| {
            let empty = self.pending.lock().unwrap_or_else(|e| e.into_inner()).empty;
            let removed = unsafe { self.device.GetDeviceRemovedReason() }
                .err()
                .map_or(0, |e| e.code().0);
            io::Error::new(
                cause.kind(),
                format!("{cause} empty_total={empty} device_removed_reason=0x{removed:08X}"),
            )
        })?;
        Ok((&self.output, stamp))
    }

    fn read_checked(
        &mut self,
        mut verify: impl FnMut(&[u8], usize, &mut [u8]) -> bool,
    ) -> io::Result<i64> {
        let until = Instant::now() + Duration::from_secs(2);
        let mut request = FrameWait::default();
        loop {
            let event = request.notified(&self.rx, &self.closed, until, self.last, self.rejected);
            let frame = {
                let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                slot.check()?;
                event?;
                let Some(frame) = slot.latest.take() else {
                    continue;
                };
                frame
            };
            let copied = self.copy_frame(&frame);
            let stamp = after_close(copied, frame.Close())?;
            drop(frame);
            time_left(until, "copy")?;
            let verified = unsafe {
                let mut data = D3D11_MAPPED_SUBRESOURCE::default();
                map_ready(
                    until,
                    || {
                        self.context.Map(
                            &self.staging,
                            0,
                            D3D11_MAP_READ,
                            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                            Some(&mut data),
                        )
                    },
                    || self.context.Flush(),
                )?;
                let _mapping = Mapping(&self.context, &self.staging);
                time_left(until, "gpu_map")?;
                let pitch = data.RowPitch as usize;
                let height = (self.region.bottom - self.region.top) as usize;
                if data.pData.is_null()
                    || pitch < (self.region.right - self.region.left) as usize * 4
                {
                    return Err(io::Error::other("invalid mapped WGC texture"));
                }
                let bytes = std::slice::from_raw_parts(data.pData.cast::<u8>(), pitch * height);
                verify(bytes, pitch, &mut self.output)
            };
            time_left(until, "verify")?;
            if request.accept(verified, stamp, self.last) {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .check()?;
                if self.closed.load(Ordering::Acquire) {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "WGC item_closed",
                    ));
                }
                self.last = Some(stamp);
                return Ok(stamp);
            }
            self.rejected += 1;
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        // Keep cleaning up on a secondary error, including during unwinding.
        fn cleanup(stage: &str, result: windows::core::Result<()>) {
            use std::io::Write;
            if let Err(e) = result {
                let _ = writeln!(io::stderr(), "cleanup {}", failure(stage, e.code()));
            }
        }
        self.callbacks.shutdown(|| {
            cleanup(
                "RemoveFrameArrived",
                self.pool.RemoveFrameArrived(self.token),
            );
            if let Some(token) = self.closed_token {
                cleanup("RemoveClosed", self.item.RemoveClosed(token));
            }
        });
        let last = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest
            .take();
        if let Some(frame) = last {
            cleanup("last_frame.Close", frame.Close());
        }
        cleanup("Session.Close", self.session.Close());
        cleanup("Pool.Close", self.pool.Close());
    }
}

#[test]
fn pool_fault_coalescing_keeps_the_first_error_and_empty_keeps_the_frame() {
    let mut slot = Pending::new();
    assert_eq!(slot.arrive(Ok(10)), None);
    assert_eq!(slot.arrive(Ok(20)), Some(10));
    assert_eq!(slot.arrive(Err(windows::core::Error::empty().code())), None);
    assert_eq!((slot.latest, slot.empty), (Some(20), 1));
    slot.check().unwrap();
    let rpc_disconnected = HRESULT(0x80010108u32 as i32);
    assert_eq!(slot.arrive(Err(rpc_disconnected)), Some(20));
    assert_eq!(slot.arrive(Ok(30)), Some(30));
    assert_eq!(slot.arrive(Err(HRESULT(-1))), None);
    assert!(slot.latest.is_none());
    assert_eq!(
        slot.check().unwrap_err().to_string(),
        "WGC TryGetNextFrame HRESULT=0x80010108"
    );
}

#[test]
fn pool_fault_close_keeps_the_original_copy_error() {
    let copied: io::Result<()> = Err(io::Error::other("source resized"));
    let closed = Err(windows::core::Error::from_hresult(HRESULT(
        0x80000013u32 as i32,
    )));
    let error = after_close(copied, closed).unwrap_err();
    assert_eq!(
        error.to_string(),
        "source resized, Frame.Close HRESULT=0x80000013"
    );
}

#[test]
fn pool_fault_gpu_busy_then_removed_or_out_of_time() {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
    let mut tries = 0;
    let mut flushes = 0;
    let error = map_ready(
        Instant::now() + Duration::from_secs(1),
        || {
            tries += 1;
            Err(windows::core::Error::from_hresult(if tries <= 2 {
                DXGI_ERROR_WAS_STILL_DRAWING
            } else {
                DXGI_ERROR_DEVICE_REMOVED
            }))
        },
        || flushes += 1,
    )
    .unwrap_err();
    assert_eq!((tries, flushes), (3, 1));
    assert_eq!(error.to_string(), "WGC Map HRESULT=0x887A0005");
    let expired = map_ready(
        Instant::now() + Duration::from_millis(3),
        || {
            Err(windows::core::Error::from_hresult(
                DXGI_ERROR_WAS_STILL_DRAWING,
            ))
        },
        || {},
    );
    assert_eq!(expired.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        time_left(Instant::now(), "verify").unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn stream_fault_notification_and_rejection_history() {
    let (tx, rx) = mpsc::sync_channel(1);
    let closed = AtomicBool::new(false);
    let mut wait = FrameWait::default();
    let deadline = Instant::now() + Duration::from_secs(1);
    let last = Some(800);
    tx.send(()).unwrap();
    wait.notified(&rx, &closed, deadline, last, 7).unwrap();
    assert!(!wait.accept(false, 810, last));
    assert!(!wait.accept(true, 800, last));
    assert!(!wait.accept(true, 799, last));
    let error = wait
        .notified(&rx, &closed, Instant::now(), last, 10)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    for field in [
        "notification_timeout",
        "wakes=1",
        "invalid=1",
        "repeated_stamp=1",
        "backwards_stamp=1",
        "rejected_total=10",
        "last_valid_100ns=Some(800)",
    ] {
        assert!(error.to_string().contains(field));
    }
    drop(tx);
    let mut next = FrameWait::default();
    let error = next.notified(&rx, &closed, deadline, last, 10).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert!(error.to_string().contains("invalid=0"));
    closed.store(true, Ordering::Release);
    assert_eq!(
        next.notified(&rx, &closed, deadline, last, 10)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn closing_blocks_late_callbacks_and_drains_an_active_one() {
    let gate = CallbackGate::default();
    let active = gate.enter().unwrap();
    std::thread::scope(|scope| {
        let (revoked, begin) = mpsc::sync_channel(1);
        let (done, end) = mpsc::sync_channel(1);
        let gate = &gate;
        scope.spawn(move || {
            gate.shutdown(|| {
                assert!(gate.enter().is_none());
                revoked.send(()).unwrap();
            });
            done.send(()).unwrap();
        });
        begin.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(gate.enter().is_none());
        assert!(end.try_recv().is_err());
        drop(active);
        end.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(gate.enter().is_none());
    });
}
