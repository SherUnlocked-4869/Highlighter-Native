//! Compare the row reader with the full-frame image decoder and white
//! backdrop used by the original viewer. Test-only synthetic PNG files.
use super::super::thumbnail::PngFixture;
use super::*;
use image::ImageDecoder;
use png::ColorType as Color;
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

fn fixture(w: u32, h: u32, color: Color, opaque: bool) -> PngFixture {
    let mut bytes = Vec::new();
    let mut pixels = Vec::with_capacity(w as usize * h as usize * color.samples());
    // Alternating solid areas, antialiased edges and thin strokes.
    for y in 0..h {
        for x in 0..w {
            let g = match (x % 71, y % 39) {
                (0 | 1, _) | (_, 0) => 0,
                (_, 1 | 2) => 128,
                _ => (255 - (x / 10 + y / 32) % 128) as u8,
            };
            let alpha = if opaque || (x + y) % 16 < 13 {
                255
            } else {
                (x + 7 * y) as u8
            };
            match color {
                Color::Grayscale => pixels.push(g),
                Color::GrayscaleAlpha => pixels.extend([g, alpha]),
                Color::Rgb => pixels.extend([g, 135, 255 - g]),
                Color::Rgba => pixels.extend([g, 135, 255 - g, alpha]),
                Color::Indexed => pixels.push(g % 3),
            }
        }
    }
    {
        let mut enc = png::Encoder::new(&mut bytes, w, h);
        enc.set_color(color);
        if color == Color::Indexed {
            enc.set_palette(vec![11, 12, 75, 150, 60, 181, 64, 192, 255]);
            enc.set_trns(vec![0, 125, 255]);
        }
        enc.set_compression(png::Compression::Fast);
        enc.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    PngFixture::new(w, h, &bytes)
}

fn full_frame(item: &Item) -> Vec<u8> {
    let path = item.original().unwrap();
    let mut reader = image::ImageReader::open(&path).unwrap();
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(item.width);
    limits.max_image_height = Some(item.height);
    limits.max_alloc = Some(180 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().unwrap();
    assert_eq!(decoder.dimensions(), (item.width, item.height));
    let image = image::DynamicImage::from_decoder(decoder).unwrap();
    assert_eq!(item.original(), Some(path));
    let mut image = image.into_rgba8();
    for p in image.pixels_mut() {
        let a = u32::from(p[3]);
        p.0.swap(0, 2);
        if a != 255 {
            for c in &mut p.0[..3] {
                *c = (255 - (255 - u32::from(*c)) * a / 255) as u8;
            }
            p[3] = 255;
        }
    }
    image.into_raw()
}

#[test]
fn row_reader_preserves_full_frame_pixels_including_transparent_palette_entries() {
    for color in [
        Color::Rgb,
        Color::Rgba,
        Color::Grayscale,
        Color::GrayscaleAlpha,
        Color::Indexed,
    ] {
        let f = fixture(317, 59, color, false);
        let opaque = full_frame(&f.item);
        assert!(
            f.item.preview_native(|| false).unwrap().unwrap() == opaque,
            "{color:?}"
        );
    }
}

#[test]
fn alpha_optimization_checks_the_last_pixel_even_after_an_opaque_prefix() {
    for width in 1..=33 {
        let mut row = [1, 2, 3, 255].repeat(width);
        assert!(opaque_row(&row));
        for i in 0..width {
            row[4 * i + 3] = 254;
            assert!(!opaque_row(&row), "missed pixel {i} in a row of {width}");
            row[4 * i + 3] = 255;
        }
    }
    for width in [1, 15, 16, 17, 31, 1081] {
        for alpha in [0, 1, 127, 254, 255] {
            let mut row = [3, 46, 209, 255].repeat(width);
            *row.last_mut().unwrap() = alpha;
            let mut out = Vec::new();
            append_row::<4>(&mut out, &row);
            assert_eq!(out.len(), width);
            assert!(out[..width - 1].iter().all(|p| *p == [209, 46, 3, 255]));
            let [b, g, r] = png_bgr(&row[row.len() - 4..]);
            assert_eq!(out[width - 1], [b, g, r, 255]);
        }
    }
}

#[test]
#[ignore = "explicit 4K Release decoder comparison in a temporary gallery"]
fn paired_preview() {
    for (name, color, opaque) in [
        ("Rgb", Color::Rgb, true),
        ("Rgba", Color::Rgba, false),
        ("Opaque", Color::Rgba, true),
    ] {
        let f = fixture(3840, 2160, color, opaque);
        let item = &f.item;
        let stop = AtomicBool::new(false);
        let read = || {
            item.preview_native(|| stop.load(Ordering::Relaxed))
                .unwrap()
                .unwrap()
        };
        assert!(read() == full_frame(item));
        for i in 0..23 {
            let mut elapsed = [0; 2];
            for j in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                let data = if j == 0 { full_frame(item) } else { read() };
                elapsed[j] = start.elapsed().as_micros();
                assert_eq!(std::hint::black_box(&data).len(), 3840 * 2160 * 4);
            }
            let mut stopped = [(0, 0); 2];
            for (j, rows) in [216, 1944].into_iter().enumerate() {
                let calls = Cell::new(0);
                let when = Cell::new(None);
                let start = Instant::now();
                let result = item.preview_native(|| {
                    calls.set(calls.get() + 1);
                    // One entry poll and one poll before reserving pixels.
                    if calls.get() == rows + 3 {
                        when.set(Some(Instant::now()));
                        stop.store(true, Ordering::Relaxed);
                    }
                    stop.load(Ordering::Relaxed)
                });
                let end = Instant::now();
                assert_eq!(result.err(), Some("已取消"));
                assert_eq!(calls.get(), rows + 3);
                stop.store(false, Ordering::Relaxed);
                stopped[j] = (
                    end.duration_since(start).as_micros(),
                    end.duration_since(when.get().unwrap()).as_micros(),
                );
            }
            if i >= 3 {
                eprintln!(
                    "preview,{name},{},{},{},{},{},{},{}",
                    i - 2,
                    elapsed[0],
                    elapsed[1],
                    stopped[0].0,
                    stopped[0].1,
                    stopped[1].0,
                    stopped[1].1
                );
            }
        }
    }
}
