//! Validate each independently drawn slot against its encoded marker. Audit
//! never writes into the recording directory and never captures new pixels.
use super::{Guard, WARMUP, ffmpeg, marker};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
};
#[path = "coverage.rs"]
mod coverage;
#[path = "interruption.rs"]
pub(super) mod interruption;
#[path = "rescue.rs"]
pub(super) mod rescue;
#[cfg(test)]
#[path = "source_loss.rs"]
mod source_loss;
#[path = "timing.rs"]
mod timing;

struct Slots {
    ids: Vec<u32>,
    received: u32,
}
fn parse_slots(input: impl BufRead, fps: u32) -> io::Result<Slots> {
    let mut rows = input.lines();
    if rows.next().transpose()?.as_deref() != Some("slot,source_us,ready_us,write_us,missed_before")
    {
        return Err(io::Error::other("invalid frames.csv header"));
    }
    let mut ids = Vec::new();
    let mut source = None;
    let mut ready = None;
    let mut received = 0;
    for row in rows {
        let row = row?;
        let mut fields = row.split(',');
        let mut number = || {
            fields
                .next()
                .ok_or(io::Error::other("missing frame field"))?
                .parse::<u64>()
                .map_err(io::Error::other)
        };
        let (id, pts, arrival, _write, gap) =
            (number()?, number()?, number()?, number()?, number()?);
        if fields.next().is_some()
            || id >= 7200 * u64::from(fps)
            || gap > 2 * u64::from(fps)
            || id != ids.len() as u64 + gap
            || source.map_or(pts != 0, |previous| pts <= previous)
            || ready.is_some_and(|previous| arrival < previous)
        {
            return Err(io::Error::other(format!("invalid frames.csv at slot {id}")));
        }
        source = Some(pts);
        ready = Some(arrival);
        let last = ids.last().copied().unwrap_or(WARMUP);
        ids.resize(id as usize, last);
        ids.push(id as u32);
        received += 1;
    }
    if ids.is_empty() {
        return Err(io::Error::other("empty frames.csv"));
    }
    Ok(Slots { ids, received })
}

