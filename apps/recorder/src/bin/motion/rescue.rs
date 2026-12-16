//! Recover an indexed copy from a terminal failure, outside its evidence
//! directory. Never make the partial recording eligible for a passing audit.
use super::{Guard, Slots, WARMUP, coverage, ffmpeg, interruption, marker, timing};
use std::{
    io::{self, BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

#[path = "../../remux.rs"]
mod remux;

fn repair_guard(limit: Duration) -> io::Result<Guard> {
    Guard::watch(None, limit, true)
}

// Report real throughput, not elapsed time. A blocked read or pipe write
// still trips the idle watchdog, regardless of the original clip length.
struct Progress<'a, R> {
    guard: &'a Guard,
    input: R,
    bytes: usize,
}
impl<R: Read> Read for Progress<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.guard.check()?;
        let n = self.input.read(out)?;
        self.bytes += n;
        if self.bytes >= 4 * 1024 * 1024 {
            self.guard.progress();
            self.bytes = 0;
        }
        Ok(n)
    }
}

fn field<'a>(line: &'a str, name: &str) -> io::Result<&'a str> {
    line.split('|')
        .find_map(|s| s.strip_prefix(name))
        .ok_or(io::Error::other("missing packet field"))
}

// Every video packet covers one slot (including fillers). The fixture's
// Opus encoder emits 20 ms packets with a small initial codec delay.
fn timeline(input: impl BufRead, fps: u32, limit: u32) -> io::Result<u32> {
    let mut origin = [None; 2];
    let mut count = [0u32; 2];
    let mut streams = [false; 2];
    let mut worst = [0u64; 2];
    let rates = [fps, 50];
    for line in input.lines() {
        let line = line?;
        if line.starts_with("packet|") {
            let i = match field(&line, "stream_index=")? {
                "0" => 0,
                "1" => 1,
                _ => return Err(io::Error::other("extra track")),
            };
            let pts = field(&line, "pts=")?
                .parse::<i64>()
                .map_err(io::Error::other)?;
            let start = *origin[i].get_or_insert(pts);
            let elapsed = (count[i] * 1000 + rates[i] / 2) / rates[i];
            if start.unsigned_abs() > 20 || count[i] > 7201 * rates[i] {
                return Err(io::Error::other("unexpected recovered timeline"));
            }
            let error = pts.abs_diff(start + i64::from(elapsed));
            if error > 1 {
                return Err(io::Error::other(format!(
                    "track {i} packet {} PTS {pts} discontinuity",
                    count[i]
                )));
            }
            worst[i] = worst[i].max(error);
            count[i] += 1;
        } else if line.starts_with("stream|") {
            if field(&line, "time_base=")? != "1/1000" {
                return Err(io::Error::other("unexpected time base"));
            }
            match (field(&line, "index=")?, field(&line, "codec_name=")?) {
                ("0", "av1" | "vp8")
                    if field(&line, "width=")? == "1920" && field(&line, "height=")? == "1080" =>
                {
                    streams[0] = true
                }
                ("1", "opus") => streams[1] = true,
                _ => return Err(io::Error::other("invalid recovered streams")),
            }
        }
    }
    let [video, audio] = count;
    if streams != [true, true] || video <= fps || video > limit || audio == 0 {
        return Err(io::Error::other(
            "missing tracks, insufficient video or unlogged frames",
        ));
    }
    let video_ms = (video * 1000 + fps / 2) / fps;
    let audio_ms = audio * 20;
    println!(
        "recovered_video_packets={video} audio_packets={audio} video_ms={video_ms} audio_packet_span_ms={audio_ms} origin_ms={origin:?} max_relative_pts_error_ms={worst:?}"
    );
    if video_ms.abs_diff(audio_ms) > 80 {
        return Err(io::Error::other("recovered track lengths diverge"));
    }
    Ok(video)
}

