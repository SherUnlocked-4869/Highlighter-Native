//! Bounded AV trial. Real device samples are pipe-only. The only on-disk
//! video in device mode contains verified pixels of the synthetic chart.
use super::{
    FPS, Stream, capture,
    chart::Chart,
    guard::Guard,
    mix::{self, RATE, Track},
};
use std::{
    fs,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread::{self, sleep},
    time::{Duration, Instant},
};
use windows::Win32::System::Com::*;

const N: u32 = 2 * FPS;
const BLOCK: usize = RATE as usize / FPS as usize;
const SAMPLES: usize = BLOCK * N as usize;
type Pair = (Track, Track);

fn devices(ready: mpsc::SyncSender<()>, stop: mpsc::Receiver<()>) -> io::Result<Pair> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = (|| {
        let mut a = Stream::open(true, true)?;
        let mut b = Stream::open(false, true)?;
        let start = Instant::now();
        ready.send(()).map_err(io::Error::other)?;
        loop {
            a.drain()?;
            b.drain()?;
            if start.elapsed() > Duration::from_millis(2840) {
                return Err(io::Error::other("device capture timeout"));
            }
            match stop.recv_timeout(Duration::from_millis(6)) {
                Ok(()) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err(io::Error::other("recorder stopped")),
            }
        }
        a.report("loopback");
        b.report("microphone");
        Ok((a.track.take().unwrap(), b.track.take().unwrap()))
    })();
    unsafe {
        CoUninitialize();
    }
    result
}
fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.creation_flags(0x08000000)
        .args(["-nostdin", "-loglevel", "error", "-xerror", "-n"]);
    cmd
}
fn pipe(guard: &Guard, cmd: &mut Command, input: &[u8]) -> io::Result<Vec<u8>> {
    let mut process = guard.spawn(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()))?;
    let mut writer = process.stdin.take().unwrap();
    let output = thread::scope(|scope| -> io::Result<_> {
        let write = scope.spawn(move || writer.write_all(input));
        let output = process.wait_with_output()?;
        write
            .join()
            .map_err(|_| io::Error::other("input thread failed"))??;
        Ok(output)
    })?;
    if !output.status.success() {
        return Err(io::Error::other("media pipe failed"));
    }
    Ok(output.stdout)
}

