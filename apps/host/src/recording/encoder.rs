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
pub(super) fn wait_encoder(child: &mut std::process::Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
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
    let success = wait_encoder(&mut child, Duration::from_secs(seconds));
    let bytes = reader.join().ok()??;
    if !success && !stderr {
        return None;
    }
    Some(bytes)
}

pub(super) fn ffmpeg_capabilities(path: &Path, option: &str) -> Option<Vec<u8>> {
    media_output(
        Command::new(path).args(["-hide_banner", option]),
        false,
        4,
        512 * 1024,
    )
}

fn probe_ffmpeg(path: &Path) -> Option<(bool, bool)> {
    let bytes = ffmpeg_capabilities(path, "-encoders")?;
    Some(parse_ffmpeg_encoders(&String::from_utf8_lossy(&bytes)))
}
/// Prefer an encoder beside the executable (or in its tools folder), then
/// fall back to PATH. Only new recordings require the MP4 encoders. Playback,
/// stream-copy recovery and independently checked exports can use other builds.
pub(super) fn find_ffmpeg(settings: Option<&RecordingSettings>) -> Result<PathBuf, u8> {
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
        let Some((h264, aac)) = probe_ffmpeg(&candidate) else {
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
