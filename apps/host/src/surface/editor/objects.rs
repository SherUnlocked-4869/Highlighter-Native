use super::*;

#[derive(Clone, Copy, PartialEq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Style {
    pub grid: crate::settings::watermark::Grid,
    pub color: u32,
    pub width: i32,
    pub fill: u8,
    pub dash: u8,
    pub radius: i32,
    pub start_head: bool,
    pub end_head: bool,
    pub alpha: u8,
    pub bold: bool,
    pub dpi: i32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            grid: Default::default(),
            color: 0x303bff,
            width: 4,
            fill: 0,
            dash: 0,
            radius: 0,
            start_head: false,
            end_head: true,
            alpha: 28,
            bold: false,
            dpi: 96,
        }
    }
}

impl Tool {
    fn style_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Box => "CaptureStyle.Rect",
            Self::Ellipse => "CaptureStyle.Ellipse",
            Self::Arrow => "CaptureStyle.Arrow",
            Self::Line => "CaptureStyle.Line",
            Self::Pen => "CaptureStyle.Pen",
            Self::Highlight => "CaptureStyle.Highlight",
            Self::Text => "CaptureStyle.Text",
            Self::Serial => "CaptureStyle.Serial",
            Self::Mosaic => "CaptureStyle.Blur",
            _ => return None,
        })
    }
}

impl Style {
    // Only explicit user changes are persisted. No drawing coordinates,
    // selection contents or text are part of this fixed-size record.
    pub(super) fn load(tool: Tool) -> Self {
        let mut style = Self::default();
        if tool == Tool::Highlight {
            style.color = 0x00ccff;
        }
        if tool == Tool::Watermark {
            style.color = 0xffffff;
        }
        let Some(key) = tool.style_key() else {
            return style;
        };
        let Ok(Some(record)) = crate::preferences::binary(key, 10) else {
            return style;
        };
        if let [1, r, g, b, width, fill, dash, radius, flags, alpha] = record[..] {
            style.color = u32::from_le_bytes([r, g, b, 0]);
            if matches!(width, 2 | 4 | 8) {
                style.width = width.into();
            }
            if fill <= 2 {
                style.fill = fill;
            }
            if dash <= 2 {
                style.dash = dash;
            }
            if matches!(radius, 0 | 4 | 8) {
                style.radius = radius.into();
            }
            style.start_head = flags & 1 != 0;
            style.end_head = flags & 2 != 0;
            style.bold = flags & 4 != 0;
            if matches!(alpha, 18 | 28 | 45) {
                style.alpha = alpha;
            }
        }
        style
    }
    fn store(self, tool: Tool) {
        let Some(key) = tool.style_key() else {
            return;
        };
        let [r, g, b, _] = self.color.to_le_bytes();
        let flags =
            (self.start_head as u8) | ((self.end_head as u8) << 1) | ((self.bold as u8) << 2);
        crate::preferences::set_binary(
            key,
            &[
                1,
                r,
                g,
                b,
                self.width as u8,
                self.fill,
                self.dash,
                self.radius as u8,
                flags,
                self.alpha,
            ],
        );
    }
    pub(super) fn scaled(self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    pub(super) fn text_size(self) -> i32 {
        self.scaled(self.width * 5).max(14)
    }
    pub(super) fn serial_radius(self) -> i32 {
        self.scaled(self.width * 3).max(12)
    }
    pub(super) fn thickness(self, tool: Tool) -> i32 {
        match tool {
            Tool::Highlight => self.scaled(self.width * 4).max(14),
            Tool::Mosaic => self.scaled(self.width * 6).max(18),
            _ => self.scaled(self.width).max(1),
        }
    }
    pub(super) fn active(self, p: Parameter) -> bool {
        use Parameter::*;
        match p {
            Fill(v) => self.fill == v,
            Dash(v) => self.dash == v,
            Radius(v) => self.radius == v,
            Alpha(v) => self.alpha == v,
            StartHead => self.start_head,
            EndHead => self.end_head,
            Bold => self.bold,
        }
    }
    fn apply(&mut self, action: Action, displayed: Style) {
        use Parameter::*;
        match action {
            Action::Color(c) => self.color = c,
            Action::Width(w) if matches!(w, 2 | 4 | 8) => self.width = w,
            Action::Param(p) => match p {
                Fill(v) => self.fill = v,
                Dash(v) => self.dash = v,
                Radius(v) => self.radius = v,
                Alpha(v) => self.alpha = v,
                StartHead => self.start_head = !displayed.start_head,
                EndHead => self.end_head = !displayed.end_head,
                Bold => self.bold = !displayed.bold,
            },
            _ => {}
        }
    }
}

#[derive(Clone, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shape {
    pub tool: Tool,
    // Patterned privacy blocks remain solid masks for hit testing, lenses,
    // subsequent OCR and flattening. No mask can enter editable history.
    #[serde(skip)]
    pub privacy: bool,
    pub style: Style,
    #[serde(with = "super::layers::path")]
    pub path: Rc<Vec<Pt>>,
    #[serde(with = "super::layers::Bounds")]
    pub base: Area,
    #[serde(with = "super::layers::Bounds")]
    pub rect: Area,
    #[serde(with = "super::layers::text")]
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
    pub(super) fn point_cost(&self) -> usize {
        match self.tool {
            Tool::Text | Tool::Serial | Tool::Watermark => 0,
            _ => self.path.len(),
        }
    }

