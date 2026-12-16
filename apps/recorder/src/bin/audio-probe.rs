// Metadata only by default. Device audio is processed in memory only.
#[path = "../chart.rs"]
mod chart;
use chart::{FPS, HEIGHT, WIDTH};
#[path = "audio/av.rs"]
mod av;
#[path = "../capture.rs"]
mod capture;
#[path = "audio/device.rs"]
mod device;
use device::{Binding, Role};
#[path = "motion/guard.rs"]
mod guard;
#[path = "audio/mix.rs"]
mod mix;
use std::{
    io,
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::Result,
};
fn clock_now() -> Result<u64> {
    let mut clock = 0i64;
    let mut freq = 0i64;
    unsafe {
        use windows_sys::Win32::System::Performance::*;
        if QueryPerformanceCounter(&mut clock) == 0
            || QueryPerformanceFrequency(&mut freq) == 0
            || freq <= 0
            || clock < 0
        {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok((clock as u128 * 10_000_000 / freq as u128) as u64)
}
#[derive(Default)]
struct ClockBridge {
    offset: Option<i128>,
    estimated: u64,
}
impl ClockBridge {
    fn correct(
        &mut self,
        qpc: u64,
        now: u64,
        anchor: Option<(u64, u32)>,
        silent: bool,
    ) -> Option<u64> {
        const SECOND: u64 = 10_000_000;
        if now.abs_diff(qpc) <= SECOND {
            return Some(qpc);
        }
        // Certain silent loopback streams report a stable but implausible epoch.
        // Do not retime any audible packet or hide later clock discontinuities.
        if !silent {
            return None;
        }
        if let Some((stamp, queued)) = anchor {
            if stamp.abs_diff(now) > SECOND / 4 || queued > mix::RATE / 4 {
                return None;
            }
            let base = stamp.checked_sub(queued as u64 * SECOND / mix::RATE as u64)?;
            self.offset = Some(base as i128 - qpc as i128);
        }
        let converted = u64::try_from(qpc as i128 + self.offset?).ok()?;
        if converted.abs_diff(now) > SECOND / 4 {
            return None;
        }
        self.estimated += 1;
        Some(converted)
    }
}
#[test]
fn only_allow_bounded_silent_clock_rebase() {
    let mut c = ClockBridge::default();
    let stamp = 20000000;
    assert_eq!(
        c.correct(1_000_000_000, stamp, Some((stamp, 480)), false),
        None
    );
    assert_eq!(
        c.correct(1_000_000_000, stamp, Some((stamp, 480)), true),
        Some(19900000)
    );
    assert_eq!(c.correct(1_000_100_000, stamp, None, true), Some(stamp));
    assert_eq!(c.correct(3_000_000_000, stamp, None, true), None);
    assert_eq!(c.correct(stamp, stamp, None, false), Some(stamp));
    assert_eq!(c.estimated, 2);
}
struct Stream {
    capture: IAudioCaptureClient,
    client: IAudioClient,
    binding: Binding,
    stopped: bool,
    rate: u32,
    channels: u16,
    frames: u64,
    silent: u64,
    discontinuities: u32,
    first: Option<u64>,
    last: u64,
    track: Option<mix::Track>,
    invalid: u64,
    bridge: ClockBridge,
}
impl Stream {
    fn open(role: Role, volatile: bool) -> io::Result<Self> {
        role.check("open", Self::start(role, volatile))
    }
    fn start(role: Role, volatile: bool) -> Result<Self> {
        unsafe {
            let (binding, endpoint) = Binding::open(role)?;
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
                (if role == Role::Loopback {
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
                binding,
                stopped: false,
                rate,
                channels,
                frames: 0,
                silent: 0,
                discontinuities: 0,
                first: None,
                last: 0,
                track: volatile.then(mix::Track::default),
                invalid: 0,
                bridge: ClockBridge::default(),
            })
        }
    }
    fn drain(&mut self) -> io::Result<()> {
        self.binding.verify(false)?;
        let role = self.binding.role;
        unsafe {
            while role.check("GetNextPacketSize", self.capture.GetNextPacketSize())? > 0 {
                let now = role.check("QPC", clock_now())?;
                let anchor = if self.first.is_none() && self.track.is_some() {
                    let clock: IAudioClock = role.check("clock", self.client.GetService())?;
                    let (mut pos, mut stamp) = (0, 0);
                    role.check("GetPosition", clock.GetPosition(&mut pos, Some(&mut stamp)))?;
                    let queued =
                        role.check("GetCurrentPadding", self.client.GetCurrentPadding())?;
                    Some((stamp, queued))
                } else {
                    None
                };
                let (mut data, mut count, mut flags, mut time) = (null_mut(), 0, 0, 0);
                let mut position = 0;
                role.check(
                    "GetBuffer",
                    self.capture.GetBuffer(
                        &mut data,
                        &mut count,
                        &mut flags,
                        Some(&mut position),
                        Some(&mut time),
                    ),
                )?;
                if count == 0 {
                    // AUDCLNT_S_BUFFER_EMPTY carries no packet to release.
                    break;
                }
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let valid = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0;
                if self.track.is_some() && valid {
                    let Some(t) = self.bridge.correct(time, now, anchor, silent) else {
                        role.check("ReleaseBuffer", self.capture.ReleaseBuffer(count))?;
                        return Err(io::Error::other(format!(
                            "{} untrusted audio clock",
                            role.label()
                        )));
                    };
                    time = t;
                }
                let copied = if let Some(track) = &mut self.track
                    && valid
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
                role.check("ReleaseBuffer", self.capture.ReleaseBuffer(count))?;
                copied.map_err(|e| io::Error::other(format!("{} {e}", role.label())))?;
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
    fn finish(&mut self) -> io::Result<()> {
        self.stopped = true;
        self.binding
            .role
            .check("Stop", unsafe { self.client.Stop() })?;
        self.binding.verify(true)
    }
    fn report(&self) {
        let name = self.binding.role.label();
        if let Some(track) = &self.track {
            println!("{name} estimated_silent_packets={}", self.bridge.estimated);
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
        if !self.stopped {
            let _ = unsafe { self.client.Stop() };
        }
    }
}
fn check(mic: bool, volatile: bool) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut render = Stream::open(Role::Loopback, volatile)?;
    let mut input = if mic {
        Some(Stream::open(Role::Microphone, volatile)?)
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
    render.finish()?;
    if let Some(stream) = input.as_mut() {
        stream.finish()?;
    }
    render.report();
    if let Some(stream) = input {
        stream.report();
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
        Some("--av-fixture") => return Ok(av::run(false)?),
        Some("--av-volatile") => return Ok(av::run(true)?),
        Some("--loopback") => (false, false),
        Some("--loopback-and-mic") => (true, false),
        Some("--mix-volatile") => (true, true),
        _ => return Err(
            "select --loopback, --loopback-and-mic, --mix-volatile, --av-fixture or --av-volatile"
                .into(),
        ),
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