fn probe(guard: &Guard, path: &Path, fps: u32, limit: u32) -> io::Result<u32> {
    let mut child = guard.spawn(
        Command::new("ffprobe")
            .creation_flags(0x08000000)
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "matroska",
                "-show_entries",
                "packet=stream_index,pts:stream=index,codec_name,width,height,time_base",
                "-of",
                "compact=p=1",
                "-i",
            ])
            .arg(path)
            .stdout(Stdio::piped()),
    )?;
    let data = Progress {
        guard,
        input: child.stdout.take().unwrap(),
        bytes: 0,
    };
    let parsed = timeline(BufReader::new(data), fps, limit);
    if parsed.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let n = parsed?;
    if !status.success() {
        return Err(io::Error::other("cannot probe remuxed tracks"));
    }
    Ok(n)
}

// Seek to the final two to three seconds. Validate both marker rows, two
// motion lanes and every flash, including the exact positions of fillers.
fn tail(guard: &Guard, path: &Path, fps: u32, slots: &Slots, total: u32) -> io::Result<()> {
    let start = (total / fps).saturating_sub(2);
    let result = guard.output(
        ffmpeg()
            .args([
                "-threads",
                "4",
                "-filter_threads",
                "2",
                "-ss",
                &start.to_string(),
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
                "-frames:v",
                &(fps * 3 + 1).to_string(),
                "-f",
                "rawvideo",
                "pipe:1",
            ]),
    )?;
    let (frames, extra) = result.stdout.as_chunks::<{ coverage::WIDTH * 8 }>();
    let n = frames.len() as u32;
    if !result.status.success()
        || !extra.is_empty()
        || n > total
        || n.abs_diff(total - start * fps) > 1
    {
        return Err(io::Error::other("incomplete recovered tail"));
    }
    for (idx, frame) in (total - n..total).zip(frames) {
        let id = if idx < fps {
            WARMUP
        } else {
            slots.ids[(idx - fps) as usize]
        };
        coverage::image(frame, id, fps)?;
        for y in [0, coverage::WIDTH] {
            if marker(|x| frame[y + x]) != Some(id) {
                return Err(io::Error::other(format!(
                    "tail marker mismatch at frame {idx}"
                )));
            }
        }
    }
    let last = (total - fps - 1) as usize;
    println!(
        "tail_checked={n} last_slot={last} last_marker={} logged_slots_without_packet={}",
        slots.ids[last],
        slots.ids.len() - last - 1
    );
    Ok(())
}

pub fn recover(dir: &Path, output: &Path) -> io::Result<()> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let source_dir = dir.canonicalize()?;
    if output.extension().is_none_or(|ext| ext != "webm")
        || output.try_exists()?
        || parent.canonicalize()?.starts_with(&source_dir)
        || std::env::current_dir()?
            .canonicalize()?
            .starts_with(&source_dir)
    {
        return Err(io::Error::other(
            "expected new .webm outside failed source directory",
        ));
    }
    let mut input = interruption::open_failed(&source_dir)?;
    let guard = repair_guard(Duration::from_secs(90))?;
    let candidate = remux::Candidate::new(Path::new("."))?;
    let path = &candidate.0;
    let mut copy = ffmpeg();
    copy.arg("-copyts");
    let verified = remux::copy_verified(
        Progress {
            guard: &guard,
            input: &mut input.source,
            bytes: 0,
        },
        input.prefix,
        path.to_str().unwrap(),
        copy,
        |cmd| guard.spawn(cmd),
    )?;
    print!("{}", verified.hashes);
    let fps = input.fps;
    let n = probe(&guard, path, fps, input.slots.ids.len() as u32 + fps)?;
    tail(&guard, path, fps, &input.slots, n)?;
    // Check the first and last complete pulse, not the missing planned end.
    let last_pulse = (n - 1) / fps;
    timing::check_sync(&guard, path, &mut io::stdout(), 1)?;
    if last_pulse > 1 {
        timing::check_sync(&guard, path, &mut io::stdout(), last_pulse)?;
    }
    let bytes = path.metadata()?.len();
    guard.check()?;
    verified.publish(output)?;
    println!("published_partial_bytes={bytes} original_result=failed full_decode=false");
    Ok(())
}

#[cfg(test)]
#[path = "repair_safety.rs"]
mod tests;
