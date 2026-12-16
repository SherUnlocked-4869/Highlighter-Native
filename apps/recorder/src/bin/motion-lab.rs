//! Stage A only. Independent 1080x1920 Win32 test chart, lossless rotation of
//! the raster to 1920x1080 before encoding. Never requests a monitor or audio endpoint.
#[path = "motion/audit.rs"]
mod audit;
#[path = "motion/chart.rs"]
mod chart;
#[path = "motion/encoder.rs"]
mod encoder;
#[path = "motion/guard.rs"]
mod guard;
#[path = "motion/preview.rs"]
mod preview;
use guard::Guard;
#[path = "../wgc.rs"]
mod wgc;
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
const WIDTH: i32 = 1080;
const HEIGHT: i32 = 1920;
const WARMUP: u32 = 0xffffff;

fn code(id: u32) -> u32 {
    let v = id.to_le_bytes();
    id | (((v[0] ^ v[1] ^ v[2] ^ 0xa5) as u32) << 24)
}
fn marker(sample: impl Fn(usize) -> u8) -> Option<u32> {
    let mut word = 0;
    for bit in 0..32 {
        match sample(60 + 32 * bit) {
            200.. => word |= 1u32 << bit,
            ..=70 => {}
            _ => return None,
        }
    }
    let id = word & 0xffffff;
    (code(id) == word).then_some(id)
}
fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.creation_flags(0x08000000)
        .args(["-nostdin", "-n", "-loglevel", "error", "-xerror"]);
    cmd
}
fn run(
    dir: &Path,
    log: &mut File,
    fps: u32,
    seconds: u32,
    soft: bool,
    preview: bool,
    mut after_frame: impl FnMut(u32, windows_sys::Win32::Foundation::HWND) -> io::Result<()>,
) -> io::Result<()> {
    let count = fps * seconds;
    let guard = Guard::start(Some(log.try_clone()?))?;
    let selected = encoder::choose(&guard, fps, soft)?;
    let codec = selected.codec;
    let args = selected.options;
    writeln!(
        log,
        "codec={codec} fps={fps} counted_s={seconds} preroll_s=1 audio=synthetic encoder_route={}",
        selected.route
    )?;
    let _runtime = wgc::Runtime::start()?;
    let mut producer = chart::Producer::new(fps, count)?;
    let mut src = wgc::Source::start(
        producer.hwnd,
        false,
        (fps >= 60).then_some(Duration::from_millis(4)),
    )
    .map_err(|e| capture_error(e, producer.finish()))?;
    let mut live = preview
        .then(|| preview::Preview::start(producer.hwnd))
        .transpose()?;
    let path = dir.join("capture.webm");
    let mut times = io::BufWriter::new(File::create_new(dir.join("frames.csv"))?);
    writeln!(times, "slot,source_us,ready_us,write_us,missed_before")?;
    let mut enc = guard.spawn(
        ffmpeg()
            .args([
                "-f",
                "rawvideo",
                "-pixel_format",
                "bgra",
                "-video_size",
                "1080x1920",
                "-framerate",
                &fps.to_string(),
                "-i",
                "pipe:0",
                // lavfi can synthesize hours of samples while WGC delivers
                // only seconds. Pace this input independently, allowing one
                // second for the video preroll and a small scheduling margin.
                "-readrate",
                "1",
                "-readrate_initial_burst",
                "1.25",
                "-t",
                &(seconds + 1).to_string(),
                "-f",
                "lavfi",
                "-i",
                r"aevalsrc=0.2*sin(2*PI*880*t)*lt(mod(t\,1)\,0.016):s=48000",
            ])
            .args(encoder::FILTER)
            .args(["-c:v", codec])
            .args(args)
            .args([
                "-g",
                &fps.to_string(),
                "-c:a",
                "libopus",
                "-cluster_time_limit",
                "100",
                "-flush_packets",
                "1",
                "-shortest",
                "-t",
                &(seconds + 1).to_string(),
            ])
            .arg(&path)
            .stdin(Stdio::piped()),
    )?;
    let mut pipe = enc.stdin.take().unwrap();
    let mut received = 0;
    let mut last_valid = None;
    let mut slot = 0;
    let result = (|| -> io::Result<()> {
        let (_, warm) = take(&mut src, 0, true, count)?;
        let mut previous = warm.to_vec();
        for _ in 0..fps {
            pipe.write_all(&previous)?;
        }
        let start = Instant::now() + Duration::from_millis(50);
        producer.begin(start)?;
        let mut origin = None;
        while slot < count {
            let ((id, stamp), frame) = take(&mut src, slot, false, count)?;
            last_valid = Some(id);
            let ready = start.elapsed().as_micros();
            let write = Instant::now();
            let gap = id - slot;
            if gap > fps * 2 {
                return Err(io::Error::other("source stalled for over two seconds"));
            }
            for _ in 0..gap {
                pipe.write_all(&previous)?;
            }
            pipe.write_all(frame)?;
            previous.copy_from_slice(frame);
            let source = (stamp - *origin.get_or_insert(stamp)) / 10;
            writeln!(
                times,
                "{id},{source},{ready},{},{gap}",
                write.elapsed().as_micros()
            )?;
            received += 1;
            slot = id + 1;
            after_frame(id, producer.hwnd)?;
            if let Some(live) = live.as_mut() {
                live.submit(id, frame)?;
            }
            if slot / (fps * 10) > (id - gap) / (fps * 10) {
                guard.progress();
                times.flush()?;
                writeln!(
                    log,
                    "slots={slot} received={received} missing={}",
                    slot - received
                )?;
            }
        }
        std::thread::sleep(Duration::from_secs(seconds as u64).saturating_sub(start.elapsed()));
        writeln!(
            log,
            "capture_ms={} rejected={}",
            start.elapsed().as_millis(),
            src.rejected
        )?;
        Ok(())
    })();
    // EOF first gives FFmpeg a chance to finalize the WebM prefix. A capture
    // failure is still terminal, even when the encoder exits successfully.
    drop(pipe);
    let last_drawn = producer.last_drawn();
    let flush = times.flush();
    if let Err(error) = result.as_ref().and(flush.as_ref()) {
        let _ = writeln!(
            log,
            "capture_failed last_valid={last_valid:?} next_slot={slot} received={received} missing={} last_drawn={last_drawn:?} rejected_total={} cause={error}",
            slot - received,
            src.rejected
        );
    }
    drop(src);
    let drawn = producer.finish();
    let presented = live.map(|p| p.finish(slot, log)).transpose();
    if let Err(e) = &presented {
        let _ = writeln!(log, "preview_failed={e}");
    }
    let status = if result.is_err() || flush.is_err() || drawn.is_err() || presented.is_err() {
        let status = wait_bounded(&mut enc, Duration::from_secs(2));
        let _ = writeln!(
            log,
            "prefix last_valid={last_valid:?} last_drawn={last_drawn:?} csv_flush={flush:?} chart={drawn:?} encoder={status:?} encoder_success={}",
            status.as_ref().is_ok_and(ExitStatus::success)
        );
        status
    } else {
        enc.wait()
    };
    if let Err(e) = result.and(flush) {
        return Err(capture_error(e, drawn));
    }
    let drawn = drawn?;
    presented?;
    let status = status?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "encoding failed {status} last_valid={last_valid:?}"
        )));
    }
    audit::check(&guard, dir, log, fps, Some((count, drawn, received)))
}

