// Metadata only by default. Only --mix-volatile inspects samples in memory.
#[path = "audio/mix.rs"]
mod mix;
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
    track: Option<mix::Track>,
    invalid: u64,
}
impl Stream {
    fn open(loopback: bool, volatile: bool) -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = devices
                .GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
            let target = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 2,
                nSamplesPerSec: mix::RATE,
                nAvgBytesPerSec: 4 * mix::RATE,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let format = if volatile {
                &target as *const WAVEFORMATEX
            } else {
                client.GetMixFormat()?
            };
            let rate = (*format).nSamplesPerSec;
            let channels = (*format).nChannels;
            let init = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                (if loopback {
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                } else {
                    0
                }) | if volatile {
                    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                } else {
                    0
                },
                1_000_000,
                0,
                format,
                None,
            );
            if !volatile {
                CoTaskMemFree(Some(format.cast()));
            }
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
                track: volatile.then(mix::Track::default),
                invalid: 0,
            })
        }
    }
    fn drain(&mut self) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut time) = (null_mut(), 0, 0, 0);
                let mut position = 0;
                self.capture.GetBuffer(
                    &mut data,
                    &mut count,
                    &mut flags,
                    Some(&mut position),
                    Some(&mut time),
                )?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let valid = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0;
                let copied = if let Some(track) = &mut self.track
                    && valid
                    && count > 0
                {
                    if silent {
                        track.packet(time, position, count as usize, None)
                    } else if data.is_null()
                        || !data.cast::<[i16; 2]>().is_aligned()
                        || count > mix::RATE
                    {
                        Err(std::io::Error::other("invalid device packet"))
                    } else {
                        // The requested shared-mode format is exactly interleaved stereo PCM16.
                        let samples =
                            std::slice::from_raw_parts(data.cast::<[i16; 2]>(), count as usize);
                        track.packet(time, position, count as usize, Some(samples))
                    }
                } else {
                    Ok(())
                };
                self.capture.ReleaseBuffer(count)?;
                if let Err(e) = copied {
                    return Err(windows::core::Error::new(
                        windows::core::HRESULT(0x80004005u32 as i32),
                        e.to_string(),
                    ));
                }
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    self.discontinuities += 1;
                }
                if silent {
                    self.silent += count as u64;
                }
                if valid {
                    self.first.get_or_insert(time);
                    self.last = time;
                } else {
                    self.invalid += count as u64;
                }
                self.frames += count as u64;
            }
        }
        Ok(())
    }
    fn report(&self, name: &str) {
        if let Some(track) = &self.track {
            println!(
                "{name} gap_frames={} overlap_frames={} invalid_time_frames={} max_clock_error_us={:.1}",
                track.gaps,
                track.overlaps,
                self.invalid,
                track.max_clock_error as f64 / 10.
            );
        }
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
fn check(mic: bool, volatile: bool) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut render = Stream::open(true, volatile)?;
    let mut input = if mic {
        Some(Stream::open(false, volatile)?)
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
        stream.report("microphone");
        if let (Some(a), Some(b)) = (&render.track, &stream.track) {
            let stats = mix::mix(a, b, [0.5, 0.5], |s| {
                std::hint::black_box(s);
            })?;
            println!(
                "paired_frames={} total_frames={} microphone_offset_frames={} limited_frames={}",
                stats.paired, stats.total, stats.offset, stats.limited
            );
            if stats.paired == 0 {
                return Err("no common timestamp window".into());
            }
        }
    }
    Ok(())
}
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    platform_win::initialize()?;
    let (mic, volatile) = match std::env::args().nth(1).as_deref() {
        Some("--loopback") => (false, false),
        Some("--loopback-and-mic") => (true, false),
        Some("--mix-volatile") => (true, true),
        _ => return Err("select --loopback, --loopback-and-mic or --mix-volatile".into()),
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = check(mic, volatile);
    unsafe {
        CoUninitialize();
    }
    result?;
    Ok(())
}
