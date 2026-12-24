//! Use real off-screen snapshots and real consumer preparation, with neither
//! a model request nor history writes. Look at both readers' holding times.
use super::*;
use crate::local_ocr::Image;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn sample(c: &Canvas, reuse: bool, round: usize) {
    let start = Instant::now();
    let (first, initial) = if reuse {
        let (image, initial) = shared(c);
        (image, Some(initial))
    } else {
        (Input::from(Snapshot::finished(c).unwrap()), None)
    };
    let built = Instant::now();
    let (w, h, pixels) = first.frame();
    let size = pixels.len();
    let addr = pixels.as_ptr() as usize;
    let writer = thread::spawn(move || {
        save::encode_frame(first.frame(), first.alpha(), false, std::io::sink()).unwrap();
        let finished = Instant::now();
        drop(first);
        (finished, Instant::now())
    });
    let begin_ocr = Instant::now();
    let second = match initial {
        Some(first) => first.resolve(c).unwrap(),
        None => Snapshot::render(c).unwrap().into(),
    };
    let ready = Instant::now();
    assert_eq!(second.frame().2.len(), size);
    let same_storage = second.frame().2.as_ptr() as usize == addr;
    let prepare = thread::spawn(move || {
        let (w, h, bytes) = second.frame();
        let source = Image::bgra(w, h, bytes, true, [0, 0, w, h], &AtomicBool::new(false)).unwrap();
        drop(second);
        let released = Instant::now();
        drop(std::hint::black_box(source));
        released
    });
    let ocr_end = prepare.join().unwrap();
    let (encoded, png_end) = writer.join().unwrap();
    // After the first consumer releases its reference, the allocator can
    // reuse that address. Check identity only during a confirmed overlap.
    let overlap = encoded >= ready;
    if overlap || reuse {
        assert_eq!(same_storage, reuse);
    }
    if round > 0 {
        let first_ns = (built - start).as_nanos();
        let next_ns = (ready - begin_ocr).as_nanos();
        let png_us = (png_end - built).as_micros();
        let ocr_us = (ocr_end - ready).as_micros();
        let lifetime_us = (ocr_end.max(png_end) - start).as_micros();
        eprintln!(
            "pin-pair,{w},{h},{round},{reuse},{first_ns},{next_ns},{png_us},{ocr_us},{lifetime_us},{overlap},{size}"
        );
    }
}

#[test]
#[ignore = "Release-only off-screen snapshot and reader timings"]
fn paired() {
    for (w, h) in [(640, 360), (1920, 1080), (3840, 2160)] {
        let c = canvas(w, h);
        {
            let (image, initial) = shared(&c);
            let ocr = initial.resolve(&c).unwrap();
            assert!(image.frame() == Snapshot::finished(&c).unwrap().frame());
            assert!(ocr.frame() == Snapshot::render(&c).unwrap().frame());
        }
        for i in 0usize..35 {
            for reuse in [i % 2 == 0, i % 2 != 0] {
                sample(&c, reuse, i.saturating_sub(2));
            }
        }
    }
}