#[derive(Clone, Copy)]
enum Mode {
    Fixture,
    Volatile,
}
struct Timeline {
    first: u64,
    pauses: [Duration; N as usize],
}
impl Timeline {
    fn index(&self, origin: u64, frame: usize) -> io::Result<usize> {
        let lead = self
            .first
            .checked_sub(origin)
            .ok_or(io::Error::other("audio began after video"))?;
        let ticks = lead as u128 + self.pauses[frame].as_nanos() / 100;
        Ok(
            usize::try_from((ticks * RATE as u128 + 5_000_000) / 10_000_000)
                .map_err(io::Error::other)?
                + frame * BLOCK,
        )
    }
    fn fixture(&self) -> io::Result<Pair> {
        let mut a = Track::default();
        let mut b = Track::default();
        for n in 0..N as usize {
            let offset = self.index(self.first, n)? as u64;
            for (track, hz) in [(&mut a, 440.), (&mut b, 880.)] {
                let block: Vec<_> = (0..BLOCK)
                    .map(|i| {
                        let t = (n * BLOCK + i) as f64 / RATE as f64;
                        let value = if t.fract() < 0.05 {
                            (12000. * (t * std::f64::consts::TAU * hz).sin()) as i16
                        } else {
                            0
                        };
                        [value, value]
                    })
                    .collect();
                track.insert(
                    self.first + offset * 10_000_000 / RATE as u64,
                    BLOCK,
                    Some(&block),
                )?;
            }
        }
        Ok((a, b))
    }
    fn render(&self, inputs: &Pair, gain: [f32; 2]) -> io::Result<Vec<u8>> {
        let mut pcm = Vec::new();
        let (a, b) = inputs;
        let origin = a.origin()?.min(b.origin()?);
        let stats = mix::mix(a, b, gain, |s| pcm.push(s))?;
        let mut output = Vec::with_capacity(SAMPLES * 4);
        for frame in 0..N as usize {
            let start = self.index(origin, frame)?;
            if start < (stats.offset.unsigned_abs() as usize)
                || start + BLOCK > a.end_from(origin)?.min(b.end_from(origin)?)
            {
                return Err(io::Error::other("incomplete track coverage"));
            }
            for sample in &pcm[start..start + BLOCK] {
                for ch in sample {
                    output.extend_from_slice(&ch.to_le_bytes());
                }
            }
        }
        pcm.fill([0, 0]);
        Ok(output)
    }
}
fn capture_video(path: &Path, guard: &Guard, mode: Mode) -> io::Result<(Timeline, Pair)> {
    let mut chart = Chart::new()?;
    let mut src = capture::Source::open(chart.hwnd, false)?;
    src.read(chart.capture(0xffffff)?)?;
    let mut video = guard.spawn(
        ffmpeg()
            .args([
                "-f",
                "rawvideo",
                "-pixel_format",
                "bgra",
                "-video_size",
                "640x360",
                "-framerate",
                "15",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "libvpx",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-lag-in-frames",
                "0",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(path)
            .stdin(Stdio::piped()),
    )?;
    let mut sink = video.stdin.take().unwrap();
    let (ready, wait) = mpsc::sync_channel(1);
    let (stop, done) = mpsc::sync_channel(1);
    let worker =
        matches!(mode, Mode::Volatile).then(|| thread::spawn(move || devices(ready, done)));
    let mut timeline = Timeline {
        first: 0,
        pauses: [Duration::ZERO; N as usize],
    };
    let result = (|| -> io::Result<()> {
        if worker.is_some() {
            wait.recv_timeout(Duration::from_secs(4))
                .map_err(io::Error::other)?;
            sleep(Duration::from_millis(50));
        }
        let mut pause = Duration::ZERO;
        let start = Instant::now();
        let mut times = 0;
        let mut worst = 0i64;
        for n in 0..N {
            if n > 0 && n.is_multiple_of(2) && times < 10 {
                let p = Instant::now();
                sleep(Duration::from_millis(30));
                pause += p.elapsed();
                times += 1;
            }
            let t = Duration::from_secs_f64(n as f64 / FPS as f64) + pause;
            sleep((start + t).saturating_duration_since(Instant::now()));
            let (pixels, stamp) = src.read(chart.capture(n)?)?;
            if n == 0 {
                timeline.first = u64::try_from(stamp).map_err(io::Error::other)?;
            }
            timeline.pauses[n as usize] = pause;
            worst = worst.max((stamp - timeline.first as i64 - (t.as_nanos() / 100) as i64).abs());
            sink.write_all(pixels)?;
        }
        sleep(
            (start + Duration::from_millis(2100) + pause).saturating_duration_since(Instant::now()),
        );
        println!(
            "verified_video_frames={N} pauses={times} pause_ms={} max_source_offset_us={}",
            pause.as_millis(),
            worst / 10
        );
        if worst > 800_000 {
            return Err(io::Error::other("video schedule outside 80 ms"));
        }
        Ok(())
    })();
    let _ = stop.try_send(());
    drop(sink);
    if result.is_err() {
        let _ = video.kill();
    }
    let status = video.wait()?;
    let samples = worker.map(|w| {
        w.join()
            .map_err(|_| io::Error::other("audio worker failed"))?
    });
    result?;
    if !status.success() {
        return Err(io::Error::other("silent video encode failed"));
    }
    let tracks = if let Some(samples) = samples {
        samples?
    } else {
        timeline.fixture()?
    };
    Ok((timeline, tracks))
}
fn verify_tones(decoded: &[u8], gain: [f32; 2]) -> io::Result<()> {
    for second in 0..2 {
        for (freq, expected) in [(440., gain[0]), (880., gain[1])] {
            let projection = (0..2400)
                .map(|i| {
                    let index = (second * RATE as usize + i) * 4;
                    let sample = i16::from_le_bytes([decoded[index], decoded[index + 1]]);
                    sample as f64 * (std::f64::consts::TAU * freq * i as f64 / RATE as f64).sin()
                })
                .sum::<f64>()
                / 1200.;
            if (expected > 0. && projection < 3000.) || (expected == 0. && projection.abs() > 600.)
            {
                return Err(io::Error::other(format!(
                    "tone mismatch second={second} hz={freq}"
                )));
            }
        }
    }
    Ok(())
}
pub fn run(volatile: bool) -> io::Result<()> {
    let _runtime = capture::Runtime::start()?;
    let mode = if volatile {
        Mode::Volatile
    } else {
        Mode::Fixture
    };
    let dir = std::path::PathBuf::from(format!(".tmp-av-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("silent.webm");
    let guard = Guard::start(None)?;
    let (timeline, tracks) = capture_video(&path, &guard, mode)?;
    let probe = guard.output(ffmpeg().arg("-i").arg(&path).args([
        "-an",
        "-vf",
        "crop=4:4:48:220,format=gray",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "pipe:1",
    ]))?;
    if !probe.status.success()
        || probe.stdout.len() != N as usize * 16
        || probe
            .stdout
            .as_chunks::<16>()
            .0
            .iter()
            .enumerate()
            .any(|(n, p)| (p[0] > 200) != n.is_multiple_of(FPS as usize))
    {
        return Err(io::Error::other("silent video markers failed"));
    }
    println!("mode=silent frames={N} verified=true");
    for (label, gain) in [
        ("system", [1., 0.]),
        ("microphone", [0., 1.]),
        ("mix", [0.5, 0.5]),
    ] {
        let mut pcm = timeline.render(&tracks, gain)?;
        let mut muxed = pipe(
            &guard,
            ffmpeg().arg("-i").arg(&path).args([
                "-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:0", "-map", "0:v", "-map",
                "1:a", "-c:v", "copy", "-c:a", "libopus", "-f", "webm", "pipe:1",
            ]),
            &pcm,
        )?;
        pcm.fill(0);
        let mut decoded = pipe(
            &guard,
            ffmpeg().args([
                "-i", "pipe:0", "-vn", "-ac", "2", "-ar", "48000", "-f", "s16le", "pipe:1",
            ]),
            &muxed,
        )?;
        if decoded.len() != 4 * SAMPLES {
            return Err(io::Error::other(format!(
                "decoded audio length {}",
                decoded.len()
            )));
        }
        if matches!(mode, Mode::Fixture) {
            verify_tones(&decoded, gain)?;
            fs::write(dir.join(format!("{label}.webm")), &muxed)?;
        }
        muxed.fill(0);
        decoded.fill(0);
        println!(
            "mode={label} samples={SAMPLES} verified=true saved={}",
            !volatile
        );
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omit_all_pause_samples_from_both_tracks() {
        let mut t = Timeline {
            first: 1_000_000,
            pauses: [Duration::ZERO; N as usize],
        };
        for n in 0..N as usize {
            t.pauses[n] = Duration::from_millis(30 * (n as u64 / 2).min(10));
        }
        assert_eq!(
            t.index(t.first, N as usize - 1).unwrap() + BLOCK,
            SAMPLES + 14400
        );
        assert!(t.index(t.first + 1, 0).is_err());
        let tracks = t.fixture().unwrap();
        for gain in [[1., 0.], [0., 1.], [0.5, 0.5]] {
            let pcm = t.render(&tracks, gain).unwrap();
            assert_eq!(pcm.len(), SAMPLES * 4);
            verify_tones(&pcm, gain).unwrap();
            assert!(verify_tones(&pcm, [0., 0.]).is_err());
        }
        t.pauses[N as usize - 1] += Duration::from_millis(10);
        assert!(t.render(&tracks, [0.5, 0.5]).is_err());
    }
}