fn read_video(guard: &Guard, path: &Path, fps: u32, slots: &Slots) -> io::Result<u64> {
    let mut decoder = guard.spawn(
        ffmpeg()
            .args([
                "-hide_banner",
                "-loglevel",
                "info",
                "-nostats",
                "-copyts",
                "-threads",
                "4",
                "-filter_threads",
                "2",
                "-protocol_whitelist",
                "file",
                "-f",
                "matroska",
                "-i",
            ])
            .arg(path)
            .args([
                "-an",
                "-vf",
                coverage::FILTER,
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )?;
    let mut pipe = decoder.stdout.take().unwrap();
    let pts = decoder.stderr.take().unwrap();
    let total = slots.ids.len() as u32 + fps;
    let check = std::thread::spawn(move || timing::video_pts(BufReader::new(pts), fps, total));
    let result = (|| {
        let mut row = [0; coverage::WIDTH * 8];
        for (slot, id) in std::iter::repeat_n(WARMUP, fps as usize)
            .chain(slots.ids.iter().copied())
            .enumerate()
        {
            pipe.read_exact(&mut row)?;
            if slot.is_multiple_of(fps as usize) {
                guard.progress();
            }
            coverage::image(&row, id, fps)?;
            for y in [0, coverage::WIDTH] {
                let decoded = marker(|x| row[y + x]);
                if decoded != Some(id) {
                    return Err(io::Error::other(format!(
                        "decoded frame {slot}: expected {id}, found {decoded:?}"
                    )));
                }
            }
        }
        if pipe.read(&mut [0])? != 0 {
            return Err(io::Error::other("extra decoded frame"));
        }
        Ok(())
    })();
    drop(pipe);
    if result.is_err() {
        let _ = decoder.kill();
    }
    let status = decoder.wait()?;
    let pts = check
        .join()
        .map_err(|_| io::Error::other("timestamp check failed"))?;
    result?;
    if !status.success() {
        return Err(io::Error::other("decode failed"));
    }
    pts
}

pub fn check(
    guard: &Guard,
    dir: &Path,
    log: &mut impl Write,
    fps: u32,
    run: Option<(u32, u32, u32)>,
) -> io::Result<()> {
    let path = dir.join("capture.webm");
    let slots = parse_slots(BufReader::new(File::open(dir.join("frames.csv"))?), fps)?;
    let count = slots.ids.len() as u32;
    let received = slots.received;
    if !count.is_multiple_of(fps) || !matches!(count / fps, 10 | 1800 | 7200) {
        return Err(io::Error::other("unexpected recording length"));
    }
    if let Some((expected, drawn, seen)) = run {
        if count != expected || received != seen || drawn < seen || drawn > count {
            return Err(io::Error::other("capture and frame log differ"));
        }
        writeln!(
            log,
            "drawn={drawn} producer_skipped={} not_received={}",
            count - drawn,
            drawn - received
        )?;
    } else {
        let path = dir.join("result.txt");
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() > 1024 * 1024 {
            return Err(io::Error::other("invalid motion log"));
        }
        let log = fs::read_to_string(path)?;
        let declared = log.lines().next().unwrap_or_default();
        if !declared
            .split_whitespace()
            .any(|s| s == format!("counted_s={}", count / fps))
            || !declared
                .split_whitespace()
                .any(|s| s == format!("fps={fps}"))
            || !log.lines().any(|line| line.starts_with("capture_ms="))
            || log.lines().filter(|l| l.starts_with("result=")).count() != 1
            || log.lines().last() != Some("result=Ok(())")
        {
            return Err(io::Error::other(
                "recording incomplete or log does not match",
            ));
        }
    }
    let max_error = read_video(guard, &path, fps, &slots)?;
    let missing = count - received;
    writeln!(
        log,
        "received={received} slots={count} decoded_missing={missing} loss_pct={:.5} pts_checked={} max_pts_error_us={max_error}",
        100. * missing as f64 / count as f64,
        count + fps
    )?;
    // Preserve both endpoint measurements even on a failed coverage check.
    let first = timing::check_sync(guard, &path, log, 1);
    let last = timing::check_sync(guard, &path, log, count / fps);
    let seconds = count / fps + 1;
    let audio_error = coverage::sound(guard, &path, seconds)?;
    writeln!(
        log,
        "motion_lanes=2 checked_pulses={seconds} pcm_samples={} max_audio_pts_error_us={audio_error}",
        seconds * 48000
    )?;
    first?;
    last?;
    if missing * 200 >= count {
        return Err(io::Error::other("loss >= 0.5%"));
    }
    Ok(())
}

fn recording_dir(dir: &Path) -> io::Result<std::path::PathBuf> {
    let dir = dir.canonicalize()?;
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    if !name.starts_with("motion-") && !name.starts_with(".tmp-motion-") {
        return Err(io::Error::other("expected a motion lab directory"));
    }
    for item in ["capture.webm", "frames.csv", "result.txt"] {
        let meta = fs::symlink_metadata(dir.join(item))?;
        if !meta.is_file()
            || meta.file_attributes() & 0x400 != 0
            || (item == "frames.csv" && meta.len() > 64 * 1024 * 1024)
            || (item == "result.txt" && meta.len() > 1024 * 1024)
        {
            return Err(io::Error::other("invalid audit input"));
        }
    }
    Ok(dir)
}

pub fn existing(dir: &Path) -> io::Result<()> {
    let dir = recording_dir(dir)?;
    if fs::read_to_string(dir.join("result.txt"))?.lines().last() != Some("result=Ok(())") {
        return Err(io::Error::other(
            "incomplete recording, use --inspect-prefix for failed runs",
        ));
    }
    let guard = Guard::start(None)?;
    let fps = video_rate(&guard, &dir.join("capture.webm"))?;
    println!("audit_fps={fps} preroll_s=1 audio=synthetic");
    check(&guard, &dir, &mut io::stdout(), fps, None)
}

pub(super) fn video_rate(guard: &Guard, path: &Path) -> io::Result<u32> {
    let probe = guard.output(
        Command::new("ffprobe")
            .creation_flags(0x08000000)
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "matroska",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height,avg_frame_rate",
                "-of",
                "default=nw=1",
            ])
            .arg(path),
    )?;
    let out = String::from_utf8_lossy(&probe.stdout);
    let field = |key: &str| out.lines().find_map(|line| line.strip_prefix(key));
    if !probe.status.success()
        || !matches!(field("codec_name="), Some("av1" | "vp8"))
        || field("width=") != Some("1920")
        || field("height=") != Some("1080")
    {
        return Err(io::Error::other("expected a 1920x1080 WebM"));
    }
    let fps = field("avg_frame_rate=")
        .and_then(|r| r.strip_suffix("/1"))
        .and_then(|n| n.parse().ok())
        .filter(|f| matches!(f, 5 | 16 | 24 | 30 | 60))
        .ok_or(io::Error::other("unexpected rate"))?;
    Ok(fps)
}

#[test]
fn gap_positions_are_not_interchangeable() {
    let header = "slot,source_us,ready_us,write_us,missed_before\n";
    let a = format!("{header}0,0,1,0,0\n2,200,201,0,1\n3,300,301,0,0\n");
    let b = format!("{header}0,0,1,0,0\n1,100,103,0,0\n3,300,301,0,1\n");
    assert_eq!(parse_slots(a.as_bytes(), 60).unwrap().ids, [0, 0, 2, 3]);
    assert_eq!(parse_slots(b.as_bytes(), 60).unwrap().ids, [0, 1, 1, 3]);
    for bad in [
        "0,0,1,0,1",
        "1,0,1,0,0",
        "0,0,1,0,0\n1,0,4,0,0",
        "0,1,1,1,0",
    ] {
        assert!(parse_slots(format!("{header}{bad}").as_bytes(), 60).is_err());
    }
}
