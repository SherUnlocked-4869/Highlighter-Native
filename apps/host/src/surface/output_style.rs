//! A crop stays in source coordinates. Decoration only changes the destination
//! bitmap. The panel samples the same geometry and compositor as that bitmap.
use super::*;
mod panel;
pub(super) use panel::{Panel, event, toggle};

const PRESET: &str = "CaptureOutputStylePreset";
pub(super) const TOO_LARGE: &str = "成品尺寸超出上限，已回到原图";

#[derive(Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Style {
    pub enabled: bool,
    padding: i32,
    radius: i32,
    background: u32,
    opacity: i32,
    border: i32,
    line: u32,
    shadow: bool,
    blur: i32,
    dx: i32,
    dy: i32,
    shade: u32,
    density: i32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            enabled: false,
            padding: 0,
            radius: 0,
            background: 0xffffff,
            opacity: 100,
            border: 0,
            line: 0xe0e0e3,
            shadow: false,
            blur: 0,
            dx: 0,
            dy: 0,
            shade: 0,
            density: 24,
        }
    }
}
impl Style {
    fn preset(id: u32) -> Self {
        if !matches!(id, 1 | 2) {
            return Self::default();
        }
        let dark = id == 2;
        Self {
            enabled: true,
            padding: 48,
            radius: 16,
            background: if dark { 0x141416 } else { 0xf5f5f7 },
            opacity: 100,
            border: 1,
            line: if dark { 0x2c2c2e } else { 0xd8d8dd },
            shadow: true,
            blur: 32,
            dx: 0,
            dy: 12,
            shade: 0,
            density: if dark { 50 } else { 18 },
        }
    }
    pub(super) fn preferred() -> Self {
        Self::preset(crate::preferences::get(PRESET).unwrap_or(0))
    }
    pub(super) fn plan(self, crop: Area) -> Plan {
        let mut s = if self.enabled { self } else { Self::default() };
        let (bleed, x, y) = if s.shadow && s.blur > 0 {
            ((s.blur * 3 + 1) / 2, s.dx, s.dy)
        } else {
            (0, 0, 0)
        };
        let ox = s.padding + bleed + (-x).max(0);
        let oy = s.padding + bleed + (-y).max(0);
        let w = crop.w + 2 * (s.padding + bleed) + x.abs();
        let h = crop.h + 2 * (s.padding + bleed) + y.abs();
        let overflow =
            s.enabled && (w > 16384 || h > 16384 || i64::from(w) * i64::from(h) > 33_554_432);
        if overflow {
            return Plan {
                overflow: true,
                ..Self::default().plan(crop)
            };
        }
        s.radius = s.radius.min(crop.w.min(crop.h) / 2);
        Plan {
            w,
            h,
            content: Area {
                x: ox,
                y: oy,
                ..crop
            },
            s,
            overflow,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Plan {
    pub w: i32,
    pub h: i32,
    pub content: Area,
    pub overflow: bool,
    s: Style,
}

// Straight-alpha BGRA in snapshots. The GDI high byte is never trusted for the
// content: an opaque redaction must stay opaque even on a transparent card.
fn over(bottom: [u8; 4], top: u32, coverage: f32) -> [u8; 4] {
    let a = coverage.clamp(0., 1.);
    if a == 0. {
        return bottom;
    }
    let [b, g, r, _] = top.to_le_bytes();
    if a == 1. {
        return [b, g, r, 255];
    }
    let rest = bottom[3] as f32 / 255. * (1. - a);
    let alpha = a + rest;
    let mix = |v: u8, w: u8| ((v as f32 * rest + w as f32 * a) / alpha + 0.5) as u8;
    [
        mix(bottom[0], b),
        mix(bottom[1], g),
        mix(bottom[2], r),
        (alpha * 255. + 0.5) as u8,
    ]
}

pub(super) fn matte([b, g, r, a]: [u8; 4]) -> [u8; 4] {
    let white = |v: u8| (255 - ((255 - v as u32) * a as u32 + 127) / 255) as u8;
    [white(b), white(g), white(r), 255]
}

impl Plan {
    fn distance(&self, x: f32, y: f32) -> f32 {
        let r = self.s.radius as f32;
        let dx = (x - self.content.w as f32 * 0.5).abs() - (self.content.w as f32 * 0.5 - r);
        let dy = (y - self.content.h as f32 * 0.5).abs() - (self.content.h as f32 * 0.5 - r);
        if dx > 0. && dy > 0. {
            (dx * dx + dy * dy).sqrt() - r
        } else {
            dx.max(dy) - r
        }
    }

    fn pixel(&self, x: f32, y: f32, source: [u8; 4], scale: f32) -> [u8; 4] {
        let s = self.s;
        let inside = x >= 0. && y >= 0. && x < self.content.w as f32 && y < self.content.h as f32;
        let d = self.distance(x, y);
        let card = d - s.padding as f32;
        let border = if s.border > 0 {
            (0.5 + (card + s.border as f32) * scale).clamp(0., 1.)
        } else {
            0.
        };
        if inside && d * scale <= -0.5 && border == 0. {
            return [source[0], source[1], source[2], 255];
        }
        let mut result = [0; 4];
        let coverage = (0.5 - card * scale).clamp(0., 1.);
        if s.shadow && s.blur > 0 && s.density > 0 && coverage < 1. {
            let offset = self.distance(x - s.dx as f32, y - s.dy as f32) - s.padding as f32;
            // A smooth normal-CDF approximation computed from the signed
            // distance, bounded by the same three-sigma bleed as the preset.
            let t = (0.5 - offset / (s.blur as f32 * 2.)).clamp(0., 1.);
            let shadow = t * t * (3. - 2. * t);
            result = over(result, s.shade, shadow * s.density as f32 / 100.);
        }
        result = over(result, s.background, coverage * s.opacity as f32 / 100.);
        if inside {
            result = over(
                result,
                u32::from_le_bytes(source),
                (0.5 - d * scale).clamp(0., 1.),
            );
        }
        over(result, s.line, border.min(coverage))
    }

    pub(super) fn decorate(self, bytes: &mut [u8]) {
        let inset = (self.s.radius + 1).max(self.s.border - self.s.padding + 1);
        let c = self.content;
        for (y, row) in bytes
            .chunks_exact_mut(self.w as usize * 4)
            .rev()
            .enumerate()
        {
            let y = y as i32 - c.y;
            let interior = (inset..c.h - inset).contains(&y);
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = x as i32 - c.x;
                if interior && (inset..c.w - inset).contains(&x) {
                    p[3] = 255;
                } else {
                    *p = self.pixel(x as f32 + 0.5, y as f32 + 0.5, *p, 1.);
                }
            }
        }
    }
}

pub(super) fn enforce_budget(c: &mut Canvas) {
    if c.editor.output.enabled && c.editor.output.plan(c.selection).overflow {
        c.editor.output = Style::default();
        c.editor.status = Some(TOO_LARGE);
    }
}
