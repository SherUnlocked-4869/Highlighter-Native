//! Store the reading position in source pixels. Only pointer input and the
//! final GPUI draw calls cross the logical/physical pixel boundary.
use super::*;

pub(in crate::review) struct Viewport {
    pub dim: [u32; 2],
    pub zoom: i32,
    pub origin: [f32; 2],
    pub area: Bounds<Pixels>,
    pub dpi: f32,
    pending: Option<[i32; 4]>,
    before_overview: Option<[f32; 2]>,
}

impl Viewport {
    pub fn new(dim: [u32; 2], resume: Option<ReadingPosition>) -> Self {
        Self::restored(
            dim,
            resume.map_or(0, |r| r.zoom),
            resume.map_or([0.; 2], |r| r.origin),
        )
    }

    // A hidden editor can wake on a different display and at a new pin
    // position. Delay clamping until the new pane's actual bounds are known.
    pub fn restored(dim: [u32; 2], zoom: i32, origin: [f32; 2]) -> Self {
        Self {
            dim,
            zoom: if (-1..=400).contains(&zoom) { zoom } else { 0 },
            origin: origin.map(|v| if v.is_finite() { v.max(0.) } else { 0. }),
            area: Bounds::default(),
            dpi: 1.,
            pending: None,
            before_overview: None,
        }
    }

    pub fn extent(&self) -> [f32; 2] {
        [self.area.size.width, self.area.size.height].map(|v| (f32::from(v) * self.dpi).round())
    }

    pub fn scale(&self) -> f32 {
        let [w, h] = self.extent();
        let fit = w.max(1.) / self.dim[0] as f32;
        match self.zoom {
            -1 => fit.min(h.max(1.) / self.dim[1] as f32).min(1.),
            0 => fit.min(4.),
            n => n as f32 / 100.,
        }
    }

    pub fn percent(&self) -> String {
        let value = self.scale() * 100.;
        if value < 0.01 {
            "<0.01%".into()
        } else if value < 1. {
            format!("{value:.2}%")
        } else if value != 100. && (99.5..100.5).contains(&value) {
            format!("{value:.1}%")
        } else {
            format!("{value:.0}%")
        }
    }

    // Preserve the page center across resize/DPI changes. An edge at the
    // beginning of a long document stays pinned to the beginning.
    pub fn resize(&mut self, area: Bounds<Pixels>, dpi: f32) {
        let old = self.extent();
        let prior = self.source(old.map(|v| v * 0.5));
        let pinned = self.origin.map(|v| v == 0.);
        self.area = area;
        self.dpi = dpi;
        let size = self.extent();
        if old != size && old[0] > 0. && old[1] > 0. {
            let factor = self.scale();
            for i in 0..2 {
                if !pinned[i] {
                    self.origin[i] = prior[i] - size[i] * 0.5 / factor;
                }
            }
        }
        self.pan(self.origin);
        if let Some(bounds) = self.pending.take() {
            self.reveal(bounds);
        }
    }

    pub fn limit(&self) -> [f32; 2] {
        let area = self.extent();
        let scale = self.scale();
        std::array::from_fn(|i| {
            if (self.dim[i] as f32 * scale).round() <= area[i] {
                0.
            } else {
                (self.dim[i] as f32 - area[i] / scale).max(0.)
            }
        })
    }

    pub fn pan(&mut self, to: [f32; 2]) -> bool {
        let limit = self.limit();
        let next = std::array::from_fn(|i| to[i].clamp(0., limit[i]));
        let changed = self.origin != next;
        self.origin = next;
        changed
    }

    fn margin(&self, axis: usize) -> f32 {
        ((self.extent()[axis] - self.dim[axis] as f32 * self.scale()) * 0.5)
            .max(0.)
            .floor()
    }

    pub fn local(&self, pos: Point<Pixels>) -> [f32; 2] {
        let offset = pos - self.area.origin;
        [
            f32::from(offset.x) * self.dpi,
            f32::from(offset.y) * self.dpi,
        ]
    }

