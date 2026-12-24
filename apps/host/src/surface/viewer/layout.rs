use super::*;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) dpi: i32,
    pub(super) size: Pt,
    pub(super) first: Area,
    pub(super) second: Option<Area>,
}

impl Layout {
    pub(super) fn new(size: Pt, dpi: i32, pair: bool, footer: i32) -> Self {
        let (w, h) = size;
        let px = |d| (d * dpi + 48) / 96;
        let gap = px(12).min((w / 6).max(0));
        let width = if pair { (w - 3 * gap) / 2 } else { w - 2 * gap };
        let first = Area {
            x: gap,
            y: px(38),
            w: width.max(1),
            h: (h - px(38 + footer)).max(1),
        };
        let second = pair.then_some(Area {
            x: first.x + gap + width,
            ..first
        });
        Self {
            dpi,
            size,
            first,
            second,
        }
    }
    pub(super) fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }
    pub(super) fn center_offset(self, p: Pt) -> Option<Pt> {
        [Some(self.first), self.second]
            .into_iter()
            .flatten()
            .find(|r| inside(*r, p))
            .map(|r| (p.0 - r.x - r.w / 2, p.1 - r.y - r.h / 2))
    }
}

pub(super) fn inside(r: Area, (x, y): Pt) -> bool {
    (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
}

#[derive(Default)]
pub(super) struct Transform {
    scale: Option<f64>,
    pan: Pt,
    wheel: i32,
    drag: Option<Pt>,
}

impl Transform {
    pub(super) fn scale(&self, pane: Area, size: Pt) -> f64 {
        self.scale.unwrap_or_else(|| {
            (pane.w as f64 / size.0 as f64)
                .min(pane.h as f64 / size.1 as f64)
                .min(1.0)
        })
    }
    fn clamp(&mut self, pane: Area, size: Pt) {
        let scale = self.scale(pane, size);
        let limit = |n: i32, room: i32| (((n as f64 * scale).ceil() as i32 - room + 1) / 2).max(0);
        let dx = limit(size.0, pane.w);
        let dy = limit(size.1, pane.h);
        self.pan.0 = self.pan.0.clamp(-dx, dx);
        self.pan.1 = self.pan.1.clamp(-dy, dy);
    }
    pub(super) fn change(&mut self, layout: Layout, size: Pt, offset: Pt, delta: i32) {
        self.wheel += delta;
        let steps = self.wheel / WHEEL_DELTA as i32;
        self.wheel %= WHEEL_DELTA as i32;
        if steps == 0 {
            return;
        }
        let old = self.scale(layout.first, size);
        let min = Self::default().scale(layout.first, size);
        let scale = (old * 1.25f64.powi(steps)).clamp(min, 16.0);
        let move_by =
            |pivot: i32, d: i32| (pivot as f64 - (pivot - d) as f64 * scale / old).round() as i32;
        self.pan = (move_by(offset.0, self.pan.0), move_by(offset.1, self.pan.1));
        self.scale = (scale > min).then_some(scale);
        self.clamp(layout.first, size);
    }
    pub(super) fn press(&mut self, point: Option<Pt>) {
        self.drag = point;
    }
    pub(super) fn drag(&mut self, point: Pt, pane: Area, size: Pt) {
        if let Some(from) = self.drag {
            self.pan.0 += point.0 - from.0;
            self.pan.1 += point.1 - from.1;
            self.drag = Some(point);
            self.clamp(pane, size);
        }
    }
    pub(super) fn place(&mut self, pane: Area, size: Pt, source: Pt) -> Area {
        self.clamp(pane, size);
        let scale = self.scale(pane, size);
        let len = |n| ((n as f64 * scale).round() as i32).max(1);
        let (w, h) = (len(source.0), len(source.1));
        // A manually reselected smaller crop must not be dragged out of view.
        let limit = |d: i32, delta: i32| d.clamp(-(delta.abs() + 1) / 2, (delta.abs() + 1) / 2);
        Area {
            x: pane.x + (pane.w - w) / 2 + limit(self.pan.0, pane.w - w),
            y: pane.y + (pane.h - h) / 2 + limit(self.pan.1, pane.h - h),
            w,
            h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_panes_share_fit_zoom_and_pointer_anchor() {
        let l = Layout::new((1200, 800), 120, true, 46);
        let right = l.second.unwrap();
        let size = (3840, 2160);
        let mut view = Transform::default();
        let fit = view.place(l.first, size, size);
        assert_eq!(fit.w, l.first.w);
        let pivot = (right.x + right.w / 2 + 100, right.y + right.h / 2);
        let offset = l.center_offset(pivot).unwrap();
        assert_eq!(offset, (100, 0));
        view.change(l, size, offset, 60);
        assert_eq!(view.place(l.first, size, size), fit);
        view.change(l, size, offset, 60);
        assert_eq!(view.pan, (-25, 0));
        let a = view.place(l.first, size, size);
        let b = view.place(right, size, size);
        assert_eq!(a.x - l.first.x, b.x - right.x);
        assert_eq!((a.w, a.h, a.y), (b.w, b.h, b.y));
        view.change(l, size, offset, -120);
        assert_eq!(view.place(l.first, size, size), fit);
    }

    #[test]
    fn pan_clamped_on_resize_and_large_zoom() {
        let mut v = Transform::default();
        let l = Layout::new((680, 480), 96, true, 43);
        let size = (1920, 1080);
        v.change(l, size, (0, 0), 120 * 90);
        v.press(Some((14, 20)));
        v.drag((32000, -32000), l.first, size);
        assert_eq!(v.scale(l.first, size), 16.0);
        for src in [size, (1, 1), (40, 100)] {
            let dst = v.place(l.first, size, src);
            assert!(dst.x < l.first.x + l.first.w && dst.x + dst.w > l.first.x);
            assert!(dst.y < l.first.y + l.first.h && dst.y + dst.h > l.first.y);
        }
        v.change(l, size, (0, 0), -120 * 99);
        assert_eq!(v.pan, (0, 0));
    }
}
