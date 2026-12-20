//! Sample only the flattened, masked DIB, never the screen. One small set of
//! swatches per paragraph stays valid across scroll, zoom and translation edits.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub background: u32,
    pub foreground: u32,
    pub link: bool,
}

impl Ink {
    pub(super) fn sample(source_dc: HDC, a: Area) -> Self {
        let mut samples = [0; 25];
        let mut count = 0;
        if !source_dc.is_null() && a.w > 0 && a.h > 0 {
            for y in [a.y, a.y + a.h / 2, a.y + a.h - 1] {
                for x in [a.x, a.x + a.w / 2, a.x + a.w - 1] {
                    let color = unsafe { GetPixel(source_dc, x, y) };
                    if color != CLR_INVALID {
                        samples[count] = color;
                        count += 1;
                    }
                }
            }
            // Stagger the interior samples. A regular grid tends to land
            // repeatedly in the same gap between glyphs or lines of text.
            if a.w >= 8 && a.h >= 8 {
                for i in 0..16 {
                    let x = a.x + (2 * i + 1) * a.w / 32;
                    let y = a.y + (2 * (i * 7 % 16) + 1) * a.h / 32;
                    let color = unsafe { GetPixel(source_dc, x, y) };
                    if color != CLR_INVALID {
                        samples[count] = color;
                        count += 1;
                    }
                }
            }
        }
        // Prefer a real background swatch over a blend of lettering and paper.
        samples[..count].sort_unstable_by_key(|c| {
            let [r, g, b, _] = c.to_le_bytes();
            2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b)
        });
        let background = if count == 0 {
            0xfafafa
        } else {
            samples[count / 2]
        };
        let [r, g, b, _] = background.to_le_bytes();
        // A blue patch or a single colored pixel is not a link. Require a
        // strong majority of the contrasting ink to be distinctly blue.
        let mut blue = 0;
        let mut contrast = 0;
        for &c in &samples[..count] {
            let [red, green, navy, _] = c.to_le_bytes();
            if red.abs_diff(r).max(green.abs_diff(g)).max(navy.abs_diff(b)) < 64 {
                continue;
            }
            contrast += 1;
            if navy >= 108
                && navy.saturating_sub(red) >= 48
                && navy.saturating_sub(green) >= 26
                && red.saturating_sub(green) <= 16
            {
                blue += 1;
            }
        }
        let link = a.w >= 8 && a.h >= 8 && blue >= 2 && blue * 3 >= contrast * 2;
        let linear = |v: u8| {
            let c = f32::from(v) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let light = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
        let foreground = if link && light < 0.035 {
            0xffab67
        } else if link && light > 0.75 {
            0xaf5505
        } else if light < 0.14 {
            0xfff8f5
        } else if light < 0.179 {
            0xffffff
        } else if light < 0.28 {
            0x000000
        } else {
            0x29221c
        };
        Self {
            background,
            foreground,
            link,
        }
    }
}
