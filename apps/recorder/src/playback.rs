use super::{Chart, FPS, HEIGHT, WIDTH, ffmpeg, scheduled};
use std::{
    io::{self, Read},
    process::Stdio,
    ptr::null_mut,
    thread::sleep,
    time::Instant,
};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

// Keep the decoder confined to the lab's local capture/repair outputs.
fn source() -> io::Result<String> {
    let path = std::env::args()
        .nth(2)
        .ok_or(io::Error::other("specify a recording"))?;
    let canonical = std::fs::canonicalize(&path)?;
    let root = std::env::current_dir()?.canonicalize()?;
    let relative = canonical.strip_prefix(root).map_err(io::Error::other)?;
    if relative.components().count() != 2
        || !relative.to_string_lossy().starts_with(".tmp-record-")
        || !matches!(
            relative.file_name().and_then(|n| n.to_str()),
            Some("capture.webm" | "restored.webm")
        )
    {
        return Err(io::Error::other("expected a local lab recording"));
    }
    Ok(path)
}
fn decode(path: &str, seconds: u32, options: &[&str]) -> io::Result<Vec<u8>> {
    let result = ffmpeg()
        .args(["-ss", &seconds.to_string(), "-i", path, "-t", "1"])
        .args(options)
        .arg("pipe:1")
        .output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ));
    }
    Ok(result.stdout)
}
fn pulse(pcm: &[u8]) -> Option<usize> {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .position(|bytes| i16::from_le_bytes(*bytes).unsigned_abs() > 1800)
}
pub fn sync() -> io::Result<()> {
    let path = source()?;
    let length: u32 = std::env::args()
        .nth(3)
        .ok_or(io::Error::other("expected whole seconds"))?
        .parse()
        .map_err(io::Error::other)?;
    if length < 2 {
        return Err(io::Error::other("too short"));
    }
    for second in [0, length - 1] {
        let pixels = decode(
            &path,
            second,
            &[
                "-an",
                "-vf",
                "crop=4:4:48:220,format=gray",
                "-f",
                "rawvideo",
            ],
        )?;
        let samples = decode(
            &path,
            second,
            &["-vn", "-ac", "1", "-ar", "48000", "-f", "s16le"],
        )?;
        let video = pixels
            .as_chunks::<16>()
            .0
            .iter()
            .position(|p| p[0] > 220)
            .ok_or(io::Error::other("flash missing"))? as f64
            / FPS as f64;
        let audio = pulse(&samples).ok_or(io::Error::other("tone missing"))? as f64 / 48000.;
        println!(
            "seek_s={second} flash_ms={:.2} tone_ms={:.2} delta_ms={:.2}",
            video * 1000.,
            audio * 1000.,
            (audio - video) * 1000.
        );
        if (audio - video).abs() > 0.08 {
            return Err(io::Error::other("sync outside 80 ms"));
        }
    }
    Ok(())
}

// Muted by design. One decoded BGRA frame at a time, no audio device or global volume changes.
pub fn replay() -> io::Result<()> {
    let path = source()?;
    let chart = Chart::new()?;
    let mut decoder = ffmpeg()
        .args([
            "-i",
            &path,
            "-an",
            "-vf",
            "scale=640:360,fps=15",
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut pipe = decoder.stdout.take().unwrap();
    let result = (|| {
        let mut n = 0;
        let mut bytes = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
        let mut start = None;
        while pipe.read(&mut bytes[..1])? != 0 {
            pipe.read_exact(&mut bytes[1..])?;
            sleep(
                (*start.get_or_insert_with(Instant::now) + scheduled(n))
                    .saturating_duration_since(Instant::now()),
            );
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if IsWindow(chart.hwnd) == 0 {
                    return Err(io::Error::other("preview closed"));
                }
                GdiFlush();
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), chart.bits, bytes.len());
                let dc = GetDC(chart.hwnd);
                if dc.is_null() {
                    return Err(io::Error::other("no target DC"));
                }
                let ok = BitBlt(dc, 0, 0, WIDTH, HEIGHT, chart.dc, 0, 0, SRCCOPY);
                ReleaseDC(chart.hwnd, dc);
                if ok == 0 {
                    return Err(io::Error::other("present failed"));
                }
            }
            n += 1;
        }
        println!("replayed_frames={n}");
        if n == 0 {
            Err(io::Error::other("no frames"))
        } else {
            Ok(())
        }
    })();
    if result.is_err() {
        let _ = decoder.kill();
    }
    drop(pipe);
    let status = decoder.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("decode failed"));
    }
    Ok(())
}
#[test]
fn detect_pulse() {
    assert_eq!(pulse(&[0, 0, 1, 0, 0, 0x80]), Some(2));
    assert_eq!(pulse(&[0, 0, 0]), None)
}
