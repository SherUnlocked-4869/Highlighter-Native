use super::*;

fn pixels(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = ((x / 7 + y / 3) % 237) as u8;
            let a = if alpha { (x + y) as u8 } else { 255 };
            data.extend_from_slice(&[c, c / 2, (x ^ y) as u8, a]);
        }
    }
    data
}

fn pair(sample: &Sample, frame: (u32, u32, &[u8]), alpha: bool, reuse: bool) -> (u128, u64) {
    let history = sample.0.join("history.png");
    let start = Instant::now();
    let (out, saved) = save::sample_png(&sample.0, reuse, |out| {
        save::encode_frame(frame, alpha, false, out)
    })
    .unwrap();
    assert_eq!(saved.is_some(), reuse);
    let small = thumbnail(frame.0 as usize, frame.1 as usize, frame.2, alpha, false);
    write_pair(&history, &small, |out| {
        archive_png(saved, frame, alpha, false, out)
    })
    .unwrap();
    let elapsed = start.elapsed().as_micros();
    let size = fs::metadata(&out).unwrap().len();
    assert!(size > 8);
    assert_eq!(fs::read(&out).unwrap(), fs::read(&history).unwrap());
    assert_eq!(fs::read(history.with_extension("thumb")).unwrap(), small);
    fs::remove_file(out).unwrap();
    fs::remove_file(history.with_extension("thumb")).unwrap();
    fs::remove_file(history).unwrap();
    assert_eq!(fs::read_dir(&sample.0).unwrap().count(), 0);
    (elapsed, size)
}

#[test]
fn byte_identical_opaque_and_alpha_with_exclusive_handle() {
    let sample = Sample::new();
    for (w, h, alpha) in [(640, 360, false), (379, 183, true)] {
        let bgra = pixels(w, h, alpha);
        let frame = (w, h, bgra.as_slice());
        let (_, bytes) = pair(&sample, frame, alpha, true);
        assert_eq!(pair(&sample, frame, alpha, false).1, bytes);
    }
}

#[test]
fn failed_publication_keeps_the_export_and_existing_file_without_temp_or_thumbnail() {
    let sample = Sample::new();
    let history = sample.0.join("history.png");
    fs::write(&history, b"existing").unwrap();
    let frame = (1, 1, &[1, 2, 3, 255][..]);
    let (path, file) = save::sample_png(&sample.0, true, |out| {
        save::encode_frame(frame, false, false, out)
    })
    .unwrap();
    assert!(fs::File::open(&path).is_err());
    assert!(
        write_pair(&history, b"thumb", |out| archive_png(
            file, frame, false, false, out
        ))
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), sample.1);
    assert_eq!(fs::read(history).unwrap(), b"existing");
    assert_eq!(fs::read_dir(&sample.0).unwrap().count(), 2);
    let failed = save::sample_png(&sample.0, true, |mut out| {
        out.write_all(b"partial")?;
        Err(io::ErrorKind::WriteZero.into())
    });
    assert!(failed.is_err());
    assert_eq!(fs::read_dir(&sample.0).unwrap().count(), 2);
}

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "explicit release-mode comparison with real file writes in a private sample directory"]
fn paired_timings() {
    let sample = Sample::new();
    for (w, h, alpha) in [
        (640, 360, false),
        (1920, 1080, false),
        (3840, 2160, false),
        (1920, 1080, true),
    ] {
        let bgra = pixels(w, h, alpha);
        let frame = (w, h, bgra.as_slice());
        for i in 0..35 {
            for reuse in [i % 2 == 0, i % 2 != 0] {
                let (micros, size) = pair(&sample, frame, alpha, reuse);
                if i >= 3 {
                    let round = i - 2;
                    eprintln!("quick-png,{w},{h},{alpha},{round},{reuse},{micros},{size}");
                }
            }
        }
    }
}
