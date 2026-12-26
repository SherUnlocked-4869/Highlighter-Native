use gpui::{Bounds, Pixels, Point, point, px, size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Crop(pub u32, pub u32, pub u32, pub u32);

impl Crop {
    pub(super) fn contains(self, other: Self) -> bool {
        self.0 <= other.0
            && self.1 <= other.1
            && self.0 + self.2 >= other.0 + other.2
            && self.1 + self.3 >= other.1 + other.3
    }
}

/// A shared percentage of the available travel. Dragging one image to an
/// edge also reveals that edge of a differently sized image.
#[derive(Clone, Copy)]
pub(super) struct View {
    pub zoom: f32,
    travel: [f32; 2],
    target: Option<[u32; 2]>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Metrics {
    span: [f32; 2],
    travel: [f32; 2],
    fit: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.,
            travel: [0.5, 0.5],
            target: None,
        }
    }
}

impl View {
    pub(super) fn reveal(&mut self, pixel: [u32; 2], metrics: Metrics, first: bool) {
        if first || self.zoom == 1. {
            // Aim for four physical display pixels per source pixel. Keep a
            // user's own zoom while stepping through subsequent changes.
            self.zoom = self.zoom.max((4. / metrics.fit.max(0.001)).clamp(1., 256.));
        }
        self.target = Some(pixel);
    }

    pub(super) fn release_target(&mut self, metrics: Metrics) {
        if self.target.take().is_some() {
            self.travel = metrics.travel;
        }
    }

    pub(super) fn pan(&mut self, delta: Point<Pixels>, metrics: Metrics) {
        if delta.x == px(0.) && delta.y == px(0.) {
            return;
        }
        self.release_target(metrics);
        for ((v, d), length) in self
            .travel
            .iter_mut()
            .zip([delta.x, delta.y])
            .zip(metrics.span)
        {
            if length > 0. {
                *v = (*v - f32::from(d) / length).clamp(0., 1.);
            }
        }
    }
    pub(super) fn step(&mut self, direction: i32) {
        self.zoom = (self.zoom * 2f32.powf(direction as f32 * 0.5)).clamp(1., 256.);
        if direction == 0 || self.zoom < 1.001 {
            *self = Self::default();
        }
    }
    pub(super) fn layout(&self, port: Bounds<Pixels>, dpi: f32, (w, h): (u32, u32)) -> Layout {
        let (pw, ph) = (f32::from(port.size.width), f32::from(port.size.height));
        let fit = (pw / w as f32).min(ph / h as f32).min(1. / dpi);
        let scale = fit * self.zoom;
        let span = [w as f32 * scale - pw, h as f32 * scale - ph];
        // Resolve the target against the current viewport on every layout.
        // Switching modes, resizing and DPI changes keep the same pixel visible.
        let mut travel = self.travel;
        if let Some(pixel) = self.target {
            for i in 0..2 {
                if span[i] > 0. {
                    let center = (pixel[i] as f32 + 0.5) * scale;
                    travel[i] = ((center - [pw, ph][i] / 2.) / span[i]).clamp(0., 1.);
                }
            }
        }
        let offset = |i: usize| -span[i] * if span[i] > 0. { travel[i] } else { 0.5 };
        let rect = Bounds::new(
            port.origin + point(px(offset(0)), px(offset(1))),
            size(px(w as f32 * scale), px(h as f32 * scale)),
        );
        Layout {
            rect,
            scale,
            metrics: Metrics {
                span,
                travel,
                fit: fit * dpi,
            },
        }
    }
}

pub(super) struct Layout {
    pub rect: Bounds<Pixels>,
    pub metrics: Metrics,
    pub scale: f32,
}

impl Layout {
    pub(super) fn visible(&self, port: Bounds<Pixels>, (w, h): (u32, u32)) -> Option<Crop> {
        let visible = self.rect.intersect(&port);
        if self.scale <= 0. || visible.size.width <= px(0.) || visible.size.height <= px(0.) {
            return None;
        }
        let source = |v: Pixels| f32::from(v) / self.scale;
        let x = source(visible.left() - self.rect.left()).floor() as u32;
        let y = source(visible.top() - self.rect.top()).floor() as u32;
        let x1 = (source(visible.right() - self.rect.left()).ceil() as u32).min(w);
        let y1 = (source(visible.bottom() - self.rect.top()).ceil() as u32).min(h);
        if x >= x1 || y >= y1 {
            return None;
        }
        let fit =
            |cw: u32, ch: u32| cw.max(ch) <= 4096 && u64::from(cw) * u64::from(ch) <= 4_194_304;
        for pad in [64, 0] {
            let left = x.saturating_sub(pad);
            let top = y.saturating_sub(pad);
            let width = (x1 + pad).min(w) - left;
            let height = (y1 + pad).min(h) - top;
            if fit(width, height) {
                return Some(Crop(left, top, width, height));
            }
        }
        None
    }

