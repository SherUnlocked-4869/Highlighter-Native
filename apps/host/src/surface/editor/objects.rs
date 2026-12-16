use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Style {
    pub color: u32,
    pub width: i32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            color: 0x303bff,
            width: 4,
        }
    }
}

#[derive(Clone)]
pub(super) struct Shape {
    pub tool: Tool,
    pub style: Style,
    pub path: Rc<Vec<Pt>>,
    pub base: Area,
    pub rect: Area,
    pub text: Vec<u16>,
    pub lens: Option<Pt>,
}

pub(super) fn dot((x, y): Pt) -> Area {
    Area { x, y, w: 1, h: 1 }
}
pub(super) fn include(r: Area, (x, y): Pt) -> Area {
    Area {
        x: x.min(r.x),
        y: y.min(r.y),
        w: (x + 1).max(r.x + r.w) - x.min(r.x),
        h: (y + 1).max(r.y + r.h) - y.min(r.y),
    }
}

fn contains(a: Area, (x, y): Pt, pad: i32) -> bool {
    (a.x - pad..a.x + a.w + pad).contains(&x) && (a.y - pad..a.y + a.h + pad).contains(&y)
}

fn near(p: Pt, a: Pt, b: Pt, tolerance: i32) -> bool {
    let (x, y) = ((p.0 - a.0) as f64, (p.1 - a.1) as f64);
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1.)).clamp(0., 1.);
    (x - dx * t).hypot(y - dy * t) <= tolerance as f64
}

impl Shape {
    pub(super) fn new(tool: Tool, style: Style, p: Pt) -> Self {
        Self {
            tool,
            style,
            path: Rc::new(vec![p, p]),
            base: dot(p),
            rect: dot(p),
            text: Vec::new(),
            lens: None,
        }
    }

    pub(super) fn point(&self, (x, y): Pt) -> Pt {
        let map = |n: i32, start: i32, span: i32, at: i32, size: i32| {
            at + ((n - start) as i64 * (size - 1) as i64 / i64::from((span - 1).max(1))) as i32
        };
        (
            map(x, self.base.x, self.base.w, self.rect.x, self.rect.w),
            map(y, self.base.y, self.base.h, self.rect.y, self.rect.h),
        )
    }

    pub(super) fn lens_rect(&self, crop: Area) -> Area {
        let r = self.rect;
        let w = (r.w * 2).min(crop.w);
        let h = (r.h * 2).min(crop.h);
        let (x, y) = self.lens.unwrap_or_else(|| {
            let x = if r.x + r.w + 16 + w <= crop.x + crop.w {
                r.x + r.w + 16
            } else {
                r.x - 16 - w
            };
            (x, r.y + (r.h - h) / 2)
        });
        Area {
            x: x.clamp(crop.x, crop.x + crop.w - w),
            y: y.clamp(crop.y, crop.y + crop.h - h),
            w,
            h,
        }
    }

    fn hit(&self, p: Pt) -> bool {
        let tolerance = match self.tool {
            Tool::Highlight | Tool::Mosaic => self.style.width * 2 + 3,
            _ => self.style.width / 2 + 5,
        };
        if !contains(self.rect, p, tolerance) {
            return false;
        }
        match self.tool {
            Tool::Line | Tool::Arrow | Tool::Pen | Tool::Highlight | Tool::Mosaic => self
                .path
                .windows(2)
                .any(|pair| near(p, self.point(pair[0]), self.point(pair[1]), tolerance)),
            Tool::Watermark => false,
            _ => true,
        }
    }
}

const GRIPS: [Pt; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];
pub(super) fn grips(r: Area) -> impl Iterator<Item = (Pt, Pt)> {
    GRIPS.into_iter().map(move |(x, y)| {
        (
            (x, y),
            (r.x + (x + 1) * (r.w - 1) / 2, r.y + (y + 1) * (r.h - 1) / 2),
        )
    })
}

pub(super) struct Drag {
    press: Pt,
    side: Pt,
    lens: bool,
    pub preview: Shape,
}

