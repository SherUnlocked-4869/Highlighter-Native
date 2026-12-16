//! Silent, bounded seek into an indexed partial copy, never the failed original.
use super::{H, W, Window, chart, marker};
use crate::{Guard, audit, ffmpeg};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

fn local_copy(path: &Path) -> io::Result<(PathBuf, File)> {
    let root = std::env::current_dir()?.canonicalize()?;
    let canonical = path.canonicalize()?;
    let name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let parent = canonical.parent();
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file()
        || meta.file_attributes() & 0x400 != 0
        || !(parent == Some(root.as_path()) || parent == Some(root.join("dist").as_path()))
        || !name.starts_with("partial-")
        || !name.ends_with(".webm")
        || name.contains(':')
    {
        return Err(io::Error::other(
            "expected local partial-*.webm in cwd or dist",
        ));
    }
    // Allow FFmpeg to read but prevent writes and replacement during playback.
    let lock = File::options().read(true).share_mode(1).open(&canonical)?;
    Ok((canonical, lock))
}

fn show(mut pipe: impl Read, second: u32, fps: u32) -> io::Result<()> {
    let mut pixels = vec![0u32; W * H];
    let mut display = None;
    let mut previous = None;
    let mut first = None;
    let mut repeated = 0;
    let mut count = 0;
    let mut draws = 0;
    let mut start = None;
    while count < 3 * fps {
        // A u32 buffer has no padding. Drop the byte borrow before GDI reads it.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), W * H * 4) };
        if pipe.read(&mut bytes[..1])? == 0 {
            break;
        }
        pipe.read_exact(&mut bytes[1..])?;
        let slot = (second - 1) * fps + count;
        let id = marker(|x| pixels[(64 / 6) * W + x / 6] as u8)
            .filter(|&id| id <= slot && slot - id <= 2 * fps && previous.is_none_or(|p| id >= p))
            .ok_or_else(|| {
                io::Error::other(format!("unexpected playback marker at slot {slot}"))
            })?;
        first.get_or_insert(id);
        repeated += u32::from(previous == Some(id));
        previous = Some(id);
        // Verify every input frame but paint at most fifteen times a second.
        if count * 15 >= draws * fps {
            if display.is_none() {
                chart::register_class()?;
                display = Some(Window::open(None)?);
            }
            let window = display.as_ref().unwrap();
            let deadline = *start.get_or_insert_with(Instant::now)
                + Duration::from_secs_f64(count as f64 / fps as f64);
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            window.pump()?;
            window.paint(&pixels)?;
            draws += 1;
        }
        count += 1;
    }
    let first = first.ok_or(io::Error::other("no frames at requested time"))?;
    println!(
        "partial=true seek_s={second} fps={fps} decoded={count} first_id={first} last_id={} repeated={repeated} draws={draws} muted=true",
        previous.unwrap()
    );
    Ok(())
}

pub(crate) fn play(path: &Path, second: u32) -> io::Result<()> {
    if !(1..=7200).contains(&second) || platform_win::secondary().is_none() {
        return Err(io::Error::other(
            "requires a secondary and second in 1..=7200",
        ));
    }
    let (path, _lock) = local_copy(path)?;
    let guard = Guard::start(None)?;
    let fps = audit::video_rate(&guard, &path)?;
    let mut decoder = guard.spawn(
        ffmpeg()
            .args([
                "-threads",
                "4",
                "-filter_threads",
                "2",
                "-seek_timestamp",
                "1",
                "-ss",
                &second.to_string(),
                "-protocol_whitelist",
                "file",
                "-f",
                "matroska",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-vf",
                "scale=320:180:flags=neighbor,format=bgra",
                "-fps_mode",
                "passthrough",
                "-frames:v",
                &(3 * fps).to_string(),
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped()),
    )?;
    let result = show(decoder.stdout.take().unwrap(), second, fps);
    if result.is_err() {
        let _ = decoder.kill();
    }
    let status = decoder.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("partial decode failed"));
    }
    Ok(())
}
