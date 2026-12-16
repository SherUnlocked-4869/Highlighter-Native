//! Decide once, before opening the chart. Never switch codecs mid-file.
use super::{Guard, ffmpeg, wait_bounded};
use std::{io, process::Stdio, time::Duration};

pub(super) const FILTER: [&str; 4] = [
    "-filter_threads",
    "2",
    "-vf",
    "transpose=clock,format=yuv420p",
];
const HARD: &[&str] = &[
    "-preset", "p2", "-tune", "ll", "-bf", "0", "-b:v", "2200k", "-maxrate", "5M",
];
const SOFT: &[&str] = &[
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
];
pub(super) struct Selection {
    pub codec: &'static str,
    pub options: &'static [&'static str],
    pub route: String,
}

fn probe(guard: &Guard, fps: u32, codec: &str, options: &[&str]) -> io::Result<Option<String>> {
    // Match the capture raster, rotation, rate, pixel format and WebM muxer.
    // A launch or job assignment error is not an unavailable encoder.
    let mut child = guard.spawn(
        ffmpeg()
            .args([
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black:s=1080x1920:r={fps},format=bgra"),
                "-frames:v",
                "4",
            ])
            .args(FILTER)
            .args(["-c:v", codec])
            .args(options)
            .args(["-g", &fps.to_string(), "-f", "webm", "pipe:1"])
            .stdout(Stdio::null()),
    )?;
    match wait_bounded(&mut child, Duration::from_secs(5)) {
        Ok(status) if status.success() => Ok(None),
        Ok(status) => Ok(Some(format!(
            "{codec}_exit_{}",
            status.code().unwrap_or(-1)
        ))),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(Some(format!("{codec}_timeout"))),
        Err(e) => Err(e),
    }
}

fn select(
    guard: &Guard,
    fps: u32,
    hardware: Option<&'static str>,
    software: &'static str,
) -> io::Result<Selection> {
    let route = if let Some(codec) = hardware {
        match probe(guard, fps, codec, HARD)? {
            None => {
                return Ok(Selection {
                    codec,
                    options: HARD,
                    route: "hardware".into(),
                });
            }
            Some(reason) => format!("fallback_after_{reason}"),
        }
    } else {
        "requested_software".into()
    };
    if let Some(reason) = probe(guard, fps, software, SOFT)? {
        return Err(io::Error::other(format!(
            "no encoder available: {route}, {reason}"
        )));
    }
    Ok(Selection {
        codec: software,
        options: SOFT,
        route,
    })
}

pub(super) fn choose(guard: &Guard, fps: u32, soft: bool) -> io::Result<Selection> {
    select(guard, fps, (!soft).then_some("av1_nvenc"), "libvpx")
}

#[test]
#[ignore = "requires FFmpeg with libvpx on PATH"]
fn unavailable_encoder_fallback() {
    let guard = Guard::start(None).unwrap();
    let chosen = select(&guard, 60, Some("missing_test_encoder"), "libvpx").unwrap();
    assert_eq!(chosen.codec, "libvpx");
    assert!(
        chosen
            .route
            .starts_with("fallback_after_missing_test_encoder_exit_")
    );
    println!("route={} selected={}", chosen.route, chosen.codec);
    let error = select(&guard, 60, None, "missing_test_software")
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("requested_software, missing_test_software_exit_")
    );
    println!("expected_error={error}");
}