impl Editor {
    pub(super) fn current(&self) -> Option<&Shape> {
        self.items.get(self.selected?)
    }

    pub(super) fn visible(&self, i: usize) -> &Shape {
        if self.selected == Some(i)
            && let Some(drag) = &self.drag
        {
            return &drag.preview;
        }
        &self.items[i]
    }

    pub(in crate::surface) fn select(&mut self, p: Pt, crop: Area) -> bool {
        self.last_nudge = None;
        let mut side = (0, 0);
        let mut lens = false;
        let grip = self.current().and_then(|item| {
            grips(item.rect).find(|(_, q)| (p.0 - q.0).abs() <= 5 && (p.1 - q.1).abs() <= 5)
        });
        if let Some((s, _)) = grip {
            side = s;
        } else {
            self.selected = self
                .items
                .iter()
                .rposition(|item| item.tool == Tool::Mask && item.hit(p))
                .or_else(|| {
                    self.items.iter().rposition(|item| {
                        if item.tool == Tool::Lens && contains(item.lens_rect(crop), p, 0) {
                            lens = true;
                            true
                        } else {
                            item.hit(p)
                        }
                    })
                })
                .or_else(|| {
                    self.items
                        .iter()
                        .rposition(|item| item.tool == Tool::Watermark && contains(item.rect, p, 0))
                });
        }
        let Some(preview) = self.current().cloned() else {
            return false;
        };
        self.drag = Some(Drag {
            press: p,
            side,
            lens,
            preview,
        });
        true
    }

    pub(in crate::surface) fn moving(&self) -> bool {
        self.drag.is_some()
    }

    pub(in crate::surface) fn track(&mut self, p: Pt, crop: Area, done: bool) -> bool {
        let (Some(i), Some(drag)) = (self.selected, self.drag.as_mut()) else {
            return false;
        };
        let original = &self.items[i];
        let r = if drag.lens {
            original.lens_rect(crop)
        } else {
            original.rect
        };
        let axis = |start: i32, len: i32, delta: i32, side: i32, low: i32, extent: i32| {
            let high = low + extent;
            let end = start + len;
            if side < 0 {
                let left = (start + delta).clamp(low, (end - 1).max(low));
                (left, (end - left).max(1))
            } else if side > 0 {
                (start, (len + delta).clamp(1, (high - start).max(1)))
            } else {
                ((start + delta).clamp(low, (high - len).max(low)), len)
            }
        };
        let (x, w) = axis(r.x, r.w, p.0 - drag.press.0, drag.side.0, crop.x, crop.w);
        let (y, h) = axis(r.y, r.h, p.1 - drag.press.1, drag.side.1, crop.y, crop.h);
        if drag.lens {
            drag.preview.lens = Some((x, y));
        } else {
            drag.preview.rect = Area { x, y, w, h };
        }
        if done {
            let drag = self.drag.take().unwrap();
            if p != drag.press
                && (drag.preview.rect != original.rect || drag.preview.lens != original.lens)
            {
                self.commit(Edit::Replace(i, drag.preview));
            }
        }
        true
    }

    pub(in crate::surface) fn modify(&mut self, action: Action) {
        match action {
            Action::Color(color) => {
                self.style.color = color;
                if let Some(item) = &mut self.watermark {
                    item.style.color = color;
                }
            }
            Action::Width(width) => self.style.width = width,
            _ => {}
        }
        let Some(i) = self.selected else { return };
        match action {
            Action::Delete => {
                self.commit(Edit::Remove(i));
            }
            Action::Layer(delta) => {
                let to = i
                    .saturating_add_signed(delta as isize)
                    .min(self.items.len() - 1);
                if to != i {
                    self.commit(Edit::Layer(i, to));
                }
            }
            Action::Color(_) | Action::Width(_) => {
                let mut item = self.items[i].clone();
                if matches!(action, Action::Color(_)) {
                    item.style.color = self.style.color;
                } else {
                    item.style.width = self.style.width;
                }
                if item.style != self.items[i].style {
                    self.commit(Edit::Replace(i, item));
                }
            }
            _ => {}
        }
    }
}
