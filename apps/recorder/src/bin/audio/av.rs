//! Bounded AV trial. Real device samples are pipe-only. The only on-disk
//! video in device mode contains verified pixels of the synthetic chart.
use super::{
    FPS, Role, Stream, capture,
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
#[path = "mux.rs"]
mod mux;

const N: u32 = 2 * FPS;
const BLOCK: usize = RATE as usize / FPS as usize;
const SAMPLES: usize = BLOCK * N as usize;
type Pair = (Track, Track);

fn devices(ready: mpsc::SyncSender<()>, stop: mpsc::Receiver<()>) -> io::Result<Pair> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = (|| {
        let mut a = Stream::open(Role::Loopback, true)?;
        let mut b = Stream::open(Role::Microphone, true)?;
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
        a.finish()?;
        b.finish()?;
        a.report();
        b.report();
        Ok((a.track.take().unwrap(), b.track.take().unwrap()))
    })();
    unsafe {
        CoUninitialize();
    }
    result
}

// A failed startup also disconnects the ready channel. Keep the worker's
// actual WASAPI failure and always join it before any early video return.
fn finish_audio(
    worker: Option<thread::JoinHandle<io::Result<Pair>>>,
    video: io::Result<()>,
) -> io::Result<Option<Pair>> {
    let tracks = worker
        .map(|w| {
            w.join()
                .map_err(|_| io::Error::other("audio worker panicked"))?
        })
        .transpose();
    match (tracks, video) {
        (Err(audio), Err(video)) => Err(io::Error::other(format!("{audio}, video: {video}"))),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(pair), Ok(())) => Ok(pair),
    }
}
fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.creation_flags(0x08000000)
        .args(["-nostdin", "-loglevel", "error", "-xerror", "-n"]);
    cmd
}
fn pipe(guard: &Guard, cmd: &mut Command, input: &[u8]) -> io::Result<std::process::Output> {
    let mut process = guard.spawn(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )?;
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
    Ok(output)
}

