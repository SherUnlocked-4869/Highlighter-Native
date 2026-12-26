//! Optional WASAPI capture and FFmpeg mixing for the recording engine. Any
//! per-track failure is returned to the caller so the video and the remaining
//! audio tracks can still be finalized.
use super::ActiveClock;
mod route;
pub(super) use route::Route;
use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole, eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize, STGM_READ,
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
        },
    },
    core::PCWSTR,
};

const SILENCE_STEP: usize = 16 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MIX_RATE: u32 = 48_000;
pub(super) const WAVE_LIMIT: &str = "WAV size limit";

struct WaveData {
    bytes: u64,
    capacity: u64,
}

impl WaveData {
    fn new(header_bytes: usize) -> Self {
        Self { bytes: 0, capacity: super::space::MAX_WAV_BYTES.saturating_sub(header_bytes as u64) }
    }

    // Never wrap the RIFF length or write half a sample frame at the limit.
    // The interrupted-input path can then rescue all prior complete packets.
    fn check(&self, packet: usize) -> Result<(), String> {
        if packet as u64 > self.capacity.saturating_sub(self.bytes) {
            Err(WAVE_LIMIT.to_owned())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    System,
    Application,
    Microphone,
}

impl Source {
    pub(super) fn bit(self) -> u8 {
        match self {
            Self::System | Self::Application => 1,
            Self::Microphone => 2,
        }
    }
    fn debug_name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Application => "application",
            Self::Microphone => "microphone",
        }
    }
}

pub(super) struct MixTrack {
    pub path: PathBuf,
    pub gain: u32,
    pub source: Source,
}

/// Capture one selected source (playback, application or microphone) into a WAV
/// file. Run on a dedicated thread; failures leave the caller to publish the
/// video and any remaining tracks.
pub(super) fn capture(
    file: &mut File,
    route: &Route,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    clock: Arc<ActiveClock>,
    startup: &super::inputs::WorkerStart,
) -> Result<(), String> {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    if !initialized {
        return Err("CoInitializeEx failed".to_owned());
    }
    let result = capture_endpoint(file, route, stop, paused, clock, startup);
    unsafe { CoUninitialize() };
    result
}

fn capture_endpoint(
    file: &mut File,
    route: &Route,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    clock: Arc<ActiveClock>,
    startup: &super::inputs::WorkerStart,
) -> Result<(), String> {
    let source = route.source();
    let name = source.debug_name();
    let (client, format_owner, stream_flags) = route.client(&stop)?;
    let format_ptr = format_owner.ptr();
    let format = unsafe { *format_ptr };
    let block_align = format.nBlockAlign.max(1) as usize;
    let average_rate = format.nAvgBytesPerSec.max(1);
    let format_len = size_of::<WAVEFORMATEX>() + format.cbSize as usize;
    if format_len > 4096 {
        return Err(format!("{name} unreasonable audio format"));
    }
    let format_bytes =
        unsafe { std::slice::from_raw_parts(format_ptr.cast::<u8>(), format_len) }.to_vec();
    route.check()?;
    if let Err(error) = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags,
            10_000_000,
            0,
            format_ptr,
            None,
        )
    } {
        return Err(format!("{name} init: {error}"));
    }
    let capture: IAudioCaptureClient =
        unsafe { client.GetService() }.map_err(|e| format!("{name} capture service: {e}"))?;
    let mut header = Vec::with_capacity(28 + format_bytes.len());
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&(format_bytes.len() as u32).to_le_bytes());
    header.extend_from_slice(&format_bytes);
    header.extend_from_slice(b"data");
    header.extend_from_slice(&0u32.to_le_bytes());
    file.write_all(&header)
        .map_err(|e| format!("{name} wav header: {e}"))?;
    let data_size_pos = 24u64 + format_bytes.len() as u64;
    let mut data_len = WaveData::new(header.len());
    startup.prepared(&stop)?;
    route.check()?;
    if stop.load(Ordering::Acquire) {
        return Err("audio start cancelled".into());
    }
    unsafe { client.Start() }.map_err(|e| format!("{name} start: {e}"))?;
    struct Running<'a>(&'a IAudioClient);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            let _ = unsafe { self.0.Stop() };
        }
    }
    let running = Running(&client);
    let start_stamp = startup.started(&stop)?;
    let stream = Stream { block_align, average_rate, start_stamp };
    loop {
        route.check()?;
        if stop.load(Ordering::Acquire) {
            break;
        }
        drain(&capture, &mut data_len, file, &stream, route, name)?;
        if paused.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let target = clock.elapsed().saturating_sub(Duration::from_millis(8));
        let written = Duration::from_secs_f64(data_len.bytes as f64 / average_rate as f64);
        if target > written + Duration::from_millis(45) {
            pad_silence(
                file,
                &mut data_len,
                block_align,
                average_rate,
                target - written,
            )?;
        }
        thread::sleep(Duration::from_millis(5));
    }
    drop(running);
    let total_active = clock.elapsed();
    let written = Duration::from_secs_f64(data_len.bytes as f64 / average_rate as f64);
    if total_active > written + Duration::from_millis(45) {
        pad_silence(
            file,
            &mut data_len,
            block_align,
            average_rate,
            total_active - written,
        )?;
    }
    let file_len = file
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("{name} wav end: {e}"))?;
    file.seek(SeekFrom::Start(4))
        .map_err(|e| format!("{name} wav riff seek: {e}"))?;
    let riff = u32::try_from(file_len.saturating_sub(8)).map_err(|_| WAVE_LIMIT.to_owned())?;
    file.write_all(&riff.to_le_bytes())
        .map_err(|e| format!("{name} wav riff size: {e}"))?;
    file.seek(SeekFrom::Start(data_size_pos))
        .map_err(|e| format!("{name} wav data seek: {e}"))?;
    let data_size = u32::try_from(data_len.bytes).map_err(|_| WAVE_LIMIT.to_owned())?;
    file.write_all(&data_size.to_le_bytes())
        .map_err(|e| format!("{name} wav data size: {e}"))?;
    file.flush().map_err(|e| format!("{name} wav flush: {e}"))?;
    Ok(())
}

