use super::*;

fn canvas(w: i32, h: i32, dpi: i32) -> Canvas {
    let screen = Area {
        w,
        h,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(230)).unwrap();
    c.editing = true;
    c.selection = screen;
    c.editor.strip_dpi = dpi;
    c
}

fn center(r: RECT) -> Pt {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

#[test]
fn smooth_palette_labels_keep_the_hex_selection_visible() {
    let c = canvas(1366, 768, 144);
    let dest = canvas(1366, 768, 144);
    let mut panel = Panel::new(&c).unwrap();
    let theme = &c.editor.toolbar_theme;
    let field = panel.layout.target(Hit::Hex);
    let apply = panel.layout.target(Hit::Apply);
    let colors = |r: RECT| {
        let mut colors = std::collections::HashSet::new();
        for y in r.top + 6..r.bottom - 6 {
            for x in r.left + 8..r.right - 8 {
                colors.insert(unsafe { GetPixel(dest.dc, x, y) });
            }
        }
        colors
    };
    panel.paint(dest.dc, theme);
    assert!(colors(apply).len() > 16);
    let highlight = colorref(theme.tones.primary);
    assert!(!colors(field).contains(&highlight));
    panel.select_hex();
    panel.paint(dest.dc, theme);
    let selected = colors(field);
    assert!(selected.len() > 16 && selected.contains(&highlight));
    assert!(selected.contains(&colorref(theme.tones.on_primary)));
    assert!(selected.contains(&colorref(theme.tones.surface)));
}

#[test]
fn presets_and_hex_respect_colorref_and_incomplete_input() {
    let mut panel = Panel::new(&canvas(600, 480, 96)).unwrap();
    assert_eq!(panel.color(), Some(swatch(0)));
    for (i, rgb) in RGB.iter().enumerate() {
        let value = format!("#{rgb:06X}");
        assert_eq!(hex(swatch(i)), value);
        assert_eq!(parse_hex(&value), Some(swatch(i)));
    }
    panel.navigate(VK_LEFT);
    assert_eq!(panel.color(), Some(0xffffff));
    panel.navigate(VK_DOWN);
    assert_eq!(panel.color(), Some(swatch(7)));
    panel.select_hex();
    for ch in b"#01a2b" {
        panel.type_hex(*ch as usize);
        assert_eq!(panel.color(), None);
    }
    panel.type_hex('C' as usize);
    assert_eq!(panel.color(), Some(0xbca201));
    panel.type_hex(8);
    assert_eq!(panel.color(), None);
    for bad in ["", "#abcd", "+12345", "gg0000", "##ffaaee", "01234567"] {
        assert_eq!(parse_hex(bad), None);
    }
}

#[test]
fn swatches_fit_and_hit_at_fractional_dpi_and_in_overflow() {
    for (w, h, dpi) in [
        (1920, 1080, 96),
        (1366, 768, 120),
        (800, 600, 144),
        (480, 250, 192),
    ] {
        let mut c = canvas(w, h, dpi);
        if w == 480 {
            assert!(
                c.strip()
                    .overflow
                    .iter()
                    .any(|(a, _)| *a == Action::Palette)
            );
        }
        for y in [0, h / 2 - 140, h - 100] {
            c.selection = Area {
                x: 10,
                y,
                w: 180,
                h: 80,
            };
            let panel = Panel::new(&c).unwrap();
            let a = panel.bounds();
            assert!(a.x >= 0 && a.y >= 0 && a.x + a.w <= w && a.y + a.h <= h);
            let bar = c.strip().outer;
            if bar.y.max(h - bar.y - bar.h) >= H + 12 {
                assert!(a.y + a.h <= bar.y || a.y >= bar.y + bar.h);
            }
            for target in
                (0..RGB.len())
                    .map(Hit::Swatch)
                    .chain([Hit::Hue, Hit::Field, Hit::Hex, Hit::Apply])
            {
                let point = center(panel.layout.target(target));
                assert_eq!(panel.layout.hit(point), Some(target));
            }
        }
    }
}

#[test]
fn custom_color_is_one_undoable_edit_and_round_trips_in_history() {
    // Lens has a color but no persistent tool preference. Keep this test local.
    let mut c = canvas(512, 480, 96);
    c.editor.tool = Tool::Lens;
    c.editor.begin((20, 20));
    c.editor.extend((60, 60), true);
    c.editor.selected = Some(0);
    let before = c.editor.annotation_color();
    let mut panel = Panel::new(&c).unwrap();
    panel.pressed = Some(Hit::Hue);
    panel.track(center(panel.layout.target(Hit::Hue)));
    panel.pressed = Some(Hit::Field);
    panel.track((-1, -1));
    assert_eq!(panel.color(), Some(0xffffff));
    panel.track((800, 800));
    assert_eq!(panel.color(), Some(0));
    panel.track(center(panel.layout.target(Hit::Field)));
    assert_eq!(c.editor.annotation_color(), before);
    let color = panel.color().unwrap();
    assert_eq!(hex(color), "#408080");
    c.editor.modify(Action::Color(color));
    assert_eq!(c.editor.annotation_color(), color);
    assert_eq!(c.editor.cursor, 2);
    c.editor.revise(false, &mut c.caption);
    assert_eq!(c.editor.annotation_color(), before);
    c.editor.revise(true, &mut c.caption);
    assert_eq!(c.editor.annotation_color(), color);
    let bytes = c.editor.history_layers(c.selection).unwrap().unwrap();
    let mut restored = Editor::default();
    assert!(restored.restore_layers(&bytes, c.selection, (512, 480)));
    assert_eq!(restored.items[0].style.color, color);
}

#[test]
fn rendered_swatches_match_clicks_and_are_excluded_from_export() {
    let mut c = canvas(720, 540, 120);
    let dest = canvas(720, 540, 120);
    let pixels = |c: &Canvas| {
        dib::Packed::render(c)
            .unwrap()
            .inspect(|v| v.to_vec())
            .unwrap()
    };
    let before = pixels(&c);
    c.editor.palette = Some(Box::new(Panel::new(&c).unwrap()));
    let layout = c.editor.palette.as_ref().unwrap().layout;
    assert_eq!(
        c.control_cursor(center(layout.target(Hit::Hex))),
        Some(IDC_IBEAM)
    );
    c.paint_layers(null_mut(), dest.dc, layout.rect(0, 0, W, H));
    for i in 0..RGB.len() {
        let (x, y) = center(layout.target(Hit::Swatch(i)));
        assert_eq!(unsafe { GetPixel(dest.dc, x, y) }, swatch(i));
    }
    let (x, y) = center(layout.target(Hit::Field));
    let pixel = unsafe { GetPixel(dest.dc, x, y) };
    assert!((125..=130).contains(&(pixel & 255)));
    assert!((60..=80).contains(&((pixel >> 16) & 255)));
    assert!(pixels(&c) == before);
}

#[test]
fn click_drag_confirm_and_dismiss_stay_inside_the_popup() {
    use Effect::*;
    let mut c = canvas(800, 600, 120);
    c.editor.palette = Some(Box::new(Panel::new(&c).unwrap()));
    assert!(!c.editor.palette_double_click(WM_LBUTTONDOWN));
    let panel = c.editor.palette.as_mut().unwrap();
    let at = |target| center(panel.layout.target(target));
    let blue = at(Hit::Swatch(5));
    let hue = at(Hit::Hue);
    let field = at(Hit::Field);
    let apply = at(Hit::Apply);
    let edit = at(Hit::Hex);
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, hue), Paint);
    assert_eq!(panel.handle(WM_MOUSEMOVE, 1, (0, 0)), Paint);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, hue), Paint);
    assert_eq!(panel.handle(WM_CAPTURECHANGED, 0, hue), Consume);
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, field), Paint);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, field), Paint);
    assert_eq!(panel.handle(WM_MOUSEWHEEL, 0, field), Consume);
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, blue), Paint);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, apply), Paint);
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, edit), Paint);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, edit), Paint);
    assert_eq!(panel.handle(WM_CHAR, 22, edit), Paste);
    panel.handle(WM_CHAR, 'A' as usize, edit);
    assert_eq!(panel.handle(WM_KEYDOWN, VK_RETURN as _, edit), Consume);
    for ch in b"1B2C3" {
        panel.handle(WM_CHAR, *ch as usize, edit);
    }
    assert_eq!(
        panel.handle(WM_KEYDOWN, VK_RETURN as _, edit),
        Close(Some(0xc3b2a1))
    );
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, apply), Paint);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, apply), Close(Some(0xc3b2a1)));
    assert_eq!(panel.handle(WM_KEYDOWN, VK_ESCAPE as _, edit), Close(None));
    assert_eq!(panel.handle(WM_LBUTTONDOWN, 0, (0, 0)), Close(None));
    assert_eq!(panel.handle(WM_KILLFOCUS, 0, edit), Close(None));
    panel.handle(WM_LBUTTONDOWN, 0, blue);
    assert_eq!(panel.handle(WM_LBUTTONUP, 0, blue), Close(Some(swatch(5))));
    c.editor.palette = None;
    assert!(c.editor.palette_double_click(WM_LBUTTONDBLCLK));
    assert!(!c.editor.palette_double_click(WM_LBUTTONDOWN));
    assert!(!c.editor.palette_double_click(WM_LBUTTONDBLCLK));
}

#[test]
fn palette_frame_keeps_the_gradient_inside_the_popup_in_both_themes() {
    use platform_win::appearance::{Tones, ToolbarTheme};
    let c = canvas(1366, 768, 120);
    for (dpi, dark) in [(96, false), (120, true)] {
        let mut panel = Panel::new(&c).unwrap();
        let w = (W * dpi + 48) / 96;
        let h = (H * w + W / 2) / W;
        panel.layout = Layout(Area { x: 6, y: 6, w, h });
        panel.hsv = Hsv {
            h: 0.595,
            s: 0.8,
            v: 0.72,
        };
        let theme = ToolbarTheme::new(Tones::resolve(dark, 0x166ab8), 12, false);
        crate::surface::paint_sample(&format!("palette-{dpi}"), w + 12, h + 12, |dc| {
            let outside = unsafe { GetPixel(dc, 0, 0) };
            panel.paint(dc, &theme);
            for p in [(5, 6), (w + 6, h + 6), (w + 6, 6), (6, h + 6)] {
                assert_eq!(unsafe { GetPixel(dc, p.0, p.1) }, outside);
            }
        });
    }
}
