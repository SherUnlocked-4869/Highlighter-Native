//! Only arrived WGC frames wake the worker. Crop on the GPU before mapping.
//! The UI owns its DIB and never waits for the GPU or a capture thread.
use super::{FRAME, Source, State};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
        },
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, *},
    },
    core::{Interface, factory},
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

impl From<windows::core::Error> for State {
    fn from(_: windows::core::Error) -> Self {
        Self::Retry
    }
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

#[derive(Default)]
struct Mailbox {
    latest: Option<Result<Vec<u8>, State>>,
    spare: Option<Vec<u8>>,
}
struct Delivery {
    hwnd: usize,
    serial: usize,
    stopped: AtomicBool,
    mailbox: Mutex<Mailbox>,
}
impl Delivery {
    fn post(&self, frame: Result<Vec<u8>, State>) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let mut mail = self.mailbox.lock().unwrap_or_else(|e| e.into_inner());
        match mail.latest.replace(frame) {
            Some(Ok(old)) => mail.spare = Some(old),
            Some(Err(_)) => {}
            None => unsafe {
                if PostMessageW(self.hwnd as _, FRAME, self.serial, 0) == 0 {
                    mail.latest = None;
                }
            },
        }
    }
}

pub(super) struct Worker {
    delivery: Arc<Delivery>,
    wake: mpsc::SyncSender<()>,
    thread: thread::Thread,
}
// A cancelled session can still be releasing driver resources. Count it until
// its capture thread exits, even if a rate change already dropped the handle.
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ALLOCATED.fetch_sub(1, Ordering::Release);
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.delivery.stopped.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
        self.thread.unpark();
    }
}
impl Worker {
    pub(super) fn open(hwnd: usize, source: Source, rate: u32) -> Result<Self, State> {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let mut n = ALLOCATED.load(Ordering::Acquire);
        loop {
            if n >= 2 {
                return Err(State::Retry);
            }
            match ALLOCATED.compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(current) => n = current,
            }
        }
        let slot = Slot;
        let delivery = Arc::new(Delivery {
            hwnd,
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            stopped: AtomicBool::new(false),
            mailbox: Mutex::default(),
        });
        let out = delivery.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        let tx = wake.clone();
        let handle = thread::Builder::new()
            .name("live-pin".into())
            .spawn(move || {
                let _slot = slot;
                if out.stopped.load(Ordering::Acquire) {
                    return;
                }
                if let Err(state) = capture(Target::Follow(&out, source, rate), tx, rx) {
                    out.post(Err(state));
                }
            })
            .map_err(|_| State::Unavailable)?;
        Ok(Self {
            delivery,
            wake,
            thread: handle.thread().clone(),
        })
    }
    pub(super) fn take(&self, serial: usize) -> Option<Result<Vec<u8>, State>> {
        if self.delivery.serial != serial {
            return None;
        }
        self.delivery
            .mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest
            .take()
    }
    pub(super) fn recycle(&self, data: Vec<u8>) {
        self.delivery
            .mailbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spare = Some(data);
    }
}

enum Target<'a> {
    Follow(&'a Delivery, Source, u32),
    Snapshot(usize, Instant),
}
type Image = (usize, usize, Vec<u8>);

