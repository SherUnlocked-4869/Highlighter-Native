use super::*;
use crate::local_ocr::{Line, privacy::locate};
mod paddle;

fn detect(lines: &[Line], rules: PrivacyRules) -> Answer {
    locate(lines, rules, None, &AtomicBool::new(false))
}

fn canvas(value: u8) -> Canvas {
    let screen = Area {
        w: 256,
        h: 160,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(value)).unwrap();
    c.selection = Area {
        x: 23,
        y: 17,
        w: 208,
        h: 126,
    };
    c.editing = true;
    c
}

fn job(c: &Canvas) -> Job {
    Job {
        bitmap: c.bmp,
        crop: c.selection,
        revision: c.editor.content_key(),
        cancel: Arc::new(AtomicBool::new(false)),
        reply: mpsc::channel().1,
        review: None,
    }
}

fn pixels(c: &Canvas) -> Vec<u8> {
    dib::Packed::render(c)
        .unwrap()
        .inspect(|bytes| bytes[40..].to_vec())
        .unwrap()
}

#[test]
fn offset_crop_and_padding_are_clamped_on_all_sides() {
    let c = canvas(255);
    assert_eq!(
        region(c.selection, [0, 1, 206, 126].into()).unwrap(),
        c.selection
    );
    assert_eq!(
        region(c.selection, [30, 10, 45, 34].into()).unwrap(),
        Area {
            x: 50,
            y: 24,
            w: 21,
            h: 30
        }
    );
    for b in [
        [1, 1, 1, 3],
        [4, 3, 6, 2],
        [0, 0, 209, 1],
        [0, 0, 2, u32::MAX],
    ] {
        assert_eq!(region(c.selection, b.into()), Err(MISSING));
    }
}

#[test]
fn multiple_matches_are_reversible_as_one_and_never_keep_editable_pixels() {
    let mut c = canvas(255);
    c.editor.tool = Tool::Pen;
    c.editor.begin((37, 123));
    c.editor.extend((102, 123), true);
    let before = pixels(&c);
    let lines = [
        Line {
            bounds: Some([2, 0, 97, 19]),
            text: "13800000000".into(),
        },
        Line {
            bounds: Some([120, 55, 185, 83]),
            text: "API_KEY=test12345".into(),
        },
    ];
    let scan = job(&c);
    apply(&mut c, &scan, detect(&lines, PrivacyRules::default())).unwrap();
    assert_eq!(c.notices.redactions, 2);
    let masked = pixels(&c);
    assert_ne!(before, masked);
    assert!(!c.editor.can_restore_objects());
    assert_eq!(c.editor.history_layers(c.selection).unwrap(), None);
    let mut pin = Snapshot::finished(&c).unwrap().into_pin(&c).unwrap();
    reannotate::retain(&c, &mut pin);
    assert!(pin.editor.document.is_none());
    assert_eq!(pixels(&pin), masked);
    c.editor.revise(false, &mut c.caption);
    assert_eq!(pixels(&c), before);
    c.editor.revise(true, &mut c.caption);
    assert_eq!(pixels(&c), masked);
    assert!(c.editor.select((65, 28), c.selection));
    c.editor.track((65, 28), c.selection, true);
    c.modify_annotation(Action::Delete);
    let single = pixels(&c);
    assert!(single != before && single != masked);
    c.editor.revise(false, &mut c.caption);
    assert_eq!(pixels(&c), masked);
    c.editor.revise(false, &mut c.caption);
    assert_eq!(pixels(&c), before);
}

#[test]
fn opaque_pattern_is_independent_of_source_and_survives_later_strokes_and_ocr() {
    let mut first = None;
    for value in [0, 255] {
        let mut c = canvas(value);
        let scan = job(&c);
        apply(&mut c, &scan, Ok(vec![[30, 20, 150, 42].into()])).unwrap();
        c.editor.tool = Tool::Mosaic;
        c.editor.begin((40, 50));
        c.editor.extend((202, 50), true);
        for image in [
            Snapshot::render(&c),
            Snapshot::finished(&c),
            Snapshot::recognition(&c),
        ] {
            let image = image.unwrap();
            let (w, h, data) = image.frame();
            let mut pattern = Vec::new();
            for y in 17..45 {
                for x in 27..153 {
                    let i = (((h - 1 - y) * w + x) * 4) as usize;
                    assert_ne!(data[i], value);
                    pattern.push(&data[i..i + 3]);
                }
            }
            assert!(pattern.windows(2).any(|p| p[0] != p[1]));
            let colors = pattern.concat();
            assert!(first.get_or_insert_with(|| colors.clone()) == &colors);
        }
    }
}

