//! FFmpeg lookup, capability probes and bounded child process I/O shared by
//! recording, project playback/export and recovery. Keep probes off the UI.
use super::*;

pub(super) fn remux_video(ffmpeg: &Path, video: &Path, output: &Path) -> bool {
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-abort_on",
            "empty_output_stream",
            "-fflags",
            "+genpts",
            "-i",
        ])
        .arg(video)
        .args(["-map", "0:v:0", "-c:v", "copy"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    status.is_ok_and(|mut child| wait_encoder(&mut child, Duration::from_secs(120)))
        && output
            .metadata()
            .map(|meta| meta.len() > 0)
            .unwrap_or(false)
}
pub(super) fn ffmpeg_disk_failure(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    [
        "no space left",
        "disk full",
        "not enough space",
        "quota exceeded",
        "磁盘空间不足",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Drain concurrently with both the encoder and the progress reader. Keep
/// only a bounded byte suffix for classification, never display or log it.
pub(super) fn stderr_reader(
    child: &mut std::process::Child,
) -> Option<thread::JoinHandle<Vec<u8>>> {
    let stream = child.stderr.take()?;
    thread::Builder::new()
        .name("highlighter-ffmpeg-errors".into())
        .spawn(move || error_tail(stream))
        .ok()
}

fn error_tail(mut stream: impl Read) -> Vec<u8> {
    const LIMIT: usize = 8192;
    let mut bytes = Vec::with_capacity(LIMIT);
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let discard = (bytes.len() + n).saturating_sub(LIMIT);
                bytes.drain(..discard);
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    bytes
}

#[test]
fn diagnostics_drain_unbounded_input_but_only_retain_the_last_eight_kib() {
    let mut noisy = vec![b'X'; 8192 * 128 + 5];
    noisy.extend_from_slice(b"disk full");
    let tail = error_tail(noisy.as_slice());
    assert_eq!(tail, noisy[noisy.len() - 8192..]);
    assert!(ffmpeg_disk_failure(&String::from_utf8_lossy(&tail)));
}
pub(super) fn wait_encoder(child: &mut std::process::Child, timeout: Duration) -> bool {
    wait_cancellable(child, timeout, None)
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
}

fn wait_cancellable(
    child: &mut std::process::Child,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if cancelled(cancel) || Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn parse_ffmpeg_encoders(output: &str) -> (bool, bool) {
    let mut h264 = false;
    let mut aac = false;
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if flags.len() != 6 || !flags.chars().all(|c| "VASFXBD.".contains(c)) {
            continue;
        }
        if flags.starts_with('V') && name == "libx264" {
            h264 = true;
        } else if flags.starts_with('A') && name == "aac" {
            aac = true;
        }
    }
    (h264, aac)
}
/// Read only one bounded stream while the worker enforces a process deadline.
/// FFmpeg's metadata-only invocation exits nonzero but still returns useful stderr.
pub(super) fn media_output(
    command: &mut Command,
    stderr: bool,
    seconds: u64,
    limit: u64,
) -> Option<Vec<u8>> {
    output_cancellable(command, stderr, seconds, limit, None)
}

pub(super) fn output_cancellable(
    command: &mut Command,
    stderr: bool,
    seconds: u64,
    limit: u64,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<u8>> {
    if cancelled(cancel) {
        return None;
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(if stderr {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(if stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let stream: Option<Box<dyn Read + Send>> = if stderr {
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    } else {
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    };
    let reader = thread::Builder::new()
        .name("highlighter-media-read".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            stream?.take(limit + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= limit).then_some(bytes)
        });
    let Ok(reader) = reader else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let success = wait_cancellable(&mut child, Duration::from_secs(seconds), cancel);
    let bytes = reader.join().ok()??;
    if cancelled(cancel) || (!success && !stderr) {
        return None;
    }
    Some(bytes)
}

pub(super) fn ffmpeg_capabilities(path: &Path, option: &str) -> Option<Vec<u8>> {
    capabilities_cancellable(path, option, None)
}

pub(super) fn capabilities_cancellable(
    path: &Path,
    option: &str,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<u8>> {
    output_cancellable(
        Command::new(path).args(["-hide_banner", option]),
        false,
        4,
        512 * 1024,
        cancel,
    )
}

fn probe_ffmpeg(path: &Path, cancel: Option<&AtomicBool>) -> Option<(bool, bool)> {
    let bytes = output_cancellable(
        Command::new(path).args(["-hide_banner", "-encoders"]),
        false,
        4,
        512 * 1024,
        cancel,
    )?;
    Some(parse_ffmpeg_encoders(&String::from_utf8_lossy(&bytes)))
}
/// Prefer an encoder beside the executable (or in its tools folder), then
/// fall back to PATH. Only new recordings require the MP4 encoders. Playback,
/// stream-copy recovery and independently checked exports can use other builds.
pub(super) fn find_ffmpeg(settings: Option<&RecordingSettings>) -> Result<PathBuf, u8> {
    find_cancellable(settings, None)
}

pub(super) fn find_cancellable(
    settings: Option<&RecordingSettings>,
    cancel: Option<&AtomicBool>,
) -> Result<PathBuf, u8> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [dir.join("ffmpeg.exe"), dir.join("tools").join("ffmpeg.exe")] {
            if candidate.is_file() {
                candidates.push(candidate);
            }
        }
    }
    candidates.push(PathBuf::from("ffmpeg"));
    let mut error = ERROR_NO_ENCODER;
    for candidate in candidates {
        if cancelled(cancel) {
            break;
        }
        let Some((h264, aac)) = probe_ffmpeg(&candidate, cancel) else {
            continue;
        };
        if let Some(settings) = settings {
            if !h264 {
                if error == ERROR_NO_ENCODER {
                    error = ERROR_ENCODER_H264;
                }
                continue;
            }
            if (settings.audio_system || settings.audio_microphone) && !aac {
                error = ERROR_ENCODER_AAC;
                continue;
            }
        }
        return Ok(candidate);
    }
    Err(error)
}

#[cfg(test)]
#[test]
fn encoder_capability_and_disk_failure_messages_remain_distinct() {
    assert_eq!(
        error_key(ERROR_DISK),
        "无法写入录制文件（磁盘空间不足或路径不可写）"
    );
    assert!(ffmpeg_disk_failure(
        "av_interleaved_write_frame(): No space left on device"
    ));
    assert!(ffmpeg_disk_failure("Error writing trailer: Disk full"));
    assert!(!ffmpeg_disk_failure("Conversion failed!"));
    assert_eq!(
        parse_ffmpeg_encoders("Encoders:\n V....D libx264 H.264\n A....D aac AAC\n"),
        (true, true)
    );
    assert_eq!(
        parse_ffmpeg_encoders(" V....D libx264rgb H.264"),
        (false, false)
    );
    assert_eq!(parse_ffmpeg_encoders(" A....D aac AAC"), (false, true));
    assert_eq!(parse_ffmpeg_encoders(""), (false, false));
    assert_eq!(
        error_key(ERROR_ENCODER_H264),
        "FFmpeg 缺少 H.264（libx264）视频编码支持，请更换完整版 FFmpeg"
    );
    assert_eq!(
        error_key(ERROR_ENCODER_AAC),
        "FFmpeg 缺少 AAC 音频编码支持，请关闭声音录制或更换完整版 FFmpeg"
    );
}

#[test]
#[ignore = "uses HIGHLIGHTER_TEST_FFMPEG with a generated silent source"]
fn stop_slow_region_probe_before_process_deadline() {
    let path = std::env::var_os("HIGHLIGHTER_TEST_FFMPEG").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let work = thread::spawn(move || {
        output_cancellable(
            Command::new(path).args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "color=size=32x32:rate=10:duration=8",
                "-f",
                "null",
                "-",
            ]),
            false,
            4,
            512,
            Some(&flag),
        )
    });
    thread::sleep(Duration::from_millis(250));
    assert!(!work.is_finished());
    let now = Instant::now();
    cancel.store(true, Ordering::Release);
    assert!(work.join().unwrap().is_none());
    eprintln!("cancellation to child collection: {:?}", now.elapsed());
    assert!(now.elapsed() < Duration::from_secs(2));
}
