use super::*;

#[test]
fn masked_crop_is_opaque_and_reversible() {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let bitmap = CreateBitmap(32, 24, 1, 1, null_mut());
        let old = SelectObject(dc, bitmap);
        assert!(!old.is_null());
        assert_ne!(PatBlt(dc, 0, 0, 32, 24, WHITENESS), 0);
        let mut canvas = Canvas::allocate(
            Area {
                x: 0,
                y: 0,
                w: 32,
                h: 24,
            },
            Some(dc),
        )
        .unwrap();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        canvas.selection = Area {
            x: 5,
            y: 4,
            w: 16,
            h: 12,
        };
        canvas.editor.tool = Tool::Mask;
        canvas.editor.begin((18, 11));
        canvas.editor.extend((-4, 6), true);
        let verify = |canvas: &Canvas, masked| {
            dib::Packed::render(canvas)
                .unwrap()
                .inspect(|bytes| {
                    for (i, pixel) in bytes[40..].as_chunks::<4>().0.iter().enumerate() {
                        let (x, y) = (i % 16, 11 - i / 16);
                        if masked && x <= 13 && (2..=7).contains(&y) {
                            assert_eq!(*pixel, [0, 0, 0, 255]);
                        } else {
                            assert_eq!(*pixel, [255; 4]);
                        }
                    }
                })
                .unwrap()
        };
        verify(&canvas, true);
        canvas.editor.revise(false, &mut canvas.caption);
        verify(&canvas, false);
    }
}

#[test]
fn editor_whole_characters_and_branching() {
    let mut e = Editor::default();
    let mut text = vec![0x4e2d; 254];
    for unit in "😀".encode_utf16() {
        e.text(&mut text, unit.into());
    }
    assert_eq!(text.len(), 256);
    e.text(&mut text, 8);
    assert_eq!(text.len(), 254);
    e.revise(false, &mut text);
    assert!(String::from_utf16(&text).unwrap().ends_with('😀'));
    e.revise(false, &mut text);
    e.text(&mut text, '好' as usize);
    for unit in "🧪".encode_utf16() {
        e.text(&mut text, unit.into());
    }
    e.text(&mut text, 0xdf00);
    e.revise(true, &mut text);
    assert_eq!(text.len(), 255);
    assert!(String::from_utf16(&text).unwrap().ends_with('好'));
    e.text(&mut text, 0xd800);
    e.cancel();
    e.text(&mut text, 0xdc00);
    assert_eq!(text.len(), 255);
}

#[test]
fn editor_composite_undo_and_pin_pixels() {
    // Synthetic source only. Never capture pixels from a display.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biWidth: 320,
                biHeight: -160,
                biPlanes: 1,
                biBitCount: 32,
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!bits.is_null());
        let old = SelectObject(dc, bmp);
        assert_ne!(PatBlt(dc, 0, 0, 320, 160, BLACKNESS), 0);
        let mut c = Canvas::allocate(
            Area {
                x: 0,
                y: 0,
                w: 320,
                h: 160,
            },
            Some(dc),
        )
        .unwrap();
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        let a = Area {
            x: 23,
            y: 19,
            w: 250,
            h: 120,
        };
        c.selection = a;
        c.editing = true;
        let snapshot = |c: &Canvas| {
            dib::Packed::render(c)
                .unwrap()
                .inspect(|v| v.to_vec())
                .unwrap()
        };
        let base = snapshot(&c);
        let mut layers = vec![base.clone()];
        for (n, tool) in [Tool::Pen, Tool::Box, Tool::Arrow].into_iter().enumerate() {
            c.editor.tool = tool;
            let y = 28 + n as i32 * 35;
            c.editor.begin((34, y));
            if n == 0 {
                assert_ne!(snapshot(&c), base);
            }
            c.editor.extend((149, y + 16), true);
            let render = snapshot(&c);
            assert!(layers.last() != Some(&render));
            assert_eq!(GetPixel(c.dc, 34, y), 0);
            layers.push(render);
        }
        for i in (0..3).rev() {
            c.editor.revise(false, &mut c.caption);
            assert!(snapshot(&c) == layers[i]);
        }
        for layer in &layers[1..] {
            c.editor.revise(true, &mut c.caption);
            assert!(&snapshot(&c) == layer);
        }
        let mut pin = Canvas::allocate(a, Some(c.dc)).unwrap();
        pin.selection = Area { x: 0, y: 0, ..a };
        assert!(c.editor.paint(pin.dc, a, true, &c.caption));
        assert!(snapshot(&pin) == layers[3]);
        for (action, _, r) in buttons(a, c.screen) {
            assert!(r.left >= 0 && r.right <= c.screen.w && r.top >= 0 && r.bottom <= c.screen.h);
            assert!(c.button((r.left + 2, r.top + 2)) == Some(action));
        }
    }
}
