// WASAPI device test. Count packets and clock changes; never read or store the sample bytes.
use std::{
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::Result,
};
struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    rate: u32,
    channels: u16,
    frames: u64,
    silent: u64,
    discontinuities: u32,
    first: Option<u64>,
    last: u64,
}
impl Stream {
    fn open(loopback: bool) -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = devices
                .GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let rate = (*format).nSamplesPerSec;
            let channels = (*format).nChannels;
            let init = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                if loopback {
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                } else {
                    0
                },
                1_000_000,
                0,
                format,
                None,
            );
            CoTaskMemFree(Some(format.cast()));
            init?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                rate,
                channels,
                frames: 0,
                silent: 0,
                discontinuities: 0,
                first: None,
                last: 0,
            })
        }
    }
    fn drain(&mut self) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut time) = (null_mut(), 0, 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut time))?;
                self.capture.ReleaseBuffer(count)?;
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    self.discontinuities += 1;
                }
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    self.silent += count as u64;
                }
                if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0 {
                    self.first.get_or_insert(time);
                    self.last = time;
                }
                self.frames += count as u64;
            }
        }
        Ok(())
    }
    fn report(&self, name: &str) {
        println!(
            "{name} rate={} channels={} frames={} silent_flag_frames={} discontinuities={} packet_span_ms={}",
            self.rate,
            self.channels,
            self.frames,
            self.silent,
            self.discontinuities,
            self.last.saturating_sub(self.first.unwrap_or(0)) / 10000
        );
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
fn check(mic: bool) -> Result<()> {
    let mut render = Stream::open(true)?;
    let mut input = if mic {
        Some(Stream::open(false)?)
    } else {
        None
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        render.drain()?;
        if let Some(stream) = input.as_mut() {
            stream.drain()?
        }
        sleep(Duration::from_millis(8));
    }
    render.report("loopback");
    if let Some(stream) = input {
        stream.report("microphone")
    }
    Ok(())
}
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    platform_win::initialize()?;
    let mic = match std::env::args().nth(1).as_deref() {
        Some("--loopback") => false,
        Some("--loopback-and-mic") => true,
        _ => return Err("select --loopback or --loopback-and-mic".into()),
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = check(mic);
    unsafe {
        CoUninitialize();
    }
    result?;
    Ok(())
}