#[derive(Clone, Copy)]
enum Mode {
    Fixture,
    Volatile,
}
const TICKS: u64 = 10_000_000;
struct Timeline {
    first: u64,
    // Raw QPC ticks (100 ns), independent of nominal video slot boundaries.
    pauses: Vec<(u64, u64)>,
    flash: u64,
}
fn sample(t: u64, origin: u64) -> io::Result<usize> {
    let dt = t
        .checked_sub(origin)
        .ok_or(io::Error::other("audio began after video"))?;
    usize::try_from((dt as u128 * RATE as u128 + TICKS as u128 / 2) / TICKS as u128)
        .map_err(io::Error::other)
}
impl Timeline {
    fn fixture(&self) -> io::Result<Pair> {
        // Generate continuous capture in wall time. The second tone follows the
        // actual WGC flash timestamp, with no knowledge of the edit intervals.
        let second = sample(self.flash, self.first)?;
        let mut pair = Pair::default();
        for (track, hz) in [(&mut pair.0, 440.), (&mut pair.1, 880.)] {
            let mut pcm = vec![[0, 0]; 3 * RATE as usize];
            for start in [0, second] {
                for (i, s) in pcm
                    .get_mut(start..start + 2400)
                    .ok_or(io::Error::other("flash outside fixture"))?
                    .iter_mut()
                    .enumerate()
                {
                    let value = (12000.
                        * (i as f64 * std::f64::consts::TAU * hz / RATE as f64).sin())
                        as i16;
                    *s = [value, value];
                }
            }
            track.insert(self.first, pcm.len(), Some(&pcm))?;
        }
        Ok(pair)
    }
    fn render(&self, inputs: &Pair, gain: [f32; 2]) -> io::Result<Vec<u8>> {
        let mut pcm = Vec::new();
        let (a, b) = inputs;
        if a.max_clock_error.max(b.max_clock_error) > 800_000 {
            return Err(io::Error::other("audio device clock deviation over 80 ms"));
        }
        let origin = a.origin()?.min(b.origin()?);
        mix::mix(a, b, gain, |s| pcm.push(s))?;
        let mut output = Vec::with_capacity(SAMPLES * 4);
        let mut begin = sample(self.first, origin)?;
        let mut copy = |start: usize, end: usize| -> io::Result<()> {
            if start > end || !a.covers(origin, start..end)? || !b.covers(origin, start..end)? {
                return Err(io::Error::other("incomplete track coverage"));
            }
            for sample in &pcm[start..end] {
                for ch in sample {
                    output.extend_from_slice(&ch.to_le_bytes());
                }
            }
            Ok(())
        };
        let mut remaining = SAMPLES;
        for &(from, to) in &self.pauses {
            let end = sample(from, origin)?;
            if to <= from || end < begin || end - begin > remaining {
                return Err(io::Error::other("invalid pause interval"));
            }
            copy(begin, end)?;
            remaining -= end - begin;
            begin = sample(to, origin)?;
        }
        copy(begin, begin + remaining)?;
        pcm.fill([0, 0]);
        Ok(output)
    }
}
fn wait_for(t: u64) -> io::Result<()> {
    let ticks = t.saturating_sub(super::clock_now()?);
    if ticks > TICKS {
        return Err(io::Error::other("unexpected video clock"));
    }
    sleep(Duration::from_nanos(ticks * 100));
    Ok(())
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
        pauses: Vec::new(),
        flash: 0,
    };
    let result = (|| -> io::Result<()> {
        if worker.is_some() {
            wait.recv_timeout(Duration::from_secs(4))
                .map_err(io::Error::other)?;
            sleep(Duration::from_millis(50));
        }
        let mut paused = 0;
        let mut worst = 0;
        for n in 0..N {
            let slot = n as u64 * TICKS / FPS as u64;
            if n > 0 {
                wait_for(timeline.first + slot + paused)?;
                if n.is_multiple_of(2) && timeline.pauses.len() < 10 {
                    let begin = super::clock_now()?;
                    sleep(Duration::from_millis(30));
                    let end = super::clock_now()?;
                    timeline.pauses.push((begin, end));
                    paused += end - begin;
                }
            }
            if worker.as_ref().is_some_and(thread::JoinHandle::is_finished) {
                return Err(io::Error::other("device worker stopped during capture"));
            }
            let (pixels, stamp) = src.read(chart.capture(n)?)?;
            let stamp = u64::try_from(stamp).map_err(io::Error::other)?;
            if n == 0 {
                timeline.first = stamp;
            }
            if n == FPS {
                timeline.flash = stamp;
            }
            worst = worst.max(stamp.abs_diff(timeline.first + slot + paused));
            sink.write_all(pixels)?;
        }
        wait_for(timeline.first + 21_000_000 + paused)?;
        println!(
            "verified_video_frames={N} pauses={} pause_ms={} max_source_offset_us={}",
            timeline.pauses.len(),
            paused / 10_000,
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
    let status = video.wait();
    let samples = finish_audio(worker, result)?;
    if !status?.success() {
        return Err(io::Error::other("silent video encode failed"));
    }
    let tracks = if let Some(samples) = samples {
        samples
    } else {
        timeline.fixture()?
    };
    Ok((timeline, tracks))
}
// Verify each muxed stream in memory before publishing any fixture.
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
    let audio = guard.output(
        Command::new("ffprobe")
            .creation_flags(0x08000000)
            .args([
                "-v",
                "error",
                "-select_streams",
                "a",
                "-show_entries",
                "stream=index",
                "-of",
                "csv=p=0",
            ])
            .arg(&path),
    )?;
    if !audio.status.success() || !audio.stdout.is_empty() {
        return Err(io::Error::other(
            "silent source contains an audio stream or probe failed",
        ));
    }
    mux::check_video(&guard, &fs::read(&path)?)?;
    println!("mode=silent frames={N} flash_and_pts=ok");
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
        let flashes = mux::check_video(&guard, &muxed.stdout)?;
        let signal = mux::check_audio(&guard, &muxed.stdout, flashes, (!volatile).then_some(gain))?;
        if !volatile {
            fs::write(dir.join(format!("{label}.webm")), &muxed.stdout)?;
        }
        muxed.stdout.fill(0);
        println!(
            "mode={label} samples={SAMPLES} packet_coverage=ok mux_pts=ok signal={signal} device_sync=unverified saved={}",
            !volatile
        );
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_fault_preserves_worker_cause_when_ready_channel_disconnects() {
        use windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;
        let (ready, wait) = mpsc::sync_channel::<()>(1);
        let worker = thread::spawn(move || {
            let _ready = ready;
            Role::Microphone.check(
                "open",
                Err(windows::core::Error::from_hresult(
                    AUDCLNT_E_DEVICE_INVALIDATED,
                )),
            )
        });
        let startup = wait
            .recv_timeout(Duration::from_secs(1))
            .map_err(io::Error::other);
        assert!(startup.is_err());
        let error = finish_audio(Some(worker), startup).err().unwrap();
        let message = error.to_string();
        assert!(message.contains("microphone open device invalidated HRESULT=0x88890004"));
        assert!(message.contains("video:"));
    }
    #[test]
    fn device_fault_rejects_midstream_loss_even_when_video_finishes() {
        use windows::Win32::Media::Audio::AUDCLNT_E_RESOURCES_INVALIDATED;
        let worker = thread::spawn(|| {
            Role::Loopback.check(
                "GetBuffer",
                Err(windows::core::Error::from_hresult(
                    AUDCLNT_E_RESOURCES_INVALIDATED,
                )),
            )
        });
        let error = finish_audio(Some(worker), Ok(())).err().unwrap();
        assert_eq!(
            error.to_string(),
            "loopback GetBuffer resources invalidated HRESULT=0x88890026"
        );
    }
    #[test]
    fn remove_exact_qpc_interval_without_shifting_neighbor_samples() {
        // Place an impulse only during a 10 ms pause, deliberately between
        // video slots. Preserve the distinct samples immediately before/after.
        let mut pair = Pair::default();
        let first = 1_000_000;
        let mut timeline = Timeline {
            first,
            flash: first + TICKS + 100_000,
            pauses: vec![(first + 800_000, first + 900_000)],
        };
        let mut raw = vec![[0; 2]; SAMPLES + 480];
        raw[3839] = [1; 2];
        raw[3840..4320].fill([32767; 2]);
        raw[4320] = [2; 2];
        pair.0.insert(first, raw.len(), Some(&raw)).unwrap();
        pair.1.insert(first, raw.len(), Some(&raw)).unwrap();
        for gain in [[1., 0.], [0., 1.], [0.5, 0.5]] {
            let pcm = timeline.render(&pair, gain).unwrap();
            assert_eq!(pcm.len(), SAMPLES * 4);
            assert_eq!(&pcm[3839 * 4..3841 * 4], &[1, 0, 1, 0, 2, 0, 2, 0]);
            assert!(!pcm.contains(&255));
        }
        timeline.pauses[0].1 += 10_000;
        assert!(timeline.render(&pair, [0.5, 0.5]).is_err());
        timeline.pauses[0].1 -= 110_000;
        assert!(timeline.render(&pair, [0.5, 0.5]).is_err());
    }
    #[test]
    fn silent_packets_are_covered_but_missing_packets_are_not() {
        let first = 1_000_000;
        let mut t = Timeline {
            first,
            flash: first + TICKS,
            pauses: vec![],
        };
        let mut pair = Pair::default();
        pair.0.insert(first, SAMPLES + 480, None).unwrap();
        pair.1.insert(first, 480, None).unwrap();
        pair.1.insert(first + 200_000, SAMPLES - 480, None).unwrap();
        assert!(t.render(&pair, [0.5, 0.5]).is_err());
        // This gap may be discarded only if it really was inside a pause.
        t.pauses.push((first + 100_000, first + 200_000));
        assert_eq!(t.render(&pair, [0.5, 0.5]).unwrap(), vec![0; SAMPLES * 4]);
        pair.0.max_clock_error = 800_001;
        assert!(t.render(&pair, [0.5, 0.5]).is_err());
    }
    #[test]
    fn ten_pauses_and_an_independent_flash_follow_a_continuous_track() {
        let first = 500_000;
        // 7 pauses before the second flash, plus 9 ms of actual WGC jitter.
        let t = Timeline {
            first,
            flash: first + TICKS + 2_190_000,
            pauses: (1..=10u64)
                .map(|n| {
                    let start = first + n * 2 * TICKS / FPS as u64 + (n - 1) * 300_000;
                    (start, start + 300_000)
                })
                .collect(),
        };
        let tracks = t.fixture().unwrap();
        for gain in [[1., 0.], [0., 1.], [0.5, 0.5]] {
            let pcm = t.render(&tracks, gain).unwrap();
            let offsets = mux::verify_tones(&pcm, gain).unwrap();
            assert!(
                offsets[0].iter().all(|&n| n < 8)
                    && offsets[1].iter().all(|&n| n.abs_diff(48_432) < 8)
            );
            assert!(mux::verify_tones(&pcm, [0., 0.]).is_err());
        }
    }
}