/// Audio used by the meter and by preview never goes through the recording writer.
pub(super) fn pcm_client(input: Option<&str>) -> windows::core::Result<IAudioClient> {
    use windows::Win32::Media::Audio::{AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, WAVE_FORMAT_PCM};
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: MIX_RATE,
        nAvgBytesPerSec: MIX_RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = match input {
            Some("") => devices.GetDefaultAudioEndpoint(eCapture, eConsole)?,
            Some(id) => {
                let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
                devices.GetDevice(PCWSTR(wide.as_ptr()))?
            }
            None => devices.GetDefaultAudioEndpoint(eRender, eConsole)?,
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            1_000_000,
            0,
            &format,
            None,
        )?;
        Ok(client)
    }
}

pub(super) fn with_com(
    run: impl FnOnce() -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = run();
    unsafe { CoUninitialize() };
    result
}

#[derive(Default)]
struct Levels {
    stop: AtomicBool,
    current: AtomicU32,
    peak: AtomicU32,
    done: AtomicBool,
    failed: AtomicBool,
}

/// One explicitly requested, five-second check. Keep only the level, never PCM.
pub struct MicCheck(Arc<Levels>);

impl MicCheck {
    pub fn start(device: String) -> Result<Self, &'static str> {
        let levels = Arc::new(Levels::default());
        let worker = levels.clone();
        thread::Builder::new()
            .name("recording-mic-check".into())
            .spawn(move || {
                let result = with_com(|| measure_input(&device, &worker));
                worker.failed.store(result.is_err(), Ordering::Release);
                worker.done.store(true, Ordering::Release);
            })
            .map_err(|_| "无法检查麦克风")?;
        Ok(Self(levels))
    }
    pub fn done(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }
    pub fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Acquire)
    }
    pub fn level(&self) -> u32 {
        if self.done() {
            self.0.peak.load(Ordering::Relaxed)
        } else {
            self.0.current.load(Ordering::Relaxed)
        }
    }
}
impl Drop for MicCheck {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Release);
    }
}