#[test]
fn cancellation_stale_replies_invalid_boxes_and_limits_make_no_partial_edits() {
    let mut c = canvas(255);
    let before = c.editor.content_key();
    let b = Mask::from([0, 0, 10, 10]);
    let scan = job(&c);
    let disabled = PrivacyRules {
        phone: false,
        id_card: false,
        email: false,
        api_key: false,
        ..Default::default()
    };
    assert!(begin(&c, disabled).is_err());
    for answer in [
        Err(FAILED),
        Ok(vec![]),
        Ok(vec![b, [0, 0, 300, 5].into()]),
        Ok(vec![b; 2049]),
    ] {
        assert!(apply(&mut c, &scan, answer).is_err());
        assert_eq!(c.editor.content_key(), before);
    }
    c.selection.x += 1;
    assert_eq!(apply(&mut c, &scan, Ok(vec![b])), Err(CHANGED));
    c.selection.x -= 1;
    c.editor.tool = Tool::Pen;
    c.editor.begin((35, 60));
    c.editor.extend((46, 60), true);
    assert_eq!(apply(&mut c, &scan, Ok(vec![b])), Err(CHANGED));
    c.editor.revise(false, &mut c.caption);
    let cancel = scan.cancel.clone();
    c.editor.privacy = Some(Box::new(scan));
    assert!(c.editor.busy());
    c.editor.new_selection();
    assert!(cancel.load(Ordering::Acquire));
    assert!(!c.editor.busy());
    let worker = Worker::acquire().unwrap();
    assert!(Worker::acquire().is_err());
    drop(worker);
    assert!(Worker::acquire().is_ok());
}

// No desktop pixels, clipboard, application window or child process.
// Run explicitly on machines with the Windows OCR language feature.
#[test]
#[ignore = "requires an installed Windows OCR language"]
fn windows_ocr_on_synthetic_text_then_apply_to_offset_crop() {
    let screen = Area {
        w: 900,
        h: 370,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
    c.selection = Area {
        x: 29,
        y: 20,
        w: 850,
        h: 316,
    };
    c.editing = true;
    let samples = [
        "13800000000",
        "11010519491231002X",
        "API_KEY: sample123456",
        "demo@example.test",
    ];
    unsafe {
        let font = CreateFontW(
            -36,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Arial"),
        );
        assert!(!font.is_null());
        let old = SelectObject(c.dc, font);
        for (index, s) in samples.iter().enumerate() {
            let text = wide(s);
            assert_ne!(
                TextOutW(
                    c.dc,
                    67,
                    42 + index as i32 * 72,
                    text.as_ptr(),
                    text.len() as i32 - 1
                ),
                0
            );
        }
        SelectObject(c.dc, old);
        DeleteObject(font);
    }
    let frame = Snapshot::render(&c).unwrap();
    let (w, h, data) = frame.frame();
    let image = Image::bgra(w, h, data, true, [0, 0, w, h], &AtomicBool::new(false)).unwrap();
    let lines = image.windows_privacy_sample().unwrap();
    let matches = detect(&lines, PrivacyRules::default()).unwrap();
    let scan = job(&c);
    apply(&mut c, &scan, Ok(matches)).unwrap();
    let redacted = Snapshot::finished(&c).unwrap();
    let (_, _, after) = redacted.frame();
    for row in 0..samples.len() {
        let mut ink = 0;
        for y in 20 + 72 * row..69 + 72 * row {
            for x in if row == 2 { 200 } else { 35 }..800 {
                let i = ((h as usize - 1 - y) * w as usize + x) * 4;
                if data[i] < 64 {
                    ink += 1;
                    assert_ne!(
                        &data[i..i + 3],
                        &after[i..i + 3],
                        "uncovered ink on row {row}"
                    );
                }
            }
        }
        assert!(ink > 100);
    }
}
