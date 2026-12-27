//! Input is always the viewer's opaque, white-composited BGRA image.
//! Store a capped Manhattan distance in the output alpha byte until the
//! reverse pass. This avoids a second image-sized mask at 12 MP.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Color(pub [u8; 3]);

impl Color {
    pub(super) fn rgb(self) -> u32 {
        let [b, g, r] = self.0;
        u32::from_be_bytes([0, r, g, b])
    }

    pub(super) fn label(self) -> String {
        format!("#{:06X}", self.rgb())
    }
}

struct Match {
    color: [u8; 3],
    base: i32,
    span: i32,
    nearby: bool,
}

fn range([b, g, r]: [u8; 3]) -> (i32, i32) {
    let lo = b.min(g).min(r);
    (lo.into(), (b.max(g).max(r) - lo).into())
}

impl Match {
    fn new(Color(color): Color, nearby: bool) -> Self {
        let (base, span) = range(color);
        // Hue is unstable for gray or nearly gray samples. Avoid turning a
        // faintly tinted label into the entire white page.
        Self {
            color,
            base,
            span,
            nearby: nearby && span >= 32,
        }
    }

    fn contains(&self, other: [u8; 3]) -> bool {
        if self.color == other {
            return true;
        }
        if !self.nearby {
            return false;
        }
        let (lo, span) = range(other);
        if span < 24 {
            return false;
        }
        // Compare normalized channel values without a division. Hue survives
        // light and dark antialiasing but a neutral background never matches.
        let threshold = self.span * span / 6;
        (0..3).all(|c| {
            let a = (i32::from(self.color[c]) - self.base) * span;
            let b = (i32::from(other[c]) - lo) * self.span;
            (a - b).abs() <= threshold
        })
    }
}

fn gray([b, g, r]: [u8; 3]) -> u8 {
    ((19 * u16::from(b) + 183 * u16::from(g) + 54 * u16::from(r) + 128) >> 8) as u8
}

pub(super) fn render(
    source: &[u8],
    (width, height): (u32, u32),
    sample: Option<Color>,
    nearby: bool,
    cancelled: impl Fn() -> bool,
) -> Option<image::RgbaImage> {
    if width == 0
        || height == 0
        || super::viewer::oversized(width, height)
        || source.len() != 4 * width as usize * height as usize
        || cancelled()
    {
        return None;
    }
    let w = width as usize;
    let mut out = Vec::<u8>::new();
    out.try_reserve_exact(source.len()).ok()?;
    let target = sample.map(|c| Match::new(c, nearby));
    for (y, row) in source.chunks_exact(4 * w).enumerate() {
        if cancelled() {
            return None;
        }
        let mut left = 3;
        for &[b, g, r, _] in row.as_chunks::<4>().0 {
            let color = [b, g, r];
            if let Some(key) = &target {
                if key.contains(color) {
                    out.extend([b, g, r, 0]);
                    left = 0;
                } else {
                    let above = if y == 0 {
                        3
                    } else {
                        out[out.len() + 3 - 4 * w]
                    };
                    left = (left.min(above) + 1).min(3);
                    let v = 144 + ((u16::from(gray(color)) * 111 + 127) / 255) as u8;
                    out.extend([v, v, v, left]);
                }
            } else {
                let v = gray(color);
                out.extend([v, v, v, 255]);
            }
        }
    }
    if target.is_some() {
        let mut below = vec![3u8; w];
        for row in out.chunks_exact_mut(w * 4).rev() {
            if cancelled() {
                return None;
            }
            let mut right = 3;
            for (pixel, down) in row.as_chunks_mut::<4>().0.iter_mut().zip(&mut below).rev() {
                let distance = pixel[3].min(right.min(*down) + 1);
                *down = distance;
                right = distance;
                match distance {
                    1 => *pixel = [20, 20, 20, 255],
                    2 => *pixel = [255; 4],
                    _ => pixel[3] = 255,
                }
            }
        }
    }
    if cancelled() {
        return None;
    }
    image::RgbaImage::from_raw(width, height, out)
}