/// The decoder owns the clock. Keep at most a few milliseconds queued ahead of
/// the frame and keep draining the pipe if the default endpoint disappears.
pub(super) fn preview_pcm(
    mut pipe: std::process::ChildStderr,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
) {
    use std::io::Read;
    use windows::Win32::Media::Audio::IAudioRenderClient;
    let result = with_com(|| {
        let client = pcm_client(None)?;
        let render: IAudioRenderClient = unsafe { client.GetService()? };
        let capacity = unsafe { client.GetBufferSize()? }.min(2400);
        if capacity == 0 {
            return Err(windows::core::Error::from(windows::core::HRESULT(
                0x80004005u32 as i32,
            )));
        }
        let mut buf = [0u8; 3840];
        let mut tail = 0;
        let mut started = false;
        while !stop.load(Ordering::Acquire) {
            let Ok(n) = pipe.read(&mut buf[tail..]) else {
                break;
            };
            if n == 0 {
                break;
            }
            let bytes = tail + n;
            let mut offset = 0;
            let mut last_write = std::time::Instant::now();
            while offset + 4 <= bytes && !stop.load(Ordering::Acquire) {
                let free = capacity.saturating_sub(unsafe { client.GetCurrentPadding()? });
                let count = free.min(((bytes - offset) / 4) as u32);
                if count == 0 {
                    if last_write.elapsed() > Duration::from_millis(500) {
                        return Err(windows::core::Error::from(windows::core::HRESULT(
                            0x80004005u32 as i32,
                        )));
                    }
                    thread::sleep(Duration::from_millis(4));
                    continue;
                }
                unsafe {
                    let dest = render.GetBuffer(count)?;
                    std::ptr::copy_nonoverlapping(
                        buf.as_ptr().add(offset),
                        dest,
                        count as usize * 4,
                    );
                    render.ReleaseBuffer(count, 0)?;
                    if !started {
                        client.Start()?;
                        started = true;
                    }
                }
                offset += count as usize * 4;
                last_write = std::time::Instant::now();
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
            tail = bytes - offset;
            buf.copy_within(offset..bytes, 0);
        }
        if started {
            unsafe { client.Stop()? };
        }
        Ok(())
    });
    if result.is_err() && !stop.load(Ordering::Acquire) {
        failed.store(true, Ordering::Release);
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
    }
}

fn measure_input(device: &str, levels: &Levels) -> windows::core::Result<()> {
    let client = pcm_client(Some(device))?;
    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    if levels.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    unsafe { client.Start()? };
    let started = std::time::Instant::now();
    let mut last = started;
    let mut peak = 0;
    while !levels.stop.load(Ordering::Acquire) && started.elapsed() < Duration::from_secs(5) {
        if unsafe { capture.GetNextPacketSize()? } > 0 {
            let (mut data, mut frames, mut flags) = (null_mut(), 0, 0);
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)? };
            if !data.is_null() && flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                // Shared-mode PCM16, two interleaved channels, borrowed until ReleaseBuffer.
                let samples = unsafe { std::slice::from_raw_parts(data, frames as usize * 4) };
                for pair in samples.chunks_exact(2) {
                    peak = peak.max(u32::from(
                        i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs(),
                    ));
                }
            }
            unsafe { capture.ReleaseBuffer(frames)? };
            levels
                .peak
                .fetch_max(peak * 1000 / 32768, Ordering::Relaxed);
        } else {
            thread::sleep(Duration::from_millis(10));
        }
        if last.elapsed() >= Duration::from_millis(120) {
            levels.current.store(peak * 1000 / 32768, Ordering::Relaxed);
            peak = 0;
            last = std::time::Instant::now();
        }
    }
    unsafe { client.Stop() }
}

fn device_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let mut value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let raw = unsafe { PropVariantToStringAlloc(&value) }.ok();
    let text = raw.and_then(|raw| {
        if raw.is_null() {
            return None;
        }
        let text = unsafe { raw.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
        text
    });
    let _ = unsafe { PropVariantClear(&mut value) };
    text.filter(|text| !text.trim().is_empty())
}

/// Enumerate active capture (microphone) endpoints with stable device IDs and
/// friendly names. COM failures return an empty list instead of failing the UI.
pub(super) fn list_microphones() -> Vec<(String, String)> {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let result = (|| -> Option<Vec<(String, String)>> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
        let collection =
            unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }.ok()?;
        let count = unsafe { collection.GetCount() }.ok()?;
        let mut devices = Vec::new();
        for index in 0..count {
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            let Ok(raw) = (unsafe { device.GetId() }) else {
                continue;
            };
            if raw.is_null() {
                continue;
            }
            let id = String::from_utf16_lossy(unsafe { raw.as_wide() });
            unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
            if id.is_empty() {
                continue;
            }
            let name = device_name(&device).unwrap_or_else(|| format!("麦克风 {}", index + 1));
            devices.push((id, name));
        }
        Some(devices)
    })()
    .unwrap_or_default();
    if initialized {
        unsafe { CoUninitialize() };
    }
    result
}

fn at_or_after(stamp: u64, flags: u32, threshold: i64) -> bool {
    // WASAPI may flag an invalid QPC position. It cannot prove that a
    // buffered packet was produced after a pause or unmute.
    threshold == 0
        || (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0 && stamp >= threshold as u64)
}

fn take_packet(
    stamp: u64,
    flags: u32,
    start_stamp: i64,
    paused: &AtomicBool,
    stop: &AtomicBool,
    resume_after: &std::sync::atomic::AtomicI64,
) -> bool {
    // resume() writes the threshold before publishing paused=false. Load
    // it only after the acquire on paused to reject buffered pause audio.
    !paused.load(Ordering::Acquire)
        && !stop.load(Ordering::Acquire)
        && at_or_after(stamp, flags, start_stamp.max(resume_after.load(Ordering::Acquire)))
}

