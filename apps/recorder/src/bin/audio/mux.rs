//! Check the final WebM streams, including PTS and complete decoded coverage.
//! Only known synthetic tones can provide a measured flash/audio offset.
use super::{FPS, Guard, N, RATE, SAMPLES, ffmpeg, io, pipe};

fn field(line: &str, key: &str) -> io::Result<i64> {
    line.split_once(key)
        .and_then(|(_, s)| s.split_ascii_whitespace().next())
        .and_then(|v| v.parse().ok())
        .ok_or(io::Error::other("missing media timestamp field"))
}
fn trace(log: &[u8], audio: bool) -> io::Result<Vec<(usize, i64)>> {
    let lines = String::from_utf8_lossy(log);
    let filter = if audio {
        "Parsed_ashowinfo_"
    } else {
        "Parsed_showinfo_"
    };
    let rate = if audio { RATE } else { FPS } as i64;
    let limit = if audio { SAMPLES } else { N as usize };
    let mut positions = Vec::new();
    let mut units = 0;
    let mut origin = None;
    for line in lines
        .lines()
        .filter(|l| l.contains(filter) && l.contains(" n:"))
    {
        let pts = field(line, " pts:")?;
        let start = *origin.get_or_insert(pts);
        let plan = (units as i64 * 1_000_000 + rate / 2) / rate;
        if start.unsigned_abs() > 80_000
            || pts.abs_diff(start + plan) > 1_000
            || field(line, " n:")? != positions.len() as i64
        {
            return Err(io::Error::other(format!(
                "invalid mux PTS audio={audio} units={units} pts={pts} start={start}"
            )));
        }
        let length = if audio {
            if field(line, " channels:")? != 2 || field(line, " rate:")? != rate {
                return Err(io::Error::other("unexpected encoded audio format"));
            }
            field(line, " nb_samples:")?
        } else {
            1
        };
        if !(1..=rate).contains(&length) || units + length as usize > limit {
            return Err(io::Error::other("invalid decoded packet length"));
        }
        positions.push((units, pts));
        units += length as usize;
    }
    if units != limit {
        return Err(io::Error::other("incomplete media timeline"));
    }
    Ok(positions)
}
pub(super) fn check_video(guard: &Guard, bytes: &[u8]) -> io::Result<[i64; 2]> {
    let out = pipe(
        guard,
        ffmpeg().args([
            "-nostats",
            "-loglevel",
            "info",
            "-copyts",
            "-f",
            "matroska",
            "-i",
            "pipe:0",
            "-an",
            "-vf",
            "crop=520:96:0:208,format=gray,settb=AVTB,showinfo=checksum=0",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "pipe:1",
        ]),
        bytes,
    )?;
    const LEN: usize = 520 * 96;
    if out.stdout.len() != N as usize * LEN {
        return Err(io::Error::other("decoded video length"));
    }
    let mut flashes = [0; 2];
    for (n, pts) in trace(&out.stderr, false)? {
        let frame = &out.stdout[n * LEN..][..LEN];
        let bit = |x: usize, y: usize| match frame[y * 520 + x] {
            0..=75 => Ok(false),
            200.. => Ok(true),
            _ => Err(io::Error::other("uncertain video marker")),
        };
        if bit(48, 12)? != n.is_multiple_of(FPS as usize) {
            return Err(io::Error::other("unexpected video flash"));
        }
        if n.is_multiple_of(FPS as usize) {
            flashes[n / FPS as usize] = pts;
        }
        for k in 0..24 {
            if bit(48 + 20 * k, 80)? != (n & (1 << k) != 0) {
                return Err(io::Error::other("video frame ID mismatch"));
            }
        }
    }
    Ok(flashes)
}

