//! HSV components are normalized. The editor uses COLORREF (0x00BBGGRR)
//! while the two top-down DIBs below store 0x00RRGGBB.

pub(super) const WIDTH: i32 = 221;
pub(super) const HEIGHT: i32 = 107;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn from_color(color: u32) -> Self {
        let [r, g, b, _] = color.to_le_bytes().map(f32::from);
        let high = r.max(g).max(b);
        let delta = high - r.min(g).min(b);
        let sector = if delta == 0.0 {
            0.0
        } else if high == r {
            ((g - b) / delta).rem_euclid(6.0)
        } else if high == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        Self {
            h: sector / 6.0,
            s: if high == 0.0 { 0.0 } else { delta / high },
            v: high / 255.0,
        }
    }

    pub fn color(self) -> u32 {
        let [r, g, b] = shade(tint(self.h, self.s), self.v);
        u32::from_le_bytes([r, g, b, 0])
    }
}

fn tint(h: f32, s: f32) -> [f32; 3] {
    let sector = h * 6.0;
    let t = sector.fract();
    let rgb = match sector as u8 {
        0 | 6 => [1.0, t, 0.0],
        1 => [1.0 - t, 1.0, 0.0],
        2 => [0.0, 1.0, t],
        3 => [0.0, 1.0 - t, 1.0],
        4 => [t, 0.0, 1.0],
        _ => [1.0, 0.0, 1.0 - t],
    };
    rgb.map(|c| 1.0 - s * (1.0 - c))
}

fn shade(rgb: [f32; 3], v: f32) -> [u8; 3] {
    rgb.map(|c| (c * v * 255.0 + 0.5) as u8)
}

#[derive(Default)]
pub(super) struct Spectrum {
    hue: Option<f32>,
    field: Vec<u32>,
    strip: Vec<u32>,
}

impl Spectrum {
    pub fn field(&mut self, hue: f32) -> &[u32] {
        if self.hue != Some(hue) {
            // Calculate each column's tint once, then vary only brightness.
            let top: [_; WIDTH as usize] =
                std::array::from_fn(|x| tint(hue, x as f32 / (WIDTH - 1) as f32));
            self.field.resize((WIDTH * HEIGHT) as usize, 0);
            for (y, row) in self.field.chunks_exact_mut(WIDTH as usize).enumerate() {
                let v = 1.0 - y as f32 / (HEIGHT - 1) as f32;
                for (pixel, &rgb) in row.iter_mut().zip(&top) {
                    let [r, g, b] = shade(rgb, v);
                    *pixel = u32::from_be_bytes([0, r, g, b]);
                }
            }
            self.hue = Some(hue);
        }
        &self.field
    }

    pub fn strip(&mut self) -> &[u32] {
        if self.strip.is_empty() {
            self.strip.extend((0..WIDTH).map(|x| {
                let [r, g, b] = shade(tint(x as f32 / (WIDTH - 1) as f32, 1.0), 1.0);
                u32::from_be_bytes([0, r, g, b])
            }));
        }
        &self.strip
    }
}

#[test]
fn hsv_round_trips_colorref() {
    assert_eq!(Hsv::from_color(0x0000ff).h, 0.0);
    assert_eq!(Hsv::from_color(0xff0000).h, 2.0 / 3.0);
    for r in (0..=255).step_by(17) {
        for g in (0..=255).step_by(17) {
            for b in (0..=255).step_by(17) {
                let color = u32::from_le_bytes([r, g, b, 0]);
                assert_eq!(Hsv::from_color(color).color(), color);
            }
        }
    }
}

#[test]
fn gradients_use_dib_channels_and_include_both_endpoints() {
    let mut spectrum = Spectrum::default();
    let strip = spectrum.strip();
    assert_eq!(strip.len(), WIDTH as usize);
    assert_eq!(strip[0], 0xff0000);
    assert_eq!(strip[strip.len() / 2], 0x00ffff);
    assert_eq!(strip[strip.len() - 1], 0xff0000);
    let field = spectrum.field(0.0);
    assert_eq!(field.len(), (WIDTH * HEIGHT) as usize);
    assert_eq!(field[0], 0xffffff);
    assert_eq!(field[WIDTH as usize - 1], 0xff0000);
    assert!(
        field[field.len() - WIDTH as usize..]
            .iter()
            .all(|&p| p == 0)
    );
    assert_eq!(spectrum.field(2.0 / 3.0)[WIDTH as usize - 1], 0x0000ff);
}
