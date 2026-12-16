// Stage A. Monitor capture is opt-in and only the verified chart can leave memory.
mod capture;
mod chart;
mod disk_fault;
use chart::{Chart, FPS, HEIGHT, WIDTH};
mod playback;
mod recovery;
use std::{
    fs,
    io::{self, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.creation_flags(0x08000000)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
    c
}
fn verify(path: &str) -> io::Result<()> {
    let status = Command::new("ffprobe")
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height,start_time:format=duration",
            "-of",
            "compact",
            path,
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::other("probe failed"));
    }
    if !ffmpeg()
        .args([
            "-xerror", "-i", path, "-map", "0:v", "-map", "0:a", "-f", "null", "-",
        ])
        .status()?
        .success()
    {
        return Err(io::Error::other("decode failed"));
    }
    Ok(())
}
fn scheduled(frame: u32) -> Duration {
    Duration::from_secs_f64(frame as f64 / FPS as f64)
}
fn encoder(seconds: u32) -> Command {
    sized_encoder(seconds, (WIDTH, HEIGHT))
}
fn sized_encoder(seconds: u32, (w, h): (i32, i32)) -> Command {
    let mut cmd = ffmpeg();
    cmd.args([
        "-f",
        "rawvideo",
        "-pixel_format",
        "bgra",
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        "15",
        "-i",
        "pipe:0",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.2*sin(2*PI*880*t)*lt(mod(t\\,1)\\,0.067):s=48000",
        "-c:v",
        "libvpx",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-threads",
        "2",
        "-lag-in-frames",
        "0",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "15",
        "-c:a",
        "libopus",
        // Limit the span of one unflushed cluster. Encoder and pipe queues
        // can still lose frames, so measure the decoded prefix after repair.
        "-cluster_time_limit",
        "50",
        "-flush_packets",
        "1",
        "-shortest",
        "-t",
        &seconds.to_string(),
    ])
    .stdin(Stdio::piped());
    cmd
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Print,
    Window,
    Region,
    Display,
}
fn run(seconds: u32, interrupt: bool, mode: Mode) -> io::Result<()> {
    let monitor = (mode != Mode::Print).then_some(mode != Mode::Window);
    let _runtime = monitor.map(|_| capture::Runtime::start()).transpose()?;
    let mut chart = Chart::sized(mode == Mode::Display)?;
    let mut source = monitor
        .map(|m| capture::Source::open(chart.hwnd, m))
        .transpose()?;
    let mut stamps = Vec::new();
    if let Some(s) = &mut source {
        s.read(chart.capture(0xffffff)?)?;
    }
    let root = format!(".tmp-record-{}", std::process::id());
    fs::create_dir(&root)?;
    let path = format!("{root}/capture.webm");
    let mut journal = recovery::Journal::create(&root)?;
    println!("recording={path}");
    let mut enc = sized_encoder(seconds, chart.size).arg(&path).spawn()?;
    let mut pipe = enc.stdin.take().unwrap();
    let start = Instant::now();
    let mut paused = Duration::ZERO;
    let mut late = 0;
    let mut pauses = 0;
    let mut submitted = 0;
    let result = (|| -> io::Result<()> {
        for n in 0..seconds * FPS {
            if n > 0 && n.is_multiple_of(seconds * FPS / 11) && pauses < 10 {
                let p = Instant::now();
                sleep(Duration::from_millis(100));
                paused += p.elapsed();
                pauses += 1;
            }
            let deadline = start + paused + scheduled(n);
            sleep(deadline.saturating_duration_since(Instant::now()));
            let frame = chart.capture(n)?;
            let frame = if let Some(s) = &mut source {
                let (verified, stamp) = s.read(frame)?;
                stamps.push((n, stamp, paused.as_micros(), deadline.elapsed().as_micros()));
                verified
            } else {
                frame
            };
            if deadline.elapsed() > scheduled(1) {
                late += 1;
            }
            pipe.write_all(frame)?;
            submitted = n + 1;
            if submitted.is_multiple_of(FPS) {
                journal.checkpoint(&path, submitted)?;
            }
        }
        Ok(())
    })();
    if interrupt || result.is_err() {
        let _ = enc.kill();
    }
    drop(pipe);
    if let Some(s) = source.take() {
        println!("wgc_rejected={}", s.rejected);
        drop(s);
    }
    drop(chart);
    let stop = Instant::now();
    let status = loop {
        if let Some(status) = enc.try_wait()? {
            break status;
        }
        if stop.elapsed() > Duration::from_secs(10) {
            let _ = enc.kill();
            enc.wait()?;
            journal.checkpoint(&path, submitted)?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "encoder shutdown timed out",
            ));
        }
        sleep(Duration::from_millis(5));
    };
    journal.checkpoint(&path, submitted)?;
    result?;
    if let Some(&(_, origin, _, _)) = stamps.first() {
        let mut file = fs::File::create_new(format!("{root}/timing.csv"))?;
        writeln!(file, "frame,source_us,pause_us,ready_late_us")?;
        for (n, t, p, late) in stamps {
            writeln!(file, "{n},{},{p},{late}", (t - origin) / 10)?;
        }
    }
    println!(
        "path={path} frames={} late={late} pauses={pauses} wall_ms={} pause_ms={}",
        seconds * FPS,
        start.elapsed().as_millis(),
        paused.as_millis()
    );
    if interrupt {
        let recovered = recovery::restore(&path, Some(submitted))?;
        let missing = submitted
            .checked_sub(recovered)
            .ok_or(io::Error::other("unexpected extra frames"))?;
        println!(
            "submitted={submitted} verified_ids={recovered} missing={missing} video_tail_ms={:.3}",
            scheduled(missing).as_secs_f64() * 1000.
        );
        Ok(())
    } else if status.success() {
        verify(&path)?;
        playback::sequence(&path, seconds * FPS)
    } else {
        Err(io::Error::other("encode failed"))
    }
}
fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    match std::env::args().nth(1).as_deref() {
        Some("--replay") => playback::replay(),
        Some("--sync") => playback::sync(),
        Some("--disk-fault") => disk_fault::run(),
        Some("--recover") => {
            let recovered = recovery::restore(&playback::source()?, None)?;
            println!("verified_ids={recovered}");
            Ok(())
        }
        Some("--short") => run(4, false, Mode::Print),
        Some("--interrupt") => run(7, true, Mode::Print),
        Some("--wgc-interrupt") => run(7, true, Mode::Window),
        Some("--ten-minutes") => run(600, false, Mode::Print),
        Some("--wgc-window") => run(4, false, Mode::Window),
        Some("--wgc-region") => run(4, false, Mode::Region),
        Some("--wgc-display") => run(4, false, Mode::Display),
        Some("--wgc-ten-minutes") => run(600, false, Mode::Window),
        _ => Err(io::Error::other(
            "--short | --interrupt | --ten-minutes | --wgc-window | --wgc-region | --wgc-display | --wgc-ten-minutes | --wgc-interrupt | --recover FILE | --disk-fault [BYTES]",
        )),
    }
}
#[test]
fn timeline() {
    assert_eq!(scheduled(9000), Duration::from_secs(600));
    assert!(scheduled(1) < scheduled(2))
}
