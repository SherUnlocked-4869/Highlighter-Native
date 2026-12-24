use super::*;
use gallery::Source;
use std::thread;

fn canvas(w: i32, h: i32) -> Canvas {
    let area = Area { x: 0, y: 0, w, h };
    let mut px = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(y >> 4) as u8, ((y + x) / 47) as u8, (x / 127) as u8, 255]);
        }
    }
    let mut c = Canvas::allocate_dib(area, BitmapSource::Pixels(&px, false)).unwrap();
    c.editing = true;
    c.pinned = true;
    c.selection = area;
    c.editor.pin.id = 7;
    c
}

fn shared(c: &Canvas) -> (Input, Initial) {
    let (image, first) = archive(c, Action::Ocr, Source::Region, false).unwrap();
    (image, first.unwrap())
}

#[test]
fn newly_flattened_pin_shares_the_same_bottom_up_pixels_until_both_readers_finish() {
    for first_done in [false, true] {
        let c = canvas(379, 183);
        let (history, initial) = shared(&c);
        let ocr = initial.resolve(&c).unwrap();
        assert_eq!(ocr.frame().2.as_ptr(), history.frame().2.as_ptr());
        assert_eq!(ocr.frame(), Snapshot::render(&c).unwrap().frame());
        assert_eq!(history.frame(), Snapshot::finished(&c).unwrap().frame());
        assert!(!ocr.alpha() && !history.alpha());
        let Backing::Both(pixels) = &ocr.0 else {
            panic!()
        };
        let weak = Arc::downgrade(pixels);
        assert_eq!(weak.strong_count(), 2);
        let (first, last) = if first_done {
            (history, ocr)
        } else {
            (ocr, history)
        };
        drop(c);
        let earlier = thread::spawn(move || first.frame().2.to_vec())
            .join()
            .unwrap();
        assert_eq!(weak.strong_count(), 1);
        let later = thread::spawn(move || last.frame().2.to_vec())
            .join()
            .unwrap();
        assert!(earlier == later);
        assert!(weak.upgrade().is_none());
    }
}

#[test]
fn masked_original_is_not_available_to_either_reader() {
    let mut previous = None;
    for value in [0, 120, 255] {
        let area = Area {
            x: 0,
            y: 0,
            w: 153,
            h: 89,
        };
        let mut src = Canvas::allocate_dib(area, BitmapSource::Fill(value)).unwrap();
        src.selection = area;
        src.editing = true;
        src.editor.redact(&[area]).unwrap();
        // Start with the private source pixels in the pin, exactly like
        // the capture path. A missing mask would expose a different value.
        let mut pin = Canvas::allocate(area, Some(src.dc)).unwrap();
        pin.editing = true;
        pin.pinned = true;
        pin.selection = area;
        pin.editor.pin.id = 17;
        assert_eq!(Snapshot::render(&pin).unwrap().frame().2[0], value);
        assert!(src.editor.mask_source(pin.dc, src.dc, area));
        assert_ne!(unsafe { GdiFlush() }, 0);
        let (image, first) = shared(&pin);
        let input = first.resolve(&pin).unwrap();
        assert_eq!(input.frame(), image.frame());
        assert_eq!(input.frame(), Snapshot::render(&pin).unwrap().frame());
        if let Some(bytes) = previous {
            assert!(image.frame().2 == bytes);
        }
        previous = Some(image.frame().2.to_vec());
    }
}

#[test]
fn eligibility_excludes_other_commands_sources_revisions_and_decorations() {
    let mut c = canvas(154, 91);
    for source in Source::ALL {
        for action in [
            Action::Ocr,
            Action::Translate,
            Action::Annotate,
            Action::Pin,
            Action::LivePin,
        ] {
            for revision in [false, true] {
                let (image, first) = archive(&c, action, source, revision).unwrap();
                let expected = action == Action::Ocr && source == Source::Region && !revision;
                assert_eq!(first.is_some(), expected);
                assert_eq!(matches!(image.0, Backing::Both(_)), expected);
            }
        }
    }
    c.premultiplied = true;
    assert!(
        archive(&c, Action::Ocr, Source::Region, false)
            .unwrap()
            .1
            .is_none()
    );
    c.premultiplied = false;
    c.editor.output.enabled = true;
    assert!(
        archive(&c, Action::Ocr, Source::Region, false)
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn reentrant_changes_cannot_reuse_a_stale_view_after_paint() {
    let updates: [fn(&mut Canvas); 10] = [
        |c| c.editor.pin.id += 1,
        |c| c.selection.w -= 1,
        |c| c.editor.output.enabled = true,
        |c| c.premultiplied = true,
        |c| c.editor.pin.batch_hidden = true,
        |c| c.pass = pin::Mode::Through,
        |c| c.editor.skip_history = true,
        |c| c.pinned = false,
        |c| c.editor.composing = true,
        |c| {
            c.editor.redact(&[c.selection]).unwrap();
        },
    ];
    for change in updates {
        let mut c = canvas(101, 59);
        let (_, initial) = shared(&c);
        change(&mut c);
        assert!(initial.resolve(&c).is_none());
    }
    let c = canvas(101, 59);
    let (_, initial) = shared(&c);
    assert!(initial.resolve(&canvas(101, 59)).is_none());
}

#[test]
#[ignore = "process GDI counts require an isolated test process"]
fn concurrent_completion_and_cancellation_release_one_hundred_shared_frames() {
    use std::sync::{Barrier, atomic::AtomicBool};
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources,
    };
    let count = || unsafe {
        assert_ne!(GdiFlush(), 0);
        GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS)
    };
    let c = canvas(640, 360);
    drop(shared(&c));
    let before = count();
    assert_ne!(before, 0);
    let mut peak = before;
    for i in 0..100 {
        let (a, initial) = shared(&c);
        let b = initial.resolve(&c).unwrap();
        let Backing::Both(shared) = &a.0 else {
            panic!()
        };
        let weak = Arc::downgrade(shared);
        peak = peak.max(count());
        let go = Arc::new(Barrier::new(2));
        let start = go.clone();
        let writer = thread::spawn(move || {
            start.wait();
            if i % 3 != 0 {
                save::encode_frame(a.frame(), a.alpha(), false, std::io::sink()).unwrap();
            }
        });
        let reader = thread::spawn(move || {
            go.wait();
            let (w, h, bytes) = b.frame();
            let cancel = i % 2 == 0;
            let result = crate::local_ocr::Image::bgra(
                w,
                h,
                bytes,
                true,
                [0, 0, w, h],
                &AtomicBool::new(cancel),
            );
            assert_eq!(result.is_ok(), !cancel);
        });
        writer.join().unwrap();
        reader.join().unwrap();
        assert!(weak.upgrade().is_none());
        assert_eq!(count(), before);
    }
    eprintln!("shared-pin GDI={before}->{peak}->{}", count());
    assert_eq!(peak, before + 1);
}

#[cfg(not(debug_assertions))]
mod timings;
