//! Capture only the test window or its exact physical rectangle on the secondary.
//! Never pass a monitor texture, unverified pixels or row padding to the encoder.
use super::{HEIGHT, WIDTH};
use std::{
    io,
    sync::{Arc, Mutex, mpsc},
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
            Dxgi::{Common::*, IDXGIDevice},
            Gdi::HMONITOR,
        },
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, *},
    },
    core::{Interface, factory},
};
use windows_sys::Win32::{
    Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::GetWindowRect,
};

pub struct Runtime;
impl Runtime {
    pub fn start() -> io::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub struct Source {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    token: i64,
    rx: mpsc::Receiver<()>,
    pending: Arc<Mutex<Option<windows::core::Result<Direct3D11CaptureFrame>>>>,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    region: D3D11_BOX,
    size: SizeInt32,
    output: Vec<u8>,
    last: Option<i64>,
    pub rejected: usize,
}

fn copy_verified(mapped: &[u8], pitch: usize, expected: &[u8], output: &mut [u8]) -> bool {
    let width = WIDTH as usize * 4;
    if pitch < width
        || mapped.len() != pitch * HEIGHT as usize
        || expected.len() != width * HEIGHT as usize
        || output.len() != expected.len()
    {
        return false;
    }
    for ((src, pixels), dest) in mapped
        .chunks_exact(pitch)
        .zip(expected.chunks_exact(width))
        .zip(output.chunks_exact_mut(width))
    {
        for ((a, b), out) in src[..width]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pixels.as_chunks::<4>().0)
            .zip(dest.as_chunks_mut::<4>().0)
        {
            if a[..3] != b[..3] {
                return false;
            }
            out[..3].copy_from_slice(&a[..3]);
            out[3] = 255;
        }
    }
    true
}

impl Source {
    pub fn open(hwnd: windows_sys::Win32::Foundation::HWND, monitor: bool) -> io::Result<Self> {
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(io::Error::other("WGC not supported"));
        }
        let rect = platform_win::secondary().ok_or(io::Error::other("secondary unavailable"))?;
        let mut r = RECT::default();
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let (item, x, y, width, height): (GraphicsCaptureItem, _, _, _, _) = unsafe {
            if GetWindowRect(hwnd, &mut r) == 0
                || r.left < rect.left
                || r.top < rect.top
                || r.right > rect.right
                || r.bottom > rect.bottom
                || r.right - r.left != WIDTH
                || r.bottom - r.top != HEIGHT
            {
                return Err(io::Error::other("test chart outside secondary"));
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
        let desc = D3D11_TEXTURE2D_DESC {
            Width: WIDTH as u32,
            Height: HEIGHT as u32,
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
        let (tx, rx) = mpsc::sync_channel(1);
        // Drain the pool even during pauses. A coalesced notification alone can
        // leave the latest frame waiting behind a stale one until the next tick.
        let pending = Arc::new(Mutex::new(None));
        let slot = pending.clone();
        let token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
            move |sender, _| {
                let frame = sender.ok()?.TryGetNextFrame();
                let previous = slot.lock().unwrap().replace(frame);
                if let Some(Ok(old)) = previous {
                    let _ = old.Close();
                }
                let _ = tx.try_send(());
                Ok(())
            },
        ))?;
        let source = Self {
            pool,
            token,
            session,
            rx,
            pending,
            context,
            staging,
            size,
            region: D3D11_BOX {
                left: x as _,
                top: y as _,
                front: 0,
                right: (x + WIDTH) as _,
                bottom: (y + HEIGHT) as _,
                back: 1,
            },
            output: vec![0; (WIDTH * HEIGHT * 4) as usize],
            last: None,
            rejected: 0,
        };
        source.session.StartCapture()?;
        Ok(source)
    }

    pub fn read(&mut self, expected: &[u8]) -> io::Result<(&[u8], i64)> {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let wait = until.saturating_duration_since(Instant::now());
            if wait.is_zero() || self.rx.recv_timeout(wait).is_err() {
                return Err(io::Error::other(format!(
                    "WGC missing verified frame, rejected={}",
                    self.rejected
                )));
            }
            let Some(frame) = self.pending.lock().unwrap().take() else {
                continue;
            };
            let frame = frame?;
            let size = frame.ContentSize()?;
            if size.Width != self.size.Width || size.Height != self.size.Height {
                return Err(io::Error::other("WGC size changed"));
            }
            let stamp = frame.SystemRelativeTime()?.Duration;
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            unsafe {
                let tex: ID3D11Texture2D = access.GetInterface()?;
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
            frame.Close()?;
            let verified = unsafe {
                let mut data = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut data))?;
                let pitch = data.RowPitch as usize;
                let bytes =
                    std::slice::from_raw_parts(data.pData.cast::<u8>(), pitch * HEIGHT as usize);
                let ok = copy_verified(bytes, pitch, expected, &mut self.output);
                self.context.Unmap(&self.staging, 0);
                ok
            };
            if verified && self.last.is_none_or(|last| stamp > last) {
                self.last = Some(stamp);
                return Ok((&self.output, stamp));
            }
            self.rejected += 1;
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
#[test]
fn reject_foreign_pixels_and_strip_padding() {
    let pitch = WIDTH as usize * 4 + 12;
    let mut gpu = vec![0; pitch * HEIGHT as usize];
    let expected = vec![0; (WIDTH * HEIGHT * 4) as usize];
    let mut out = expected.clone();
    gpu[pitch - 1] = 31;
    gpu[3] = 19;
    assert!(copy_verified(&gpu, pitch, &expected, &mut out));
    assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
    gpu[pitch + 1] = 1;
    assert!(!copy_verified(&gpu, pitch, &expected, &mut out));
    assert!(!copy_verified(&gpu[..32], pitch, &expected, &mut out));
}
