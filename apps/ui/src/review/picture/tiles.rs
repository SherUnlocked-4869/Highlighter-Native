//! The immutable BGRA mapping is already resident in the host. Copy only the
//! visible tiles into GPUI. Avoid creating a full bitmap even at native scale.
use super::*;
use gpui::RenderImage;
use std::{collections::HashMap, sync::Arc};

const EDGE: u32 = 512;
const LIMIT: usize = 24; // <=24 MiB of cached BGRA + one staging tile.

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
struct Tile {
    rect: [u32; 4],
    step: u32,
}

fn visible(port: &Viewport) -> impl Iterator<Item = Tile> + use<> {
    let dim = port.dim;
    let extent = port.extent();
    let scale = port.scale();
    // GPUI's linear filter handles the last fractional reduction. Coarse
    // overviews get a lower resolution level, including very thin strips.
    let mut step = 1u32;
    while scale * (step as f32) < 0.5 {
        step *= 2;
    }
    let span = EDGE.saturating_mul(step);
    let range = |i: usize| {
        let at = port.origin[i] as u32 / span * span;
        let end = ((port.origin[i] + extent[i] / scale).ceil() as u32).min(dim[i]);
        (at..end).step_by(span as usize)
    };
    let columns = range(0);
    range(1).flat_map(move |y| {
        columns.clone().map(move |x| Tile {
            rect: [x, y, (dim[0] - x).min(span), (dim[1] - y).min(span)],
            step,
        })
    })
}

impl Tile {
    fn extract(self, source: &[u8], stride: u32) -> Option<image::RgbaImage> {
        let [x, y, width, height] = self.rect;
        let step = self.step;
        let w = width.div_ceil(step);
        let h = height.div_ceil(step);
        let mut dst = Vec::new();
        dst.try_reserve_exact((w * h * 4) as usize).ok()?;
        let start = |u, v| ((v * stride + u) * 4) as usize;
        if step == 1 {
            for v in y..y + height {
                let i = start(x, v);
                dst.extend_from_slice(&source[i..i + width as usize * 4]);
            }
        } else {
            // A 2x2 box at half size, four stratified samples at coarser
            // levels. Clamp the last partial block at each source edge.
            let pair = |v: u32, end: u32| {
                let len = step.min(end - v);
                [v + len / 4, v + len * 3 / 4]
            };
            for v in (y..y + height).step_by(step as usize) {
                let [a, b] = pair(v, y + height);
                for u in (x..x + width).step_by(step as usize) {
                    let [c, d] = pair(u, x + width);
                    let [ac, ad, bc, bd] = [start(c, a), start(d, a), start(c, b), start(d, b)];
                    for ch in 0..3 {
                        let total = u16::from(source[ac + ch])
                            + u16::from(source[ad + ch])
                            + u16::from(source[bc + ch])
                            + u16::from(source[bd + ch]);
                        dst.push(((total + 2) / 4) as u8);
                    }
                    dst.push(255);
                }
            }
        }
        image::RgbaImage::from_raw(w, h, dst)
    }
}

#[derive(Default)]
pub(super) struct Cache(HashMap<Tile, Arc<RenderImage>>);

impl Cache {
    pub fn release(&mut self, w: &mut Window, cx: &mut App) {
        for (_, data) in self.0.drain() {
            cx.drop_image(data, Some(&mut *w));
        }
    }

    pub fn paint(&mut self, source: &Image, port: &Viewport, w: &mut Window, cx: &mut App) -> bool {
        let tiles: Vec<_> = visible(port).collect();
        self.0.retain(|tile, image| {
            let keep = tiles.contains(tile);
            if !keep {
                cx.drop_image(image.clone(), Some(&mut *w));
            }
            keep
        });
        if tiles.is_empty() {
            return false;
        }
        for tile in tiles {
            let dest = port.rect(tile.rect.map(|n| n as f32));
            if !dest.intersects(&port.area) {
                continue;
            }
            let cached = self.0.get(&tile).cloned();
            let transient = cached.is_none() && self.0.len() >= LIMIT;
            let data = if let Some(data) = cached {
                data
            } else {
                let Some(buffer) = tile.extract(source.pixels(), source.width()) else {
                    return false;
                };
                let data = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if !transient {
                    self.0.insert(tile, data.clone());
                }
                data
            };
            let ok = w
                .paint_image(dest, dest, Default::default(), data.clone(), 0, false)
                .is_ok();
            // Very large displays can span more than LIMIT tiles at 1:1.
            // GPUI retains in-flight atlas entries until the frame retires.
            if transient {
                cx.drop_image(data, Some(&mut *w));
            }
            if !ok {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_crop_keeps_bgra_row_order_and_partial_edges() {
        let source: Vec<u8> = (0..15).flat_map(|v| [v, 10, 40, 255]).collect();
        let native = Tile {
            rect: [2, 1, 3, 2],
            step: 1,
        }
        .extract(&source, 5)
        .unwrap();
        assert_eq!(native.get_pixel(0, 0).0, [7, 10, 40, 255]);
        assert_eq!(native.get_pixel(2, 1).0, [14, 10, 40, 255]);
        let small = Tile {
            rect: [0, 0, 5, 3],
            step: 2,
        }
        .extract(&source, 5)
        .unwrap();
        assert_eq!(small.dimensions(), (3, 2));
        assert_eq!(small.get_pixel(0, 0).0, [3, 10, 40, 255]);
        assert_eq!(small.get_pixel(2, 1).0, [14, 10, 40, 255]);
    }

    #[test]
    fn long_capture_stages_visible_tiles_only() {
        let mut p = Viewport::new([1024, 32768], None);
        p.zoom = 100;
        p.resize(
            Bounds::new(point(px(0.), px(0.)), size(px(512.), px(768.))),
            1.,
        );
        p.pan([250., 30000.]);
        let tiles: Vec<_> = visible(&p).collect();
        assert!((4..=6).contains(&tiles.len()));
        for tile in tiles {
            assert!(tile.step == 1 && tile.rect[1] < 30768 && tile.rect[1] + tile.rect[3] > 30000);
            assert!(tile.rect[2] * tile.rect[3] * 4 <= 1024 * 1024);
        }
        p.magnify(Zoom::Set(-1), None);
        let overview: Vec<_> = visible(&p).collect();
        assert!(overview.len() <= 4 && overview.iter().all(|t| t.step > 1));
        assert_eq!(
            overview.iter().map(|t| t.rect[2] * t.rect[3]).sum::<u32>(),
            1024 * 32768
        );
        assert!(LIMIT * EDGE as usize * EDGE as usize * 4 <= 24 * 1024 * 1024);
    }
}