fn capture_error(cause: io::Error, chart: io::Result<u32>) -> io::Error {
    match chart {
        Ok(_) => cause,
        Err(e) => io::Error::new(cause.kind(), format!("{cause}, chart exited: {e}")),
    }
}

fn wait_bounded(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                child.wait()?;
                other?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "encoder wait timed out",
                ));
            }
        }
    }
}

#[derive(Default, Debug)]
struct MarkerFailures {
    bad_layout: usize,
    unreadable: usize,
    unexpected_id: usize,
    last_unexpected: Option<u32>,
}
impl MarkerFailures {
    fn checked(&mut self, n: Option<u32>, slot: u32, warm: bool, count: u32) -> Option<u32> {
        let allowed = if warm {
            WARMUP..WARMUP + 1
        } else {
            slot..count
        };
        match n {
            Some(id) if allowed.contains(&id) => Some(id),
            Some(id) => {
                self.unexpected_id += 1;
                self.last_unexpected = Some(id);
                None
            }
            None => {
                self.unreadable += 1;
                None
            }
        }
    }
}

fn take(
    src: &mut wgc::Source,
    slot: u32,
    warm: bool,
    count: u32,
) -> io::Result<((u32, i64), &[u8])> {
    let mut id = 0;
    let mut failures = MarkerFailures::default();
    let (out, stamp) = src
        .next_checked(|bytes, pitch, out| {
            let width = WIDTH as usize * 4;
            if pitch < width || bytes.len() != pitch * HEIGHT as usize {
                failures.bad_layout += 1;
                return false;
            }
            let decoded = marker(|x| bytes[(HEIGHT as usize - 1 - x) * pitch + 64 * 4]);
            let Some(n) = failures.checked(decoded, slot, warm, count) else {
                return false;
            };
            id = n;
            for (dest, row) in out.chunks_exact_mut(width).zip(bytes.chunks_exact(pitch)) {
                dest.copy_from_slice(&row[..width]);
            }
            true
        })
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("{e} warm={warm} expected={slot} {failures:?}"),
            )
        })?;
    Ok(((id, stamp), out))
}

fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, path, second] = args.as_slice()
        && flag == "--replay-prefix"
    {
        return preview::play(Path::new(path), second.parse().map_err(io::Error::other)?);
    }
    if let [flag, dir, output] = args.as_slice()
        && flag == "--recover-prefix"
    {
        return audit::rescue::recover(Path::new(dir), Path::new(output));
    }
    if let [flag, dir] = args.as_slice() {
        match flag.as_str() {
            "--audit" => return audit::existing(Path::new(dir)),
            "--inspect-prefix" => return audit::interruption::inspect(Path::new(dir)),
            _ => {}
        }
    }
    let (fps, seconds, soft) = match args.first().map(String::as_str) {
        Some("--short" | "--preview") => (60, 10, false),
        Some("--30m") => (60, 1800, false),
        Some("--2h") => (60, 7200, false),
        Some("--software") => (60, 10, true),
        Some("--rate") => {
            let fps = args
                .get(1)
                .and_then(|v| v.parse().ok())
                .filter(|n| matches!(n, 5 | 16 | 24 | 30 | 60))
                .ok_or(io::Error::other("rate must be 5,16,24,30,60"))?;
            (fps, 10, false)
        }
        _ => {
            return Err(io::Error::other(
                "--short | --preview | --rate FPS | --software | --30m | --2h | --audit DIR | --inspect-prefix DIR | --recover-prefix DIR NEW.webm | --replay-prefix partial-NAME.webm SECOND",
            ));
        }
    };
    let root = if seconds > 10 {
        "motion"
    } else {
        ".tmp-motion"
    };
    let dir = std::path::PathBuf::from(format!("{root}-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut log = File::create_new(dir.join("result.txt"))?;
    let result = run(
        &dir,
        &mut log,
        fps,
        seconds,
        soft,
        args[0] == "--preview",
        |_, _| Ok(()),
    );
    writeln!(log, "result={result:?}")?;
    result
}
#[test]
fn stream_fault_marker_and_chart_exit() {
    let mut failures = MarkerFailures::default();
    assert_eq!(failures.checked(None, 0, true, 600), None);
    assert_eq!(failures.checked(Some(WARMUP), 0, true, 600), Some(WARMUP));
    assert_eq!(failures.checked(Some(153646), 153647, false, 432000), None);
    assert_eq!(
        failures.checked(Some(153652), 153647, false, 432000),
        Some(153652)
    );
    assert_eq!(failures.last_unexpected, Some(153646));
    assert_eq!((failures.unreadable, failures.unexpected_id), (1, 1));
    let error = capture_error(
        io::Error::new(io::ErrorKind::TimedOut, "notification_timeout"),
        Err(io::Error::other("chart display changed")),
    );
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(
        error
            .to_string()
            .contains("notification_timeout, chart exited: chart display changed")
    );
}

#[test]
fn stream_fault_encoder_eof_and_stall() {
    use std::io::Read;
    const FIXTURE: &str = "MOTION_PREFIX_CHILD";
    if std::env::var_os(FIXTURE).is_some() {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"prefix");
        return;
    }
    let guard = Guard::start(None).unwrap();
    let spawn = || {
        guard
            .spawn(
                Command::new(std::env::current_exe().unwrap())
                    .creation_flags(0x08000000)
                    .args(["--exact", "stream_fault_encoder_eof_and_stall"])
                    .env(FIXTURE, "1")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null()),
            )
            .unwrap()
    };
    let mut child = spawn();
    child.stdin.take().unwrap().write_all(b"prefix").unwrap();
    assert!(
        wait_bounded(&mut child, Duration::from_secs(2))
            .unwrap()
            .success()
    );
    let mut stalled = spawn();
    let _keep_open = stalled.stdin.take().unwrap();
    assert_eq!(
        wait_bounded(&mut stalled, Duration::from_millis(50))
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    assert!(!stalled.try_wait().unwrap().unwrap().success());
}

#[test]
fn detect_bad_marker() {
    for id in [0, 1, 150000, 432000, WARMUP] {
        let bits = code(id);
        let decode = |word: u32| {
            marker(|x| {
                if word & (1 << ((x - 60) / 32)) != 0 {
                    255
                } else {
                    0
                }
            })
        };
        assert_eq!(decode(bits), Some(id));
        assert_eq!(decode(bits ^ 0x100), None);
    }
}