    pub(super) fn crop(&self, Crop(x, y, w, h): Crop) -> Bounds<Pixels> {
        let p = |n: u32| px(n as f32 * self.scale);
        Bounds::new(self.rect.origin + point(p(x), p(y)), size(p(w), p(h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn port() -> Bounds<Pixels> {
        Bounds::new(point(px(30.), px(20.)), size(px(520.), px(320.)))
    }
    #[test]
    fn synchronized_pan_keeps_aspect_ratio_and_reaches_both_edges() {
        let mut v = View::default();
        v.step(4);
        let left = v.layout(port(), 1.5, (3840, 2160));
        v.pan(point(px(-10000.), px(-10000.)), left.metrics);
        for (w, h) in [(3840, 2160), (1800, 2000)] {
            let l = v.layout(port(), 1.5, (w, h));
            assert!(
                (f32::from(l.rect.size.width) / f32::from(l.rect.size.height)
                    - w as f32 / h as f32)
                    .abs()
                    < 0.001
            );
            assert!((l.rect.right() - port().right()).abs() < px(0.01));
            assert!((l.rect.bottom() - port().bottom()).abs() < px(0.01));
            let r = l.visible(port(), (w, h)).unwrap();
            assert_eq!((r.0 + r.2, r.1 + r.3), (w, h));
            assert!(l.crop(r).contains(&port().center()));
        }
        v.step(0);
        assert_eq!(v.travel, [0.5; 2]);
        assert_eq!(v.zoom, 1.);
    }
    #[test]
    fn decoded_regions_are_bounded_and_identical_when_switching() {
        for dims in [(4096, 4096), (32767, 150), (112, 32767), (1, 1)] {
            let mut v = View::default();
            for _ in 0..18 {
                let a = v.layout(port(), 1.25, dims);
                let b = v.layout(port(), 1.25, dims);
                assert_eq!(a.rect, b.rect);
                let crop = a.visible(port(), dims);
                assert_eq!(crop, b.visible(port(), dims));
                if let Some(Crop(x, y, w, h)) = crop {
                    assert!(w * h <= 4_194_304 && w.max(h) <= 4096);
                    assert!(w + x <= dims.0 && h + y <= dims.1);
                }
                v.step(1);
            }
        }
    }

    #[test]
    fn locating_a_change_shows_its_pixel_across_resize_overlay_and_dpi() {
        let wide = Bounds::new(point(px(15.), px(30.)), size(px(960.), px(480.)));
        for dims in [(32767, 512), (512, 32767), (4096, 4096), (96, 80)] {
            let mut view = View::default();
            let metrics = view.layout(port(), 1.25, dims).metrics;
            for [x, y] in [[0, 0], [dims.0 - 1, dims.1 - 1], [dims.0 / 2, dims.1 / 3]] {
                view.reveal([x, y], metrics, true);
                assert!((1.0..=256.).contains(&view.zoom));
                for (bounds, dpi) in [(port(), 1.25), (wide, 2.), (port(), 1.)] {
                    let layout = view.layout(bounds, dpi, dims);
                    let marker = Crop(x, y, 1, 1);
                    assert!(bounds.contains(&layout.crop(marker).center()));
                    assert!(layout.visible(bounds, dims).unwrap().contains(marker));
                }
            }
        }
    }

    #[test]
    fn dragging_after_navigation_continues_from_target_and_preserves_manual_zoom() {
        let dims = (4096, 4096);
        let mut view = View::default();
        let metrics = view.layout(port(), 1., dims).metrics;
        view.reveal([3110, 2010], metrics, true);
        view.step(-1);
        let zoom = view.zoom;
        view.reveal([510, 680], metrics, false);
        assert_eq!(view.zoom, zoom);
        let before = view.layout(port(), 1., dims);
        view.pan(point(px(-20.), px(10.)), before.metrics);
        let after = view.layout(port(), 1., dims);
        assert!((after.rect.left() - before.rect.left() + px(20.)).abs() < px(0.01));
        assert!((after.rect.top() - before.rect.top() - px(10.)).abs() < px(0.01));
        assert!(view.target.is_none());
        view.step(0);
        assert_eq!(view.zoom, 1.);
    }
}
