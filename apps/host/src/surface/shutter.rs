//! Prime a short shared output stream in parallel with capture. The window
//! thread never opens an audio device, waits for a buffer or joins a worker.
use std::{
    ffi::c_void,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
        WAVEFORMATEX, eConsole, eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};
use windows_sys::Win32::System::Threading::{PTP_CALLBACK_INSTANCE, TrySubmitThreadpoolCallback};

static BUSY: AtomicBool = AtomicBool::new(false);
const SHOW_TIMEOUT: Duration = Duration::from_millis(750);
const STALE_AFTER: Duration = Duration::from_millis(200);
const DRAIN_TIMEOUT: Duration = Duration::from_millis(300);

// The bundled file has a canonical 44-byte header followed by mono PCM16.
const SHUTTER: &[u8] = include_bytes!("../../assets/shutter.wav");
const RATE: u32 = 44_100;
const LEAD_FRAMES: u32 = RATE * 60 / 1000;
const REFILL_FRAMES: u32 = RATE * 35 / 1000;
const PCM: &[u8] = {
    const fn word(i: usize) -> u16 {
        u16::from_le_bytes([SHUTTER[i], SHUTTER[i + 1]])
    }
    const fn dword(i: usize) -> u32 {
        u32::from_le_bytes([SHUTTER[i], SHUTTER[i + 1], SHUTTER[i + 2], SHUTTER[i + 3]])
    }
    let data = SHUTTER.split_at(44).1;
    assert!(word(20) == WAVE_FORMAT_PCM as u16 && word(22) == 1);
    assert!(dword(24) == RATE);
    assert!(word(32) == 2 && word(34) == 16);
    assert!(dword(36) == u32::from_le_bytes(*b"data"));
    assert!(dword(40) as usize == data.len() && !data.is_empty() && data.len() % 2 == 0);
    data
};
const FRAMES: u32 = (PCM.len() / 2) as u32;

pub(super) struct Cue(SyncSender<Instant>);

impl Cue {
    pub(super) fn play(self) {
        let _ = self.0.try_send(Instant::now());
    }
}

struct Request {
    visible: Receiver<Instant>,
    deadline: Instant,
}

impl Drop for Request {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) fn prepare(quiet: bool) -> Option<Cue> {
    if quiet || BUSY.swap(true, Ordering::AcqRel) {
        return None;
    }
    let (send, visible) = mpsc::sync_channel(1);
    let request = Box::into_raw(Box::new(Request {
        visible,
        deadline: Instant::now() + SHOW_TIMEOUT,
    }));
    // Success transfers ownership to exactly one Windows pool callback.
    if unsafe { TrySubmitThreadpoolCallback(Some(run), request.cast(), ptr::null()) } == 0 {
        unsafe { drop(Box::from_raw(request)) };
        return None;
    }
    Some(Cue(send))
}

unsafe extern "system" fn run(_: PTP_CALLBACK_INSTANCE, context: *mut c_void) {
    let request = unsafe { Box::from_raw(context.cast::<Request>()) };
    if Instant::now() >= request.deadline || !crate::settings::enabled(crate::settings::SHUTTER) {
        return;
    }
    // A failed capture can drop its cue before the pool even runs us.
    let ready = match request.visible.try_recv() {
        Ok(shown) if shown.elapsed() <= STALE_AFTER => Some(shown),
        Err(TryRecvError::Empty) => None,
        _ => return,
    };
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
        request.play_when_visible(ready, Stream::open());
        // Both COM interfaces have been dropped on this thread.
        unsafe { CoUninitialize() };
    } else {
        request.play_when_visible(ready, None);
    }
}

impl Request {
    fn play_when_visible(&self, ready: Option<Instant>, mut stream: Option<Stream>) {
        let Some(shown) = ready.or_else(|| self.wait_for_window(&mut stream)) else {
            return;
        };
        if shown >= self.deadline || shown.elapsed() > STALE_AFTER {
            return;
        }
        if let Some(output) = &stream
            && output.submit().is_ok()
        {
            // Never replay a submitted click, even if draining fails.
            output.drain();
        } else {
            drop(stream);
            play_fallback();
        }
    }

    fn wait_for_window(&self, stream: &mut Option<Stream>) -> Option<Instant> {
        let mut interval = Duration::from_millis(40);
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let wait = if stream.is_some() {
                remaining.min(interval)
            } else {
                remaining
            };
            match self.visible.recv_timeout(wait) {
                Ok(shown) => return Some(shown),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {
                    // Hiding the home window can outlast the lead-in. Once
                    // warm, keep less silence ahead of the eventual click.
                    if wait == remaining {
                        return None;
                    }
                    interval = Duration::from_millis(20);
                    if let Some(output) = stream.as_ref()
                        && output.prime(REFILL_FRAMES).is_err()
                    {
                        *stream = None;
                    }
                }
            }
        }
    }
}

struct Stream {
    render: IAudioRenderClient,
    client: IAudioClient,
}

impl Stream {
    fn open() -> Option<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                    2_000_000, // 200 ms capacity, only the lead-in is queued before reveal.
                    0,
                    &format,
                    None,
                )
                .ok()?;
            if client.GetBufferSize().ok()? < LEAD_FRAMES + FRAMES {
                return None;
            }
            let render = client.GetService().ok()?;
            let stream = Self { render, client };
            stream.prime(LEAD_FRAMES).ok()?;
            stream.client.Start().ok()?;
            Some(stream)
        }
    }

    fn prime(&self, target: u32) -> windows::core::Result<()> {
        unsafe {
            let count = target.saturating_sub(self.client.GetCurrentPadding()?);
            if count > 0 {
                self.render.GetBuffer(count)?;
                self.render
                    .ReleaseBuffer(count, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            }
        }
        Ok(())
    }

    fn submit(&self) -> windows::core::Result<()> {
        unsafe {
            let dest = self.render.GetBuffer(FRAMES)?;
            ptr::copy_nonoverlapping(PCM.as_ptr(), dest, PCM.len());
            self.render.ReleaseBuffer(FRAMES, 0)
        }
    }

    fn drain(&self) {
        let deadline = Instant::now() + DRAIN_TIMEOUT;
        while let Ok(frames) = unsafe { self.client.GetCurrentPadding() } {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if frames == 0 || remaining.is_zero() {
                break;
            }
            let ms = (u64::from(frames) * 1000 / u64::from(RATE)).max(5);
            thread::sleep(Duration::from_millis(ms).min(remaining));
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

// Keep the original async path for endpoints that reject shared PCM.
const SND_ASYNC: u32 = 1;
const SND_NODEFAULT: u32 = 2;
const SND_MEMORY: u32 = 4;
const SND_NOSTOP: u32 = 16;

#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(sound: *const u16, module: *mut c_void, flags: u32) -> i32;
}

fn play_fallback() {
    unsafe {
        PlaySoundW(
            SHUTTER.as_ptr().cast(),
            ptr::null_mut(),
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY | SND_NOSTOP,
        );
    }
}