struct Stream {
    block_align: usize,
    average_rate: u32,
    start_stamp: i64,
}

impl Stream {
    fn leading_gap(&self, stamp: u64, active: Duration) -> Duration {
        let ticks = stamp.saturating_sub(self.start_stamp as u64);
        Duration::from_nanos(ticks.saturating_mul(100)).min(active)
    }
}

fn drain(
    capture: &IAudioCaptureClient,
    data_len: &mut WaveData,
    file: &mut File,
    stream: &Stream,
    route: &Route,
    name: &str,
) -> Result<(), String> {
    let rec = super::recorder();
    loop {
        if rec.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let next = unsafe { capture.GetNextPacketSize() }
            .map_err(|e| format!("{name} packet size: {e}"))?;
        if next == 0 {
            return Ok(());
        }
        let mut data: *mut u8 = null_mut();
        let mut frames = 0u32;
        let mut flags = 0u32;
        let mut stamp = 0u64;
        unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut stamp)) }
            .map_err(|e| format!("{name} get buffer: {e}"))?;
        let (mute, resume) = match route.source() {
            Source::Microphone => (&rec.mic_muted, &rec.mic_after),
            Source::System | Source::Application => (&rec.system_muted, &rec.system_after),
        };
        let write = (|| -> Result<(), String> {
            route.check()?;
            if frames > 0 && take_packet(stamp, flags, stream.start_stamp, &rec.paused, &rec.stop, &rec.resume_after)
            {
                let block_align = stream.block_align;
                if data_len.bytes == 0 {
                    // A late first packet belongs after the startup gap.
                    // Never append the missing silence after that sample.
                    let gap = stream.leading_gap(stamp, rec.clock.elapsed());
                    pad_silence(file, data_len, block_align, stream.average_rate, gap)?;
                }
                let muted = mute.load(Ordering::Acquire)
                    || !at_or_after(stamp, flags, resume.load(Ordering::Acquire));
                let bytes = (frames as usize).checked_mul(block_align)
                    .filter(|n| *n <= 16 * 1024 * 1024)
                    .ok_or_else(|| format!("{name} invalid packet size"))?;
                if muted || data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    write_silence(file, data_len, bytes)?;
                } else {
                    data_len.check(bytes)?;
                    let slice = unsafe { std::slice::from_raw_parts(data, bytes) };
                    file.write_all(slice)
                        .map_err(|e| format!("{name} write audio: {e}"))?;
                    data_len.bytes += bytes as u64;
                }
            }
            Ok(())
        })();
        unsafe { capture.ReleaseBuffer(frames) }
            .map_err(|e| format!("{name} release buffer: {e}"))?;
        write?;
    }
}

fn pad_silence(
    file: &mut File,
    data_len: &mut WaveData,
    block_align: usize,
    average_rate: u32,
    gap: Duration,
) -> Result<(), String> {
    let target_bytes = (gap.as_secs_f64() * average_rate as f64) as usize;
    let bytes = target_bytes - target_bytes % block_align.max(1);
    write_silence(file, data_len, bytes)
}

fn write_silence(file: &mut File, data_len: &mut WaveData, bytes: usize) -> Result<(), String> {
    data_len.check(bytes)?;
    let zeroes = [0u8; SILENCE_STEP];
    let mut left = bytes;
    while left > 0 {
        let step = left.min(SILENCE_STEP);
        file.write_all(&zeroes[..step])
            .map_err(|e| format!("silence: {e}"))?;
        data_len.bytes += step as u64;
        left -= step;
    }
    Ok(())
}