pub(super) fn verify_tones(decoded: &[u8], gain: [f32; 2]) -> io::Result<[[usize; 2]; 2]> {
    if decoded.len() != SAMPLES * 4 {
        return Err(io::Error::other("invalid stereo PCM length"));
    }
    let sample = |i: usize, ch: usize| {
        let p = i * 4 + 2 * ch;
        i16::from_le_bytes([decoded[p], decoded[p + 1]])
    };
    let mut offsets = [[0; 2]; 2];
    for (second, offset) in offsets.iter_mut().enumerate() {
        let t = second * RATE as usize;
        let mut at = None;
        for (ch, onset) in offset.iter_mut().enumerate() {
            let first = (t.saturating_sub(9600)..t + 9600)
                .find(|&i| sample(i, ch).unsigned_abs() > 1800)
                .ok_or(io::Error::other("missing test tone"))?;
            if at.is_some_and(|i| first.abs_diff(i) > 48) {
                return Err(io::Error::other("channel onset mismatch"));
            }
            at = Some(first);
            *onset = first;
            for (hz, expected) in [(440., gain[0]), (880., gain[1])] {
                // Take the phase-independent magnitude over exactly 50 ms.
                let (mut x, mut y) = (0., 0.);
                for i in 0..2400 {
                    let (sin, cos) =
                        (std::f64::consts::TAU * hz * i as f64 / RATE as f64).sin_cos();
                    let value = sample(first + i, ch) as f64;
                    x += value * sin;
                    y += value * cos;
                }
                let amplitude = x.hypot(y) / 1200.;
                let target = 12000. * expected as f64;
                if (amplitude - target).abs() > (target * 0.25).max(600.) {
                    return Err(io::Error::other(format!(
                        "tone level mismatch second={second} channel={ch} hz={hz}"
                    )));
                }
            }
        }
    }
    Ok(offsets)
}

fn onset(pts: &[(usize, i64)], sample: usize) -> io::Result<i64> {
    let &(base, time) = pts
        .iter()
        .rev()
        .find(|(n, _)| *n <= sample)
        .ok_or(io::Error::other("missing audio PTS"))?;
    Ok(time + ((sample - base) * 1_000_000 / RATE as usize) as i64)
}
pub(super) fn check_audio(
    guard: &Guard,
    bytes: &[u8],
    flashes: [i64; 2],
    gain: Option<[f32; 2]>,
) -> io::Result<&'static str> {
    // Trace decoded stream properties before FFmpeg converts samples to PCM16.
    let mut out = pipe(
        guard,
        ffmpeg().args([
            "-nostats",
            "-loglevel",
            "info",
            "-copyts",
            "-f",
            "matroska",
            "-i",
            "pipe:0",
            "-vn",
            "-af",
            "asettb=1/1000000,ashowinfo",
            "-f",
            "s16le",
            "pipe:1",
        ]),
        bytes,
    )?;
    if out.stdout.len() != SAMPLES * 4 {
        return Err(io::Error::other("decoded stereo PCM length"));
    }
    let pts = trace(&out.stderr, true)?;
    for (n, flash) in flashes.into_iter().enumerate() {
        if onset(&pts, n * RATE as usize)?.abs_diff(flash) > 80_000 {
            return Err(io::Error::other(
                "audio and video stream timestamps disagree",
            ));
        }
    }
    let signal = if let Some(gain) = gain {
        let offsets = verify_tones(&out.stdout, gain)?;
        let delta = |n: usize| -> io::Result<i64> {
            let l = onset(&pts, offsets[n][0])? - flashes[n];
            let r = onset(&pts, offsets[n][1])? - flashes[n];
            Ok(if l.unsigned_abs() > r.unsigned_abs() {
                l
            } else {
                r
            })
        };
        let first = delta(0)?;
        let last = delta(1)?;
        println!("synthetic_delta_us first={first} last={last}");
        if first.unsigned_abs() > 80_000 || last.unsigned_abs() > 80_000 {
            return Err(io::Error::other("synthetic A/V offset over 80 ms"));
        }
        "fixture_tones_ok"
    } else if out.stdout.iter().all(|b| *b == 0) {
        "all_zero"
    } else {
        "nonzero_unverified"
    };
    out.stdout.fill(0);
    Ok(signal)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_shifted_pts_and_incomplete_coverage() {
        let rows = "[Parsed_ashowinfo_0] n:0 pts:0 channels:2 rate:48000 nb_samples:48000\n[Parsed_ashowinfo_0] n:1 pts:1000000 channels:2 rate:48000 nb_samples:48000";
        let pts = trace(rows.as_bytes(), true).unwrap();
        assert_eq!(onset(&pts, 48_048).unwrap(), 1_001_000);
        for bad in [
            rows.replace("pts:1000000", "pts:1100000"),
            rows.replace("nb_samples:48000", "nb_samples:47999"),
            rows.replace("channels:2", "channels:1"),
            rows.replace("rate:48000", "rate:44100"),
        ] {
            assert!(trace(bad.as_bytes(), true).is_err());
        }
    }
}
