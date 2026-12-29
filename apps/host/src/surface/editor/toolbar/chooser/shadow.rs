//! A small nine-slice alpha mask keeps the flyout legible on top of both
//! bright and dark captures. Only the outer eight slices need painting.
use super::*;

struct Shadow {
    bitmap: platform_win::MemoryBitmap,
    radius: i32,
    blur: i32,
}

impl Shadow {
    fn new(dc: HDC, radius: i32, blur: i32) -> Option<Self> {
        let half = radius + blur;
        let size = half * 2 + 1;
        let (bitmap, bits) = unsafe { platform_win::MemoryBitmap::dib32(dc, size, size) }?;
        // Premultiplied black, fading to transparent at the damage boundary.
        for y in 0..size {
            for x in 0..size {
                let dx = ((x - half).abs() as f32 - 0.5).max(0.);
                let dy = ((y - half).abs() as f32 - 0.5).max(0.);
                let distance = dx.hypot(dy) - radius as f32;
                let coverage = (1. - distance / blur as f32).clamp(0., 1.);
                let alpha = (52. * coverage * coverage).round() as u32;
                unsafe {
                    *bits.add((y * size + x) as usize) = alpha << 24;
                }
            }
        }
        Some(Self {
            bitmap,
            radius,
            blur,
        })
    }

    fn paint(&self, dc: HDC, bounds: Area) {
        let cap = self.radius + self.blur;
        let parts = |start, size| {
            [
                (start, cap, 0, cap),
                (start + cap, size - cap * 2, cap, 1),
                (start + size - cap, cap, cap + 1, cap),
            ]
        };
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        for (x, w, sx, sw) in parts(bounds.x, bounds.w) {
            for (y, h, sy, sh) in parts(bounds.y, bounds.h) {
                if sx == cap && sy == cap {
                    continue;
                }
                let rect = RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                if unsafe { RectVisible(dc, &rect) } != 0 {
                    unsafe {
                        AlphaBlend(dc, x, y, w, h, self.bitmap.dc(), sx, sy, sw, sh, blend);
                    }
                }
            }
        }
    }
}

thread_local! {
    static SHADOW: RefCell<Option<Shadow>> = const {RefCell::new(None)};
}

impl Panel {
    // Keep the shadow inside the seven-DIP gap. Hit testing always uses area.
    pub(super) fn damage(&self) -> Area {
        let blur = self.source.scale(5);
        let r = self.area;
        Area {
            x: r.x - blur,
            y: r.y - blur + self.source.scale(1),
            w: r.w + 2 * blur,
            h: r.h + 2 * blur,
        }
    }

    pub(super) fn shadow(&self, dc: HDC, radius: i32) {
        let blur = self.source.scale(5);
        SHADOW.with_borrow_mut(|cache| {
            if cache
                .as_ref()
                .is_none_or(|s| s.radius != radius || s.blur != blur)
            {
                *cache = Shadow::new(dc, radius, blur);
            }
            if let Some(shadow) = cache {
                shadow.paint(dc, self.damage());
            }
        });
    }
}