// One focused-window request uses the caller's worker and deadline. Unlike
// a live pin it reads the full window, including its non-client frame.
pub(in crate::surface) fn snapshot(hwnd: usize, until: Instant) -> Option<Image> {
    if Instant::now() >= until {
        return None;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    capture(Target::Snapshot(hwnd, until), tx, rx)
        .ok()
        .flatten()
}

fn capture(
    target: Target<'_>,
    tx: mpsc::SyncSender<()>,
    rx: mpsc::Receiver<()>,
) -> Result<Option<Image>, State> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _runtime = Runtime;
    let (window, source, rate, out, until) = match target {
        Target::Follow(delivery, src, hz) => {
            src.status()?;
            (
                src.window,
                Some(src),
                hz,
                Some(delivery),
                Instant::now() + Duration::from_secs(5),
            )
        }
        Target::Snapshot(hwnd, until) => (hwnd, None, 1, None, until),
    };
    let stopped = || {
        out.map_or_else(
            || Instant::now() >= until,
            |delivery| delivery.stopped.load(Ordering::Acquire),
        )
    };
    let item: GraphicsCaptureItem = unsafe {
        factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
            .CreateForWindow(HWND(window as _))?
    };
    let size = item.Size()?;
    if !(1..=16384).contains(&size.Width)
        || !(1..=16384).contains(&size.Height)
        || i64::from(size.Width) * i64::from(size.Height) > 10_000_000
    {
        return Err(State::Unavailable);
    }
    let crop = if let Some(source) = source {
        source.region(size.Width, size.Height)?
    } else {
        super::Area {
            x: 0,
            y: 0,
            w: size.Width,
            h: size.Height,
        }
    };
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
    let device = device.ok_or(State::Unavailable)?;
    let context = context.ok_or(State::Unavailable)?;
    let dxgi: IDXGIDevice = device.cast()?;
    let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()? };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: crop.w as u32,
        Height: crop.h as u32,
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
    let mut staging = None;
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
    }
    let staging = staging.ok_or(State::Unavailable)?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        if source.is_some() { 2 } else { 1 },
        size,
    )?;
    let session = pool.CreateCaptureSession(&item)?;
    session.SetIsCursorCaptureEnabled(false)?;
    if source.is_some() {
        let _ = session.SetMinUpdateInterval(TimeSpan {
            Duration: 10_000_000 / i64::from(rate),
        });
    }
    let pending = Arc::new(Mutex::new(None));
    let slot = pending.clone();
    let arrived = tx.clone();
    let token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
        move |sender, _| {
            if let Ok(frame) = sender.ok().and_then(|pool| pool.TryGetNextFrame()) {
                let old = slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .replace(frame);
                if let Some(old) = old {
                    let _ = old.Close();
                }
                let _ = arrived.try_send(());
            }
            Ok(())
        },
    ))?;
    let closed = Arc::new(AtomicBool::new(false));
    let flag = closed.clone();
    let closing = item.Closed(&TypedEventHandler::<GraphicsCaptureItem, _>::new(
        move |_, _| {
            flag.store(true, Ordering::Release);
            let _ = tx.try_send(());
            Ok(())
        },
    ));
    let result = (|| -> Result<Option<Image>, State> {
        if stopped() {
            return Ok(None);
        }
        session.StartCapture()?;
        let interval = Duration::from_nanos(1_000_000_000 / u64::from(rate));
        let mut next = Instant::now();
        let mut initial = true;
        loop {
            if initial {
                rx.recv_timeout(until.saturating_duration_since(Instant::now()))
                    .map_err(|_| State::Retry)?;
            } else {
                rx.recv().map_err(|_| State::Retry)?;
            }
            if stopped() {
                return Ok(None);
            }
            if let Some(delay) = next.checked_duration_since(Instant::now()) {
                thread::park_timeout(delay);
            }
            if stopped() {
                return Ok(None);
            }
            if closed.load(Ordering::Acquire) {
                if let Some(source) = source {
                    source.status()?;
                }
                return Err(State::Retry);
            }
            let Some(frame) = pending.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                continue;
            };
            initial = false;
            let actual = frame.ContentSize()?;
            if (actual.Width, actual.Height) != (size.Width, size.Height) {
                return Err(State::Retry);
            }
            let a = if let Some(source) = source {
                source.region(size.Width, size.Height)?
            } else {
                crop
            };
            let region = D3D11_BOX {
                left: a.x as u32,
                top: a.y as u32,
                front: 0,
                right: (a.x + a.w) as u32,
                bottom: (a.y + a.h) as u32,
                back: 1,
            };
            next = Instant::now() + interval;
            {
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                unsafe {
                    let texture: ID3D11Texture2D = access.GetInterface()?;
                    context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&region));
                }
            }
            frame.Close()?;
            let row = crop.w as usize * 4;
            let mut bytes = out
                .and_then(|out| {
                    out.mailbox
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .spare
                        .take()
                })
                .unwrap_or_default();
            bytes.resize(row * crop.h as usize, 0);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let stride = mapped.RowPitch as usize;
                if mapped.pData.is_null() || stride < row {
                    context.Unmap(&staging, 0);
                    return Err(State::Retry);
                }
                for (y, line) in bytes.chunks_exact_mut(row).enumerate() {
                    std::ptr::copy_nonoverlapping(
                        mapped.pData.cast::<u8>().add(y * stride),
                        line.as_mut_ptr(),
                        row,
                    );
                }
                context.Unmap(&staging, 0);
            }
            if let Some(out) = out {
                out.post(Ok(bytes));
            } else {
                return Ok(Some((crop.w as usize, crop.h as usize, bytes)));
            }
        }
    })();
    let _ = pool.RemoveFrameArrived(token);
    if let Ok(token) = closing {
        let _ = item.RemoveClosed(token);
    }
    let _ = session.Close();
    if let Some(frame) = pending.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = frame.Close();
    }
    let _ = pool.Close();
    result
}