    pub(super) fn new(tool: Tool, style: Style, p: Pt) -> Self {
        Self {
            tool,
            privacy: false,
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
        let tolerance = self.style.thickness(self.tool) / 2 + 5;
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

pub(super) fn grips(r: Area) -> impl Iterator<Item = (Pt, Pt)> {
    HANDLE_DIRECTIONS.into_iter().map(move |(x, y)| {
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
    pub(super) fn drawing_style(&self) -> Style {
        Style {
            dpi: self.strip_dpi.clamp(96, 768),
            ..self.style
        }
    }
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
            if !done && drag.preview.lens == Some((x, y)) {
                return false;
            }
            drag.preview.lens = Some((x, y));
        } else {
            let next = Area { x, y, w, h };
            if !done && drag.preview.rect == next {
                return false;
            }
            drag.preview.rect = next;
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
        let displayed = self.current().map_or(self.style, |item| item.style);
        if matches!(
            action,
            Action::Color(_) | Action::Width(_) | Action::Param(_)
        ) {
            let tool = self.current().map_or(self.tool, |item| item.tool);
            let mut memory = if tool == self.tool {
                self.style
            } else {
                Style::load(tool)
            };
            memory.apply(action, displayed);
            memory.store(tool);
            if self.tool == tool {
                self.style = memory;
            }
            if let Some(item) = self.draft.as_mut().or(self.watermark.as_mut()) {
                item.style.apply(action, displayed);
            }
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
            Action::Color(_) | Action::Width(_) | Action::Param(_) => {
                let mut item = self.items[i].clone();
                item.style.apply(action, displayed);
                if item.tool == Tool::Serial && item.style.width != displayed.width {
                    let radius = item.style.serial_radius();
                    item.rect.x += item.rect.w / 2 - radius;
                    item.rect.y += item.rect.h / 2 - radius;
                    item.rect.w = radius * 2 + 1;
                    item.rect.h = radius * 2 + 1;
                }
                if item.style != self.items[i].style {
                    self.commit(Edit::Replace(i, item));
                }
            }
            _ => {}
        }
    }
}

impl Canvas {
    pub(in crate::surface) fn modify_annotation(&mut self, action: Action) {
        self.editor.modify(action);
        if matches!(action, Action::Width(_) | Action::Param(Parameter::Bold)) {
            self.measure_label();
        }
    }
    pub(in crate::surface) fn step_width(&mut self, hwnd: HWND, delta: i16) {
        let e = &mut self.editor;
        if self.pinned
            || !self.editing
            || e.sampling.is_some()
            || e.composing
            || e.drag.is_some()
            || e.pressed.is_some()
            || e.adjusting.is_some()
            || e.placing.is_some()
            || self.output_panel.is_some()
            || self.anchor.is_some()
            || (e.current().is_none() && e.tool.style_key().is_none())
            || (e.direct_toolbar() && e.current().is_some_and(|v| v.tool == Tool::Mask))
        {
            return;
        }
        e.width_wheel += delta as i32;
        let steps = e.width_wheel / (WHEEL_DELTA as i32);
        e.width_wheel %= WHEEL_DELTA as i32;
        let old = e.current().map_or(e.style, |v| v.style).width;
        let index = match old {
            2 => 0,
            8 => 2,
            _ => 1,
        };
        let width = [2, 4, 8][(index + steps).clamp(0, 2) as usize];
        if width != old {
            if e.draft.is_some() {
                self.modify_annotation(Action::Width(width));
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            } else {
                self.edit_command(hwnd, Action::Width(width));
            }
        }
    }
}

#[test]
fn editor_grips_follow_the_inclusive_object_border() {
    let area = Area { x: 7, y: 9, w: 12, h: 15 };
    let points: Vec<_> = grips(area).map(|(_, p)| p).collect();
    assert_eq!(points, [(7, 9), (12, 9), (18, 9), (7, 16), (18, 16),
                       (7, 23), (12, 23), (18, 23)]);
}
