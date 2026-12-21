use super::*;

fn canvas() -> Canvas {
    let a = Area {
        w: 168,
        h: 86,
        ..Default::default()
    };
    let pixels: Vec<_> = (0..a.h)
        .flat_map(|y| (0..a.w).flat_map(move |x| [x as u8, y as u8, (x + y) as u8, 255]))
        .collect();
    let mut c = Canvas::allocate_dib(a, BitmapSource::Pixels(&pixels, false)).unwrap();
    c.selection = Area {
        x: 7,
        y: 3,
        w: 151,
        h: 73,
    };
    c.editing = true;
    c.editor.tool = Tool::Mosaic;
    c
}

fn rgb(image: &Snapshot, x: usize, y: usize) -> &[u8] {
    let (w, h, data) = image.frame();
    let i = ((h as usize - 1 - y) * w as usize + x) * 4;
    &data[i..i + 3]
}

#[test]
fn average_is_anchored_to_crop_during_drag_repaint_and_export() {
    let mut c = canvas();
    c.editor.begin((28, 35));
    c.editor.extend((90, 35), false);
    let draft = Snapshot::render(&c).unwrap();
    // Cell [43,55) x [27,39) has an exact half-integer mean in B and G.
    for x in 36..48 {
        assert_eq!(rgb(&draft, x, 32), [49, 33, 81]);
    }
    c.editor.extend((122, 35), false);
    c.editor.extend((146, 35), false);
    let dirty = c.editor.annotation_damage(c.selection).unwrap();
    assert!(dirty.x > 90);
    c.editor.extend((146, 35), true);
    c.editor.begin((20, 35));
    c.editor.extend((80, 35), true);
    let final_image = Snapshot::finished(&c).unwrap();
    let ocr = Snapshot::recognition(&c).unwrap();
    for x in 26..74 {
        let initial = rgb(&draft, x, 32);
        assert_eq!(initial, rgb(&final_image, x, 32));
        assert_eq!(initial, rgb(&ocr, x, 32));
    }
    let preview = Canvas::allocate_dib(c.screen, BitmapSource::Fill(0)).unwrap();
    unsafe {
        assert!(IntersectClipRect(preview.dc, 48, 31, 62, 37) > 1);
        assert!(c.editor.paint_from(preview.dc, c.dc, c.selection, false));
        assert_eq!(
            GetPixel(preview.dc, 49, 35),
            u32::from_le_bytes([81, 33, 49, 0])
        );
    }
}

#[test]
fn brush_uses_width_and_dpi_and_clips_edges() {
    for (width, step) in [(2, 8), (4, 12), (8, 18)] {
        let mut c = canvas();
        c.editor.style.width = width;
        assert_eq!(block(c.editor.style), step);
        c.editor.style.dpi = 144;
        assert_eq!(block(c.editor.style), step * 3 / 2);
        c.editor.begin((7, 3));
        c.editor.extend((7, 3), true);
        let image = Snapshot::render(&c).unwrap();
        assert_eq!(rgb(&image, 0, 0), rgb(&image, 2, 1));
        assert_eq!(rgb(&image, 85, 60), [92, 63, 155]);
    }
}

#[test]
fn solid_mask_excludes_source_even_from_neighbouring_mosaic_fragments() {
    let mut c = canvas();
    c.editor.tool = Tool::Mask;
    c.editor.begin((46, 29));
    c.editor.extend((50, 36), true);
    c.editor.tool = Tool::Mosaic;
    c.editor.begin((20, 35));
    c.editor.extend((110, 35), true);
    for image in [Snapshot::render(&c), Snapshot::recognition(&c)] {
        let image = image.unwrap();
        assert_eq!(rgb(&image, 40, 30), [0, 0, 0]);
        assert_eq!(rgb(&image, 37, 30), [0x74, 0x64, 0x58]);
        assert_eq!(rgb(&image, 50, 30), [61, 33, 93]);
    }
}
