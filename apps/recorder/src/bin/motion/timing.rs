//! FFmpeg's showinfo is applied after the crop and a microsecond time-base
//! conversion. Keep source PTS across seeks and never reset streams separately.
use super::{Guard, Path, Write, ffmpeg, io};
use std::io::BufRead;

pub(super) fn field(line: &str, name: &str) -> io::Result<i64> {
    line.split_once(name)
        .and_then(|(_, value)| value.split_ascii_whitespace().next())
        .and_then(|s| s.parse().ok())
        .ok_or(io::Error::other("missing decoded timestamp"))
}
pub(super) fn info(line: &str, audio: bool) -> bool {
    line.contains(if audio {
        "Parsed_ashowinfo_"
    } else {
        "Parsed_showinfo_"
    }) && line.contains(" n:")
}
pub(super) fn video_pts(reader: impl BufRead, fps: u32, total: u32) -> io::Result<u64> {
    let mut frames = 0;
    let mut max_error = 0;
    for line in reader.lines() {
        let line = line?;
        if !info(&line, false) {
            continue;
        }
        let pts = field(&line, " pts:")?;
        // The lab WebM stores timestamps at a millisecond time base.
        let expected = (1_000_000_i64 * frames + i64::from(fps / 2)) / i64::from(fps);
        let delta = pts.abs_diff(expected);
        if delta > 1000 || field(&line, " n:")? != frames {
            return Err(io::Error::other(format!(
                "invalid PTS {pts}us for frame {frames} (expected {expected}us)"
            )));
        }
        max_error = max_error.max(delta);
        frames += 1;
    }
    if frames != i64::from(total) {
        return Err(io::Error::other("incomplete frame timestamp trace"));
    }
    Ok(max_error)
}

fn pulse(samples: &[u8], trace: &[u8], audio: bool) -> io::Result<i64> {
    let mut at = 0;
    let mut onset = None;
    let mut expected_pts = None;
    for (seq, line) in String::from_utf8_lossy(trace)
        .lines()
        .filter(|l| info(l, audio))
        .enumerate()
    {
        if field(line, " n:")? != seq as i64 {
            return Err(io::Error::other("non-contiguous decode log"));
        }
        let pts = field(line, " pts:")?;
        let (length, offset) = if audio {
            if expected_pts.is_some_and(|t| pts.abs_diff(t) > 1000) {
                return Err(io::Error::other("audio timestamp discontinuity"));
            }
            let count = field(line, " nb_samples:")?;
            if !(1..=48000).contains(&count) {
                return Err(io::Error::other("invalid audio packet"));
            }
            expected_pts = Some(pts + count * 1_000_000 / 48000);
            let length = count as usize * 2;
            let pcm = samples
                .get(at..at + length)
                .ok_or(io::Error::other("incomplete audio packet"))?;
            let sample = pcm
                .as_chunks::<2>()
                .0
                .iter()
                .position(|s| i16::from_le_bytes(*s).unsigned_abs() > 1800);
            (length, sample.map(|n| n as i64 * 1_000_000 / 48000))
        } else {
            let pixels = samples
                .get(at..at + 16)
                .ok_or(io::Error::other("incomplete flash crop"))?;
            (16, pixels.iter().all(|&v| v > 200).then_some(0))
        };
        if let Some(dt) = offset {
            onset.get_or_insert(pts + dt);
        }
        at += length;
    }
    if at != samples.len() {
        return Err(io::Error::other("unaccounted decoded samples"));
    }
    onset.ok_or(io::Error::other(if audio {
        "missing audio pulse"
    } else {
        "missing flash"
    }))
}
pub(super) fn check_sync(
    guard: &Guard,
    path: &Path,
    log: &mut impl Write,
    second: u32,
) -> io::Result<()> {
    let read = |audio: bool| -> io::Result<i64> {
        let mut cmd = ffmpeg();
        cmd.args([
            "-hide_banner",
            "-nostats",
            "-loglevel",
            "info",
            "-copyts",
            "-threads",
            "4",
            "-filter_threads",
            "2",
            "-ss",
            &format!("{}.800", second - 1),
            "-t",
            "0.5",
            "-protocol_whitelist",
            "file",
            "-f",
            "matroska",
            "-i",
        ])
        .arg(path);
        if audio {
            cmd.args(["-vn","-af","aformat=sample_fmts=s16:sample_rates=48000:channel_layouts=mono,asettb=1/1000000,ashowinfo","-f","s16le"]);
        } else {
            cmd.args([
                "-an",
                "-vf",
                "crop=4:4:60:144,format=gray,settb=AVTB,showinfo=checksum=0",
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
            ]);
        }
        let out = guard.output(cmd.arg("pipe:1"))?;
        if !out.status.success() {
            return Err(io::Error::other("sync decode failed"));
        }
        pulse(&out.stdout, &out.stderr, audio)
    };
    let flash = read(false)?;
    let tone = read(true)?;
    let delta = tone
        .checked_sub(flash)
        .ok_or(io::Error::other("invalid sync timestamps"))?;
    writeln!(
        log,
        "pulse_s={second} flash_pts_us={flash} tone_pts_us={tone} delta_ms={:.3}",
        delta as f64 / 1000.
    )?;
    if delta.unsigned_abs() > 80_000 {
        return Err(io::Error::other("synthetic drift exceeded 80 ms"));
    }
    Ok(())
}

#[test]
fn actual_timestamps_drive_sync() {
    let trace = b"[Parsed_ashowinfo_3] n:0 pts:1080000 nb_samples:2\n";
    assert_eq!(pulse(&[0, 0, 0, 20], trace, true).unwrap(), 1080020);
    assert!(pulse(&[0, 0, 0, 0], trace, true).is_err());
    let image = b"[Parsed_showinfo_2] n:  0 pts: 1000000\n";
    assert_eq!(pulse(&[255; 16], image, false).unwrap(), 1_000_000);
}
#[test]
fn reject_shifted_pts_or_truncated_decode() {
    let trace = &b"[Parsed_showinfo_2] n: 0 pts: 0\n[Parsed_showinfo_2] n: 1 pts: 17000\n"[..];
    assert_eq!(video_pts(trace, 60, 2).unwrap(), 333);
    assert!(video_pts(trace, 30, 2).is_err());
    assert!(video_pts(trace, 60, 3).is_err());
}
