//! Exercise real GDI drawing without creating a pin or starting OCR.
use super::*;
use platform_win::{MemoryBitmap, appearance::Tones};

fn sample(screen: Area, theme: ToolbarTheme) -> View {
    let text = "Synthetic";
    let line = Area {
        x: screen.w / 2 - 65,
        y: 145,
        w: 130,
        h: 22,
    };
    let mut view = View {
        visible: true,
        hovered: true,
        theme,
        result: Some(ResultText {
            text: text.into(),
            lines: vec![(line, text.encode_utf16().collect())],
        }),
        ..Default::default()
    };
    view.marks.enable();
    let state = &mut view.marks.state;
    state.selected = Some(Selection(0, 5));
    state.quickbar = true;
    state.hover = Some(Command::Underline);
    state.runs.push(Run {
        range: 0..5,
        style: Style {
            color: 2,
            ..Default::default()
        },
    });
    view
}

fn pixels(screen: Area, view: &View, export: bool) -> Vec<u32> {
    let (dib, bits) = unsafe { MemoryBitmap::dib32(null_mut(), screen.w, screen.h) }.unwrap();
    let len = (screen.w * screen.h) as usize;
    unsafe { std::slice::from_raw_parts_mut(bits, len).fill(0x9a9a9a) };
    if export {
        paint_export(dib.dc(), screen, view.result.as_ref().unwrap(), view);
    } else {
        view.paint(dib.dc(), screen, screen, screen, dib.dc());
    }
    unsafe {
        assert_ne!(GdiFlush(), 0);
        std::slice::from_raw_parts(bits, len)
            .iter()
            .map(|v| v & 0xffffff)
            .collect()
    }
}

#[test]
fn toolbar_follows_the_theme_but_neither_quickbar_nor_selection_is_exported() {
    for w in [285, 528] {
        let a = Area {
            x: 0,
            y: 0,
            w,
            h: 220,
        };
        let light = sample(a, ToolbarTheme::default());
        let reference = pixels(a, &light, true);
        assert!(reference.iter().any(|&p| p != 0x9a9a9a));
        for (key, t) in [
            ("light", Tones::resolve(false, 0x2266bb)),
            ("dark", Tones::resolve(true, 0x2266bb)),
            #[cfg(feature = "ui-test-fixtures")]
            ("contrast", Tones::sample_contrast(true)),
        ] {
            let view = sample(a, ToolbarTheme::new(t, 12, false));
            let result = pixels(a, &view, true);
            assert!(result == reference);
            let ui = pixels(a, &view, false);
            // The system contrast outline reaches all four corners of the rail.
            let corner = if t.high_contrast() {
                t.divider
            } else {
                0x9a9a9a
            };
            let (_, _, end) = view
                .controls(a)
                .take_while(|(_, _, r)| r.top == 0)
                .last()
                .unwrap();
            for y in [0, end.bottom - 1] {
                for x in [0, end.right - 1] {
                    assert_eq!(ui[(y * w + x) as usize], corner, "{key}: ({x}, {y})");
                }
            }
            assert_eq!(ui[2 * w as usize + 20], t.surface);
            for c in COLORS {
                assert!(ui.contains(&c), "{key}: missing marker {c:x}");
                assert!(!reference.contains(&c));
            }
            if w == 528 {
                crate::surface::paint_sample(&format!("ocr-tools-{key}"), w, a.h, |dc| {
                    unsafe {
                        SetDCBrushColor(dc, 0x9a9a9a);
                        FillRect(
                            dc,
                            &RECT {
                                left: 0,
                                top: 0,
                                right: w,
                                bottom: a.h,
                            },
                            GetStockObject(DC_BRUSH),
                        );
                    }
                    view.paint(dc, a, a, a, dc);
                });
            }
        }
        let mut hidden = light;
        hidden.marks.state.clear_selection();
        assert!(pixels(a, &hidden, true) == reference);
    }
}
