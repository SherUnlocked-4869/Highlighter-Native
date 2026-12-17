//! Optional WASAPI loopback capture for the recording engine. Any failure is
//! returned to the caller so the video can still be finalized without audio.
use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    path::Path,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
        eConsole, eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};

const SILENCE_STEP: usize = 16 * 1024;

/// Capture the default render endpoint in loopback mode into a WAV file. Run
/// on a dedicated thread; failures leave the caller to publish video only.
pub(super) fn loopback(
    wav_path: &Path,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    if !initialized {
        return Err("CoInitializeEx failed".to_owned());
    }
    let result = capture(wav_path, stop, paused);
    unsafe { CoUninitialize() };
    result
}

fn capture(wav_path: &Path, stop: Arc<AtomicBool>, paused: Arc<AtomicBool>) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("enumerator: {e}"))?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| format!("render endpoint: {e}"))?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("audio client: {e}"))?;
    let format_ptr = unsafe { client.GetMixFormat() }.map_err(|e| format!("mix format: {e}"))?;
    if format_ptr.is_null() {
        return Err("empty mix format".to_owned());
    }
    let format = unsafe { *format_ptr };
    let block_align = format.nBlockAlign.max(1) as usize;
    let rate = format.nSamplesPerSec.max(1);
    let average_rate = format.nAvgBytesPerSec.max(1);
    let format_len = size_of::<WAVEFORMATEX>() + format.cbSize as usize;
    if format_len > 4096 {
        return Err("unreasonable audio format".to_owned());
    }
    let format_bytes = unsafe { std::slice::from_raw_parts(format_ptr.cast::<u8>(), format_len) }.to_vec();
    if let Err(error) = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            10_000_000,
            0,
            format_ptr,
            None,
        )
    } {
        return Err(format!("loopback init: {error}"));
    }
    let capture: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|e| format!("capture service: {e}"))?;
    let mut file = File::create(wav_path).map_err(|e| format!("create wav: {e}"))?;
    let mut header = Vec::with_capacity(28 + format_bytes.len());
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&(format_bytes.len() as u32).to_le_bytes());
    header.extend_from_slice(&format_bytes);
    header.extend_from_slice(b"data");
    header.extend_from_slice(&0u32.to_le_bytes());
    file.write_all(&header).map_err(|e| format!("wav header: {e}"))?;
    let data_size_pos = 24u64 + format_bytes.len() as u64;
    let mut data_len = 0u64;
    unsafe { client.Start() }.map_err(|e| format!("audio start: {e}"))?;
    let mut active_since = Instant::now();
    let mut accumulated = Duration::ZERO;
    let mut paused_at: Option<Instant> = None;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if paused.load(Ordering::Acquire) {
            if paused_at.is_none() {
                accumulated = accumulated.saturating_add(active_since.elapsed());
                paused_at = Some(Instant::now());
            }
            drain(&capture, &mut data_len, &mut file, block_align, false)?;
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        if paused_at.take().is_some() {
            active_since = Instant::now();
        }
        drain(&capture, &mut data_len, &mut file, block_align, true)?;
        let active_elapsed = accumulated + active_since.elapsed();
        let written = Duration::from_secs_f64(data_len as f64 / average_rate as f64);
        let target = active_elapsed.saturating_sub(Duration::from_millis(8));
        if target > written + Duration::from_millis(45) {
            let gap = target - written;
            pad_silence(&mut file, &mut data_len, block_align, average_rate, gap)?;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = unsafe { client.Stop() };
    let total_active = accumulated
        + if paused_at.is_some() { Duration::ZERO } else { active_since.elapsed() };
    let written = Duration::from_secs_f64(data_len as f64 / average_rate as f64);
    if total_active > written + Duration::from_millis(45) {
        let gap = total_active - written;
        pad_silence(&mut file, &mut data_len, block_align, average_rate, gap)?;
    }
    let file_len = file.seek(SeekFrom::End(0)).map_err(|e| format!("wav end: {e}"))?;
    file.seek(SeekFrom::Start(4)).map_err(|e| format!("wav riff seek: {e}"))?;
    file.write_all(&((file_len.saturating_sub(8)) as u32).to_le_bytes())
        .map_err(|e| format!("wav riff size: {e}"))?;
    file.seek(SeekFrom::Start(data_size_pos)).map_err(|e| format!("wav data seek: {e}"))?;
    file.write_all(&(data_len.min(u64::from(u32::MAX)) as u32).to_le_bytes())
        .map_err(|e| format!("wav data size: {e}"))?;
    file.flush().map_err(|e| format!("wav flush: {e}"))?;
    let _ = rate;
    Ok(())
}

fn drain(
    capture: &IAudioCaptureClient,
    data_len: &mut u64,
    file: &mut File,
    block_align: usize,
    write_audio: bool,
) -> Result<(), String> {
    loop {
        let next = unsafe { capture.GetNextPacketSize() }.map_err(|e| format!("packet size: {e}"))?;
        if next == 0 {
            return Ok(());
        }
        let mut data: *mut u8 = null_mut();
        let mut frames = 0u32;
        let mut flags = 0u32;
        unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
            .map_err(|e| format!("get buffer: {e}"))?;
        if write_audio
            && frames > 0
            && !data.is_null()
            && flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0
        {
            let bytes = (frames as usize).saturating_mul(block_align).min(16 * 1024 * 1024);
            let slice = unsafe { std::slice::from_raw_parts(data, bytes) };
            file.write_all(slice).map_err(|e| format!("write audio: {e}"))?;
            *data_len += bytes as u64;
        }
        unsafe { capture.ReleaseBuffer(frames) }.map_err(|e| format!("release buffer: {e}"))?;
    }
}

fn pad_silence(
    file: &mut File,
    data_len: &mut u64,
    block_align: usize,
    average_rate: u32,
    gap: Duration,
) -> Result<(), String> {
    let target_bytes = (gap.as_secs_f64() * average_rate as f64) as usize;
    let bytes = target_bytes - target_bytes % block_align.max(1);
    let zeroes = [0u8; SILENCE_STEP];
    let mut left = bytes;
    while left > 0 {
        let step = left.min(SILENCE_STEP);
        file.write_all(&zeroes[..step]).map_err(|e| format!("silence: {e}"))?;
        *data_len += step as u64;
        left -= step;
    }
    Ok(())
}
