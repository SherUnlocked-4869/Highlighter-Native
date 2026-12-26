//! Read-only Windows Graphics Capture source for the recording engine. The
//! frame-pool/callback lifecycle follows the verified recorder lab path; the
//! caller owns output sizing and encoding.
use std::{
    io::{self, Write},
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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

pub(super) struct Runtime(PhantomData<Rc<()>>);
impl Runtime {
    pub(super) fn start() -> io::Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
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

struct Pending<T> {
    latest: Option<T>,
    fault: Option<(&'static str, HRESULT)>,
}
impl<T> Pending<T> {
    fn new() -> Self {
        Self { latest: None, fault: None }
    }
    fn arrive(&mut self, frame: Result<T, HRESULT>) -> Option<T> {
        match frame {
            Err(HRESULT(0)) => None,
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

/// Physical source rectangle copied from the monitor frame. The right and
/// bottom bounds are exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Crop {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

pub(super) struct Source {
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
    _device: ID3D11Device,
    region: D3D11_BOX,
    item_size: SizeInt32,
    width: usize,
    height: usize,
    frame_bytes: usize,
    last: Option<i64>,
    _runtime: Runtime,
}

enum CaptureTarget {
    Monitor(windows_sys::Win32::Graphics::Gdi::HMONITOR),
    Window(isize),
}

impl Source {
    /// Start capturing one physical monitor. Output dimensions are rounded
    /// down to even physical pixels so 4:2:0 encoders never receive an odd frame.
    pub(super) fn start_monitor(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> io::Result<Self> {
        Self::start(CaptureTarget::Monitor(monitor), None)
    }

    /// Capture one display but copy only the validated physical rectangle on
    /// the GPU. The capture item and frame pool still cover the whole display;
    /// pixels outside the rectangle never reach the staging texture.
    pub(super) fn start_region(
        monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR,
        crop: Crop,
        expected: (u32, u32),
    ) -> io::Result<Self> {
        Self::start(CaptureTarget::Monitor(monitor), Some((crop, expected)))
    }

    /// Capture one top-level window. WGC follows the original HWND as it
    /// moves; it never turns into a display or another window capture.
    pub(super) fn start_window(window: isize) -> io::Result<Self> {
        Self::start(CaptureTarget::Window(window), None)
    }

    fn start(
        target: CaptureTarget,
        region: Option<(Crop, (u32, u32))>,
    ) -> io::Result<Self> {
        let runtime = Runtime::start()?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(io::Error::other("WGC not supported"));
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = match target {
            CaptureTarget::Monitor(monitor) => {
                unsafe { interop.CreateForMonitor(HMONITOR(monitor))? }
            }
            CaptureTarget::Window(window) => {
                unsafe { interop.CreateForWindow(HWND(window as _))? }
            }
        };
        let size = item.Size()?;
        if size.Width < 2 || size.Height < 2 {
            return Err(io::Error::other("capture target too small"));
        }
        let (crop, width, height) = match region {
            Some((crop, (expected_width, expected_height))) => {
                if size.Width != expected_width as i32 || size.Height != expected_height as i32 {
                    return Err(io::Error::other("capture target size changed"));
                }
                let right = crop.left.checked_add(crop.width);
                let bottom = crop.top.checked_add(crop.height);
                if crop.width < 2
                    || crop.height < 2
                    || right.is_none_or(|right| i64::from(right) > i64::from(size.Width))
                    || bottom.is_none_or(|bottom| i64::from(bottom) > i64::from(size.Height))
                {
                    return Err(io::Error::other("invalid capture region"));
                }
                (crop, crop.width as usize, crop.height as usize)
            }
            None => {
                let width = (size.Width as usize) & !1;
                let height = (size.Height as usize) & !1;
                if width < 2 || height < 2 {
                    return Err(io::Error::other("capture target too small"));
                }
                (
                    Crop {
                        left: 0,
                        top: 0,
                        width: width as u32,
                        height: height as u32,
                    },
                    width,
                    height,
                )
            }
        };
        let frame_bytes = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| io::Error::other("capture target too large"))?;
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
        let device = device.ok_or_else(|| io::Error::other("no D3D11 device"))?;
        let context = context.ok_or_else(|| io::Error::other("no D3D11 context"))?;
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()? };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width as u32,
            Height: height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let staging = texture.ok_or_else(|| io::Error::other("no staging texture"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        let _ = session.SetIsBorderRequired(false);
        let (tx, rx) = mpsc::sync_channel(1);
        let tx = Arc::new(tx);
        let wake = Arc::downgrade(&tx);
        let pending = Arc::new(Mutex::new(Pending::new()));
        let slot = pending.clone();
        let callbacks = Arc::new(CallbackGate::default());
        let gate = callbacks.clone();
        let token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
            move |sender, _| {
                let Some(_callback) = gate.enter() else { return Ok(()) };
                let frame = sender
                    .ok()
                    .and_then(|pool| pool.TryGetNextFrame())
                    .map_err(|e| e.code());
                let previous = slot.lock().unwrap_or_else(|e| e.into_inner()).arrive(frame);
                if let Some(old) = previous && let Err(error) = old.Close() {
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
            session,
            pool,
            item,
            closed: Arc::new(AtomicBool::new(false)),
            closed_token: None,
            token,
            callbacks,
            rx,
            pending,
            context,
            staging,
            _device: device,
            region: D3D11_BOX {
                left: crop.left,
                top: crop.top,
                front: 0,
                right: crop.left + crop.width,
                bottom: crop.top + crop.height,
                back: 1,
            },
            item_size: size,
            width,
            height,
            frame_bytes,
            last: None,
            _runtime: runtime,
        };
        let closed = source.closed.clone();
        let gate = source.callbacks.clone();
        source.closed_token = Some(source.item.Closed(&TypedEventHandler::<GraphicsCaptureItem, _>::new(
            move |_, _| {
                if let Some(_callback) = gate.enter() {
                    closed.store(true, Ordering::Release);
                    if let Some(tx) = wake.upgrade() {
                        let _ = tx.try_send(());
                    }
                }
                Ok(())
            },
        ))?);
        source.session.StartCapture()?;
        Ok(source)
    }

    fn copy_frame(&self, frame: &Direct3D11CaptureFrame) -> io::Result<i64> {
        let size = frame.ContentSize().map_err(|e| failure("ContentSize", e.code()))?;
        if size.Width != self.item_size.Width || size.Height != self.item_size.Height {
            return Err(io::Error::other("capture size changed"));
        }
        let stamp = frame
            .SystemRelativeTime()
            .map_err(|e| failure("SystemRelativeTime", e.code()))?
            .Duration;
        let access: IDirect3DDxgiInterfaceAccess = frame
            .Surface()
            .and_then(|surface| surface.cast())
            .map_err(|e| failure("Surface", e.code()))?;
        unsafe {
            let texture: ID3D11Texture2D = access
                .GetInterface()
                .map_err(|e| failure("GetInterface", e.code()))?;
            self.context.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &texture, 0, Some(&self.region));
        }
        Ok(stamp)
    }

    /// Block until a new frame arrives and copy the configured source
    /// rectangle into the checked-out spare. Static desktops may emit no new
    /// frame for a while (TimedOut); a closed item is a hard error so the
    /// capture loop stops instead of waiting forever.
    pub(super) fn next_frame(
        &mut self,
        stop: &AtomicBool,
        mut checkout: impl FnMut() -> Option<Vec<u8>>,
    ) -> io::Result<(Vec<u8>, usize, usize, i64)> {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            if stop.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "capture stopped"));
            }
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::other("capture item closed"));
            }
            let wait = until.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "WGC frame timeout"));
            }
            match self.rx.recv_timeout(wait.min(Duration::from_millis(50))) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if stop.load(Ordering::Acquire) {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "capture stopped"));
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("WGC channel disconnected"));
                }
            }
            let frame = {
                let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                slot.check()?;
                let Some(frame) = slot.latest.take() else { continue };
                frame
            };
            let rec = super::recorder();
            if rec.paused.load(Ordering::Acquire) {
                after_close(Ok(()), frame.Close())?;
                continue;
            }
            let copied = self.copy_frame(&frame);
            let stamp = after_close(copied, frame.Close())?;
            drop(frame);
            if stamp < rec.resume_after.load(Ordering::Acquire)
                || self.last.is_some_and(|previous| stamp <= previous)
            {
                continue;
            }
            let mut output;
            unsafe {
                let mut data = D3D11_MAPPED_SUBRESOURCE::default();
                map_ready(
                    Instant::now() + Duration::from_secs(2),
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
                let pitch = data.RowPitch as usize;
                let row_bytes = self.width * 4;
                let mapped = pitch
                    .checked_mul(self.height)
                    .filter(|len| *len <= isize::MAX as usize);
                let (false, Some(mapped)) = (data.pData.is_null(), mapped) else {
                    return Err(io::Error::other("invalid mapped capture texture"));
                };
                if pitch < row_bytes {
                    return Err(io::Error::other("invalid mapped capture texture"));
                }
                // No slot lock across Map, CPU pixel conversion or Unmap.
                let Some(spare) = checkout() else { continue };
                output = spare;
                output.resize(self.frame_bytes, 0);
                let bytes = std::slice::from_raw_parts(data.pData.cast::<u8>(), mapped);
                for (row, out) in bytes.chunks_exact(pitch).zip(output.chunks_exact_mut(row_bytes)) {
                    for (pixel, dest) in row[..row_bytes].chunks_exact(4).zip(out.chunks_exact_mut(4)) {
                        dest[..3].copy_from_slice(&pixel[..3]);
                        dest[3] = 255;
                    }
                }
            }
            self.last = Some(stamp);
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::other("capture item closed"));
            }
            return Ok((output, self.width, self.height, stamp));
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        fn cleanup(stage: &str, result: windows::core::Result<()>) {
            if let Err(e) = result {
                let _ = writeln!(io::stderr(), "cleanup {}", failure(stage, e.code()));
            }
        }
        self.callbacks.shutdown(|| {
            cleanup("RemoveFrameArrived", self.pool.RemoveFrameArrived(self.token));
            if let Some(token) = self.closed_token {
                cleanup("RemoveClosed", self.item.RemoveClosed(token));
            }
        });
        let last = self.pending.lock().unwrap_or_else(|e| e.into_inner()).latest.take();
        if let Some(frame) = last {
            cleanup("last_frame.Close", frame.Close());
        }
        cleanup("Session.Close", self.session.Close());
        cleanup("Pool.Close", self.pool.Close());
    }
}
