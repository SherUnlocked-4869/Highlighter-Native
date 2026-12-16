//! Verify the entire fixture without storing uncompressed media. A correct
//! marker alone cannot detect frozen content or missing audio between seeks.
use super::{Guard, Path, WARMUP, ffmpeg, io, timing};
use std::{
    io::{BufRead, BufReader, Read},
    process::Stdio,
};

pub(super) const WIDTH: usize = 1920;
pub(super) const FILTER: &str = "extractplanes=y,split=4[b][p][m][n];[b]crop=1920:2:0:64[b1];[p]crop=1920:2:0:144[p1];[m]crop=1920:2:0:508[m1];[n]crop=1920:2:0:784[n1];[b1][p1][m1][n1]vstack=inputs=4,settb=AVTB,showinfo=checksum=0";

pub(super) fn image(data: &[u8], id: u32, fps: u32) -> io::Result<()> {
    let n = if id == WARMUP { 0 } else { id };
    // The sentinel is not a counted frame even at 5 Hz (0xffffff % 5 == 0).
    let flash = id != WARMUP && id.is_multiple_of(fps);
    for line in [2, 3] {
        let level = data[line * WIDTH + 60];
        if (flash && level < 200) || (!flash && level > 70) {
            return Err(io::Error::other(format!("flash mismatch at id {id}")));
        }
    }
    // The clockwise rotation maps portrait Y to landscape 1919-X.
    // Sample two bright lanes with different periods. Avoid glyphs and edges.
    for (line, lane) in [(4, 6u32), (6, 12u32)] {
        let y = ((n * (6 + lane % 5) + lane * 101) % 2160) as i32 - 240;
        for x in (16..1800).step_by(16) {
            let dy = 1919 - x as i32 - y;
            let luma = data[line * WIDTH + x];
            if ((12..228).contains(&dy) && luma < 100) || (!(-12..252).contains(&dy) && luma > 80) {
                return Err(io::Error::other(format!(
                    "motion mismatch at id {id}, lane {lane}, x {x}, luma {luma}"
                )));
            }
        }
    }
    Ok(())
}

const HZ: u64 = 48000;
fn audio_trace(lines: impl BufRead, expected: u64) -> io::Result<u64> {
    let mut n = 0;
    let mut samples = 0;
    let mut max = 0;
    for line in lines.lines() {
        let line = line?;
        if !timing::info(&line, true) {
            continue;
        }
        let pts = timing::field(&line, " pts:")?;
        let count = timing::field(&line, " nb_samples:")?;
        let delta = pts.abs_diff((samples * 1_000_000 / HZ) as i64);
        if timing::field(&line, " n:")? != n
            || !(1..=48000).contains(&count)
            || delta > 1000
            || timing::field(&line, " rate:")? != HZ as i64
        {
            return Err(io::Error::other(format!(
                "audio discontinuity at packet {n}, PTS {pts}"
            )));
        }
        n += 1;
        samples += count as u64;
        max = max.max(delta);
        if samples > expected {
            return Err(io::Error::other("extra audio samples"));
        }
    }
    if samples != expected {
        return Err(io::Error::other(format!(
            "audio coverage {samples}/{expected}"
        )));
    }
    Ok(max)
}
fn check_second(data: &[u8], s: u32) -> io::Result<()> {
    let mut count = 0;
    for (index, b) in data.as_chunks::<2>().0.iter().enumerate() {
        if i16::from_le_bytes(*b).unsigned_abs() > 1800 {
            if index >= 960 {
                return Err(io::Error::other(format!("unexpected signal at second {s}")));
            }
            count += 1;
        }
    }
    if count < 350 {
        return Err(io::Error::other(format!("missing tone at second {s}")));
    }
    Ok(())
}
pub(super) fn sound(guard: &Guard, path: &Path, seconds: u32) -> io::Result<u64> {
    let mut cmd = ffmpeg();
    cmd.args(["-hide_banner","-loglevel","info","-nostats","-copyts","-protocol_whitelist","file","-f","matroska","-i"])
        .arg(path).args(["-vn","-af","aformat=sample_fmts=s16:sample_rates=48000:channel_layouts=mono,asettb=1/1000000,ashowinfo","-f","s16le","pipe:1"])
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut decoder = guard.spawn(&mut cmd)?;
    let mut bytes = decoder.stdout.take().unwrap();
    let trace = decoder.stderr.take().unwrap();
    let reader =
        std::thread::spawn(move || audio_trace(BufReader::new(trace), u64::from(seconds) * HZ));
    let result = (|| {
        let mut data = vec![0; HZ as usize * 2];
        for s in 0..seconds {
            bytes.read_exact(&mut data)?;
            check_second(&data, s)?;
            guard.progress();
        }
        if bytes.read(&mut [0])? != 0 {
            return Err(io::Error::other("extra decoded audio"));
        }
        Ok(())
    })();
    drop(bytes);
    if result.is_err() {
        let _ = decoder.kill();
    }
    let status = decoder.wait()?;
    let pts = reader
        .join()
        .map_err(|_| io::Error::other("audio trace failed"))?;
    result?;
    if !status.success() {
        return Err(io::Error::other("audio decode failed"));
    }
    pts
}
#[test]
fn missing_interior_and_tail() {
    let trace = "[Parsed_ashowinfo_1] n:0 pts:0 rate:48000 nb_samples:960\n[Parsed_ashowinfo_1] n:1 pts:20000 rate:48000 nb_samples:960\n";
    assert_eq!(audio_trace(trace.as_bytes(), 1920).unwrap(), 0);
    assert!(audio_trace(trace.as_bytes(), 2880).is_err());
    assert!(audio_trace(trace.replace("20000", "40000").as_bytes(), 1920).is_err());
    assert!(check_second(&[0; 96000], 5).is_err());
}
#[test]
fn reject_frozen_motion_with_correct_marker() {
    let mut data = vec![32; WIDTH * 8];
    for (line, lane) in [(4, 6), (6, 12)] {
        let end = 2160 - lane * 101;
        data[(line * WIDTH + end - 240)..(line * WIDTH + end)].fill(155);
    }
    image(&data, WARMUP, 60).unwrap();
    image(&data, WARMUP, 5).unwrap();
    assert!(image(&data, 50, 60).is_err());
}
