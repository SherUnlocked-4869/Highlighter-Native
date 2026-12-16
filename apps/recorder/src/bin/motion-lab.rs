//! Stage A only. Independent 1080x1920 Win32 test chart, lossless rotation of
//! the raster to 1920x1080 before encoding. Never requests a monitor or audio endpoint.
#[path = "motion/audit.rs"]
mod audit;
#[path = "motion/chart.rs"]
mod chart;
#[path = "motion/guard.rs"]
mod guard;
use guard::Guard;
#[path = "../wgc.rs"]
mod wgc;
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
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
fn encoder(guard: &Guard, soft: bool) -> io::Result<(&'static str, Vec<&'static str>)> {
    let hard = vec![
        "-c:v",
        "av1_nvenc",
        "-preset",
        "p2",
        "-tune",
        "ll",
        "-bf",
        "0",
        "-b:v",
        "2200k",
        "-maxrate",
        "5M",
    ];
    if !soft
        && guard
            .spawn(
                ffmpeg()
                    .args([
                        "-f",
                        "lavfi",
                        "-i",
                        "color=c=black:s=1920x1080:r=60",
                        "-frames:v",
                        "4",
                    ])
                    .args(&hard)
                    .args(["-f", "null", "-"]),
            )?
            .wait()?
            .success()
    {
        return Ok(("av1_nvenc", hard));
    }
    Ok((
        "libvpx",
        vec![
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-threads",
            "4",
            "-lag-in-frames",
            "0",
            "-b:v",
            "2200k",
        ],
    ))
}

fn run(dir: &Path, log: &mut File, fps: u32, seconds: u32, soft: bool) -> io::Result<()> {
    let count = fps * seconds;
    let guard = Guard::start(Some(log.try_clone()?))?;
    let (codec, args) = encoder(&guard, soft)?;
    writeln!(
        log,
        "codec={codec} fps={fps} counted_s={seconds} preroll_s=1 audio=synthetic"
    )?;
    let _runtime = wgc::Runtime::start()?;
    let mut producer = chart::Producer::new(fps, count)?;
    let mut src = wgc::Source::start(
        producer.hwnd,
        false,
        (fps >= 60).then_some(Duration::from_millis(4)),
    )?;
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
                "-filter_threads",
                "2",
                "-vf",
                "transpose=clock,format=yuv420p",
            ])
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
    let result = (|| -> io::Result<()> {
        let (_, warm) = take(&mut src, 0, true, count)?;
        let mut previous = warm.to_vec();
        for _ in 0..fps {
            pipe.write_all(&previous)?;
        }
        let start = Instant::now() + Duration::from_millis(50);
        producer.begin(start)?;
        let mut origin = None;
        let mut slot = 0;
        while slot < count {
            let ((id, stamp), frame) = take(&mut src, slot, false, count)?;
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
        times.flush()?;
        writeln!(
            log,
            "capture_ms={} rejected={}",
            start.elapsed().as_millis(),
            src.rejected
        )?;
        Ok(())
    })();
    if result.is_err() {
        let _ = enc.kill();
    }
    drop(pipe);
    drop(src);
    let drawn = producer.finish();
    let status = enc.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("encoding failed"));
    }
    audit::check(&guard, dir, log, fps, Some((count, drawn?, received)))
}

fn take(
    src: &mut wgc::Source,
    slot: u32,
    warm: bool,
    count: u32,
) -> io::Result<((u32, i64), &[u8])> {
    let mut id = 0;
    let (out, stamp) = src.next_checked(|bytes, pitch, out| {
        let width = WIDTH as usize * 4;
        if pitch < width || bytes.len() != pitch * HEIGHT as usize {
            return false;
        }
        let Some(n) = marker(|x| bytes[(HEIGHT as usize - 1 - x) * pitch + 64 * 4]) else {
            return false;
        };
        if (warm && n != WARMUP) || (!warm && !(slot..count).contains(&n)) {
            return false;
        }
        id = n;
        for (dest, row) in out.chunks_exact_mut(width).zip(bytes.chunks_exact(pitch)) {
            dest.copy_from_slice(&row[..width]);
        }
        true
    })?;
    Ok(((id, stamp), out))
}

fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, dir] = args.as_slice()
        && flag == "--audit"
    {
        return audit::existing(Path::new(dir));
    }
    let (fps, seconds, soft) = match args.first().map(String::as_str) {
        Some("--short") => (60, 10, false),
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
                "--short | --rate FPS | --software | --30m | --2h | --audit DIR",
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
    let result = run(&dir, &mut log, fps, seconds, soft);
    writeln!(log, "result={result:?}")?;
    result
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
