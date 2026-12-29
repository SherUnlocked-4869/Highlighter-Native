//! Pixel coverage shared by GDI chrome, gradient swatches and per-pixel
//! layered windows. Inputs are RGB, output is premultiplied BGRA in a DIB.
const SAMPLES: i32 = 16;
const COUNT: u32 = (SAMPLES * SAMPLES) as u32;

#[derive(Clone, Copy)]
pub struct Corner {
    body: u32,
    covered: u32,
}

impl Corner {
    /// Coordinates count inward from a corner. The diameter is in physical
    /// pixels and supports half-pixel radii at fractional DPI.
    pub fn at(diameter: i32, x: i32, y: i32) -> Self {
        if !(2..=128).contains(&diameter)
            || !(0..(diameter + 1) / 2).contains(&x)
            || !(0..(diameter + 1) / 2).contains(&y)
        {
            return Self {
                body: COUNT,
                covered: COUNT,
            };
        }
        let radius = diameter * SAMPLES;
        let inner = (radius - 2 * SAMPLES).pow(2);
        let outer = radius.pow(2);
        let x = radius - 2 * x * SAMPLES;
        let y = radius - 2 * y * SAMPLES;
        if x * x + y * y <= inner {
            return Self {
                body: COUNT,
                covered: COUNT,
            };
        }
        if (x - 2 * SAMPLES).max(0).pow(2) + (y - 2 * SAMPLES).max(0).pow(2) >= outer {
            return Self {
                body: 0,
                covered: 0,
            };
        }
        let mut body = 0;
        let mut covered = 0;
        for j in 0..SAMPLES {
            let dy = y - j * 2 - 1;
            for i in 0..SAMPLES {
                let dx = x - i * 2 - 1;
                let d = dx * dx + dy * dy;
                body += u32::from(d <= inner);
                covered += u32::from(d <= outer);
            }
        }
        Self { body, covered }
    }

    /// Overlay for the area outside an already painted, rectangular image.
    /// Leave interior samples transparent and cover only the edge and matte.
    pub fn outside(self, matte: u32, edge: u32) -> u32 {
        Self {
            body: COUNT - self.covered,
            covered: COUNT - self.body,
        }
        .pixel(matte, edge)
    }

    /// The outline and fill share one coverage calculation. Set them equal
    /// for an unbordered shape or for a pixel in a color gradient.
    pub fn pixel(self, fill: u32, edge: u32) -> u32 {
        let Self { body, covered } = self;
        if body == COUNT {
            return 0xff000000 | (fill & 0xffffff);
        }
        if covered == 0 {
            return 0;
        }
        let channel = |shift: u32| {
            let f = (fill >> shift) & 255;
            let e = (edge >> shift) & 255;
            (f * body + e * (covered - body) + COUNT / 2) / COUNT
        };
        let alpha = (255 * covered + COUNT / 2) / COUNT;
        (alpha << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
    }
}

/// Finish a top-down, previously opaque RGB frame. Apply once to a fresh
/// drawing. Pixels outside the rounded corners are opaque, even after GDI
/// rendered text and left the unused byte zero.
/// Optionally render a single physical pixel outline with the same coverage.
pub fn premultiply(pixels: &mut [u32], width: usize, radius: usize, edge: Option<u32>) {
    if pixels.is_empty() || width == 0 || !pixels.len().is_multiple_of(width) {
        return;
    }
    let height = pixels.len() / width;
    let radius = radius.min(64).min(width / 2).min(height / 2);
    for pixel in pixels.iter_mut() {
        *pixel |= 0xff000000;
    }
    if let Some(rgb) = edge {
        let ink = 0xff000000 | rgb;
        for y in [0, height - 1] {
            pixels[y * width + radius..(y + 1) * width - radius].fill(ink);
        }
        for y in radius..height - radius {
            pixels[y * width] = ink;
            pixels[(y + 1) * width - 1] = ink;
        }
    }
    for y in 0..radius {
        for x in 0..radius {
            let coverage = Corner::at((radius * 2) as i32, x as i32, y as i32);
            if coverage.body == COUNT || (edge.is_none() && coverage.covered == COUNT) {
                break;
            }
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let p = &mut pixels[row * width + col];
                    *p = coverage.pixel(*p, edge.unwrap_or(*p));
                }
            }
        }
    }
}

#[test]
fn symmetric_premultiplied_edges_keep_content_opaque_and_respect_zero_radius() {
    for r in [0, 1, 4, 7, 10, 13, 15, 24, 40, 60] {
        let (w, h) = (131, 137);
        let mut frame = vec![0xd660ba; w * h];
        premultiply(&mut frame, w, r, None);
        assert_eq!(frame[h / 2 * w], 0xffd660ba);
        if r == 0 {
            assert!(frame.iter().all(|&p| p == 0xffd660ba));
        }
        if r > 3 {
            assert_eq!(frame[0], 0);
            assert!(frame.iter().any(|p| (1..255).contains(&(p >> 24))));
        }
        for y in 0..r {
            let mut last = 0;
            for x in 0..r {
                let pixel = frame[y * w + x];
                let a = pixel >> 24;
                assert!(a >= last);
                last = a;
                assert_eq!(pixel, frame[y * w + w - 1 - x]);
                assert_eq!(pixel, frame[(h - 1 - y) * w + x]);
                for shift in [0, 8, 16] {
                    assert!((pixel >> shift) & 255 <= a);
                }
            }
        }
    }
}