    pub fn source(&self, pos: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| self.origin[i] + (pos[i] - self.margin(i)) / self.scale())
    }

    pub fn rect(&self, [x, y, w, h]: [f32; 4]) -> Bounds<Pixels> {
        let scale = self.scale();
        let at = |i: usize, n: f32| (self.margin(i) + (n - self.origin[i]) * scale).round();
        let l = at(0, x);
        let t = at(1, y);
        let dip = |v: f32| px(v / self.dpi);
        Bounds::new(
            self.area.origin + point(dip(l), dip(t)),
            size(
                dip((at(0, x + w) - l).max(1.)),
                dip((at(1, y + h) - t).max(1.)),
            ),
        )
    }

    pub fn magnify(&mut self, action: Zoom, anchor: Option<[f32; 2]>) {
        if matches!(action, Zoom::Step(delta) if delta < 0 && self.scale() <= 0.01) {
            return;
        }
        let restore = self.zoom == -1 && anchor.is_none();
        let anchor = anchor.unwrap_or_else(|| self.extent().map(|v| v * 0.5));
        let source = if restore {
            self.before_overview.unwrap_or_else(|| self.source(anchor))
        } else {
            self.source(anchor)
        };
        if matches!(action, Zoom::Set(-1)) && self.zoom != -1 {
            self.before_overview = Some(source);
        }
        let current = (self.scale() * 100.).round() as i32;
        self.zoom = match action {
            Zoom::Set(percent) => percent,
            Zoom::Step(delta) => (current + delta * (current / 8).max(1)).clamp(1, 400),
        };
        self.pan(std::array::from_fn(|i| {
            source[i] - (anchor[i] - self.margin(i)) / self.scale()
        }));
    }

    pub fn reveal(&mut self, bounds: [i32; 4]) {
        if bounds[2] <= 0 || bounds[3] <= 0 {
            return;
        }
        if self.extent().contains(&0.) {
            self.pending = Some(bounds);
            return;
        }
        let page = self.extent().map(|v| v / self.scale());
        let [x, y, w, h] = bounds.map(|v| v as f32);
        if self.zoom == -1 {
            self.before_overview = Some([x + w * 0.5, y + h * 0.5]);
        }
        let left = if w > page[0] {
            x
        } else {
            (x + w * 0.5) - page[0] * 0.5
        };
        let top = y - (page[1] * 0.22).min((page[1] - h).max(0.) * 0.5);
        self.pan([left, top]);
    }

    pub fn clicked(&mut self, items: &[Row], pos: [f32; 2]) -> Option<usize> {
        let [a, b] = self.source(pos);
        let id = items
            .iter()
            .filter(|row| {
                let [x, y, w, h] = row.bounds.map(|v| v as f32);
                (x..x + w).contains(&a) && (y..y + h).contains(&b)
            })
            .min_by_key(|r| i64::from(r.bounds[2]) * i64::from(r.bounds[3]))
            .map(|r| r.id);
        if self.zoom == -1 && id.is_some() {
            self.before_overview = Some([a, b]);
        }
        id
    }

    pub fn nearest(&self, items: &[Row]) -> Option<usize> {
        let limit = self.limit();
        let axis = usize::from(limit[1] > 0.);
        let page = self.extent().map(|v| v / self.scale());
        let start = self.origin[axis];
        let edge = if start <= 0. {
            0.
        } else if start >= limit[axis] {
            1.
        } else {
            0.22
        };
        let anchor = start + page[axis] * edge;
        items
            .iter()
            .filter(|row| {
                let b = row.bounds.map(|v| v as f32);
                (0..2).all(|i| {
                    b[i + 2] > 0.
                        && b[i] < self.origin[i] + page[i]
                        && b[i] + b[i + 2] > self.origin[i]
                })
            })
            .min_by(|a, b| {
                let distance = |row: &Row| {
                    let from = row.bounds[axis] as f32;
                    let to = from + row.bounds[axis + 2] as f32;
                    (from - anchor).max(anchor - to).max(0.)
                };
                distance(a).total_cmp(&distance(b))
            })
            .map(|row| row.id)
    }
}