/// Mix the retained tracks to 48 kHz stereo with per-track gain, a shared
/// limiter and AAC, copying the H.264 stream. Only legacy recovery uses Vorbis.
pub(super) fn mux(ffmpeg: &Path, video: &Path, tracks: &[MixTrack], output: &Path) -> bool {
    if tracks.is_empty() {
        return false;
    }
    let filter = mix_filter(tracks);
    let mut command = Command::new(ffmpeg);
    command
        .args(["-y", "-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(["-abort_on", "empty_output_stream"])
        .arg("-i")
        .arg(video);
    for track in tracks {
        command.arg("-i").arg(&track.path);
    }
    command.args([
        "-filter_complex",
        &filter,
        "-map",
        "0:v:0",
        "-map",
        "[aout]",
        "-c:v",
        "copy",
    ]);
    if output.extension().is_some_and(|ext| ext == "webm") {
        command.args(["-c:a", "libvorbis", "-q:a", "5"]);
    } else {
        command.args(["-c:a", "aac", "-b:a", "160k"]);
    }
    command
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    // Allow longer finalization for large tracks, with an upper bound on a stuck muxer.
    let bytes = tracks
        .iter()
        .filter_map(|track| track.path.metadata().ok())
        .map(|m| m.len())
        .sum::<u64>();
    let timeout = Duration::from_secs((30 + bytes / (4 * 1024 * 1024)).min(900));
    command
        .spawn()
        .is_ok_and(|mut child| super::wait_encoder(&mut child, timeout))
        && output
            .metadata()
            .map(|meta| meta.len() > 0)
            .unwrap_or(false)
}

fn mix_filter(tracks: &[MixTrack]) -> String {
    let mut filter = String::new();
    for (index, track) in tracks.iter().enumerate() {
        let input = index + 1;
        let gain = f64::from(track.gain) / 100.0;
        filter.push_str(&format!(
            "[{input}:a]aresample={MIX_RATE},aformat=sample_fmts=fltp:channel_layouts=stereo,volume={gain:.3}[t{index}];"
        ));
    }
    if tracks.len() == 1 {
        filter.push_str("[t0]alimiter=limit=0.95:level=0[aout]");
    } else {
        for index in 0..tracks.len() {
            filter.push_str(&format!("[t{index}]"));
        }
        filter.push_str(&format!(
            "amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95:level=0[aout]",
            tracks.len()
        ));
    }
    filter
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_first_sample_has_leading_silence_bounded_by_active_time() {
        let stream = Stream { block_align: 4, average_rate: 192_000, start_stamp: 50 };
        assert_eq!(stream.leading_gap(50, Duration::from_secs(5)), Duration::ZERO);
        assert_eq!(stream.leading_gap(20_000_050, Duration::from_secs(5)), Duration::from_secs(2));
        assert_eq!(stream.leading_gap(20_000_050, Duration::from_millis(80)), Duration::from_millis(80));
    }

    #[test]
    fn delayed_playback_packets_cannot_cross_pause_resume_or_stop() {
        let paused = AtomicBool::new(false);
        let stopped = AtomicBool::new(false);
        let after = std::sync::atomic::AtomicI64::new(0);
        let takes = |stamp| take_packet(stamp, 0, 10, &paused, &stopped, &after);
        let uncertain = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
        assert!(at_or_after(0, uncertain, 0));
        assert!(!takes(9));
        assert!(!take_packet(11, uncertain, 10, &paused, &stopped, &after));
        assert!(takes(11));
        paused.store(true, Ordering::Release);
        assert!(!takes(12));
        after.store(20, Ordering::Release);
        paused.store(false, Ordering::Release);
        assert!(!takes(12));
        assert!(takes(20));
        assert!(!take_packet(30, uncertain, 10, &paused, &stopped, &after));
        stopped.store(true, Ordering::Release);
        assert!(!takes(21));
    }

    #[test]
    fn wave_capacity_counts_the_header_and_rejects_a_whole_packet_at_the_limit() {
        for header in [44, 46, 68] {
            let mut payload = WaveData::new(header);
            payload.bytes = (payload.capacity / 8 - 1) * 8;
            assert!(payload.check(8).is_ok());
            let before = payload.bytes;
            assert_eq!(payload.check(16).unwrap_err(), WAVE_LIMIT);
            assert_eq!(payload.bytes, before);
            assert!(payload.bytes + header as u64 + 8 <= super::super::space::MAX_WAV_BYTES);
        }
    }

    fn track(name: &str, gain: u32, source: Source) -> MixTrack {
        MixTrack {
            path: PathBuf::from(name),
            gain,
            source,
        }
    }

    #[test]
    fn mix_filter_resamples_gains_and_limits_single_and_mixed_tracks() {
        let single = [track("system.wav", 100, Source::System)];
        let filter = mix_filter(&single);
        assert!(filter.contains(
            "[1:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume=1.000[t0]"
        ));
        assert!(filter.ends_with("[t0]alimiter=limit=0.95:level=0[aout]"));
        assert!(!filter.contains("amix"));

        let mixed = [
            track("system.wav", 100, Source::System),
            track("mic.wav", 150, Source::Microphone),
        ];
        let filter = mix_filter(&mixed);
        assert!(filter.contains(
            "[1:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume=1.000[t0];"
        ));
        assert!(filter.contains(
            "[2:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume=1.500[t1];"
        ));
        assert!(filter.ends_with(
            "[t0][t1]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95:level=0[aout]"
        ));
    }
}
