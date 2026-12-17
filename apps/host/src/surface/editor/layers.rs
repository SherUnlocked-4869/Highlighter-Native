//! A history revision stores only the visible object stack in source pixels.
//! The image, its identity and the revision lifetime belong to the gallery.
use super::super::gallery::MAX_LAYERS as LIMIT;
use super::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;

const VERSION: u8 = 1;
const INVALID: &str = "无法保存标注，请另存图片";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layers<'a> {
    version: u8,
    size: Pt,
    output: output_style::Style,
    serial: u32,
    items: Cow<'a, [Shape]>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Area", deny_unknown_fields)]
pub(super) struct Bounds {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

pub(super) mod path {
    use super::*;

    pub fn serialize<S: Serializer>(points: &[Pt], out: S) -> Result<S::Ok, S::Error> {
        points.serialize(out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Rc<Vec<Pt>>, D::Error> {
        Vec::deserialize(input).map(Rc::new)
    }
}

pub(super) mod text {
    use super::*;

    pub fn serialize<S: Serializer>(units: &[u16], out: S) -> Result<S::Ok, S::Error> {
        let value = String::from_utf16(units).map_err(serde::ser::Error::custom)?;
        out.serialize_str(&value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<u16>, D::Error> {
        let value = String::deserialize(input)?;
        // Dated watermarks append yyyyMMddHHmmss after the editable text.
        if value.encode_utf16().count() > MAX_TEXT + 14 {
            return Err(serde::de::Error::custom("annotation text too long"));
        }
        Ok(value.encode_utf16().collect())
    }
}

fn inside(r: Area, crop: Area, margin: i32) -> bool {
    let axis = |start: i32, length: i32, limit: i32| {
        start >= -margin
            && length > 0
            && start
                .checked_add(length)
                .is_some_and(|end| end <= limit + margin)
    };
    axis(r.x, r.w, crop.w) && axis(r.y, r.h, crop.h)
}

impl Shape {
    fn valid_layer(&self, crop: Area, serial: u32) -> bool {
        let s = self.style;
        if matches!(self.tool, Tool::Select | Tool::Mask | Tool::Mosaic)
            || s.color > 0xffffff
            || !matches!(s.width, 2 | 4 | 8)
            || !matches!(s.radius, 0 | 4 | 8)
            || s.fill > 2
            || s.dash > 2
            || !(5..=100).contains(&s.alpha)
            || !(96..=768).contains(&s.dpi)
            || !(5..=100).contains(&s.grid.spacing)
            || !(8..=200).contains(&s.grid.font_size)
            || !(-180..=180).contains(&s.grid.rotation)
        {
            return false;
        }
        // Serial circles can straddle an edge even with their center inside.
        let margin = if self.tool == Tool::Serial { 512 } else { 0 };
        let point = |&(x, y): &Pt| (0..crop.w).contains(&x) && (0..crop.h).contains(&y);
        if !inside(self.rect, crop, margin)
            || self
                .lens
                .as_ref()
                .is_some_and(|p| self.tool != Tool::Lens || !point(p))
            || self.path.len() < 2
            || (!self.tool.brush() && self.path.len() != 2)
            || self.text.iter().any(|u| *u < 32 || *u == 127)
        {
            return false;
        }
        if self.tool == Tool::Text {
            // Text measurement updates the base extent but keeps the initial
            // anchor (default 6,6) even if the user subsequently moves it.
            let a = self.base;
            return !self.text.is_empty()
                && self.text.len() <= MAX_TEXT
                && (0..=crop.w.max(6)).contains(&a.x)
                && (0..=crop.h.max(6)).contains(&a.y)
                && (1..=512 * MAX_TEXT as i32).contains(&a.w)
                && (1..=1024).contains(&a.h)
                && self.path.iter().all(|p| *p == (a.x, a.y));
        }
        // A moved or resized path must keep its original bounds. Recomputing
        // them also prevents an out-of-range projection in Shape::point.
        if !self.path.iter().all(point)
            || self
                .path
                .iter()
                .copied()
                .fold(objects::dot(self.path[0]), objects::include)
                != self.base
        {
            return false;
        }
        match self.tool {
            Tool::Serial => {
                !self.text.is_empty()
                    && self.text.len() <= 10
                    && self.text.iter().all(|u| (48..=57).contains(u))
                    && String::from_utf16_lossy(&self.text)
                        .parse::<u32>()
                        .is_ok_and(|n| n > 0 && n <= serial)
            }
            Tool::Watermark => !self.text.is_empty() && self.text.len() <= MAX_TEXT + 14,
            _ => self.text.is_empty(),
        }
    }
}

impl Layers<'_> {
    fn dimensions(&self, crop: Area) -> Option<(u32, u32)> {
        if self.version != VERSION
            || crop.x != 0
            || crop.y != 0
            || crop.w <= 0
            || crop.h <= 0
            || i64::from(crop.w) * i64::from(crop.h) > 33_554_432
            || self.size != (crop.w, crop.h)
            || self.items.len() > MAX_EDITS
            || self.items.iter().map(Shape::point_cost).sum::<usize>() > MAX_POINTS
            || !self.output.valid_for_history()
            || !self
                .items
                .iter()
                .all(|item| item.valid_layer(crop, self.serial))
        {
            return None;
        }
        let plan = self.output.plan(crop);
        (!plan.overflow).then_some((plan.w as u32, plan.h as u32))
    }
}

impl Editor {
    // Local dirty check only. Undo depth can remain constant while a user
    // nudges an object or replaces a redo branch. Ignore focus and selection.
    pub(in crate::surface) fn content_key(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut state = DefaultHasher::new();
        self.output.hash(&mut state);
        for item in self.items.iter().chain(self.watermark.iter()) {
            item.hash(&mut state);
        }
        state.finish()
    }

    pub(in crate::surface) fn history_layers(
        &self,
        crop: Area,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        if self.busy() || self.composing {
            return Err(INVALID);
        }
        // Redactions must stay baked in. Likewise, never persist the hidden
        // part of a text label that the editor warned would be clipped.
        if self.items.iter().any(|item| {
            matches!(item.tool, Tool::Mask | Tool::Mosaic)
                || (item.tool == Tool::Text && !inside(item.rect, crop, 0))
        }) {
            return Ok(None);
        }
        let mut items = Cow::Borrowed(self.items.as_slice());
        if let Some(watermark) = &self.watermark {
            items.to_mut().push(watermark.clone());
        }
        if items.is_empty() && !self.output.enabled {
            return Ok(None);
        }
        let layers = Layers {
            version: VERSION,
            size: (crop.w, crop.h),
            output: self.output,
            serial: self.next_serial,
            items,
        };
        layers.dimensions(crop).ok_or(INVALID)?;
        let bytes = serde_json::to_vec(&layers).map_err(|_| INVALID)?;
        if bytes.len() > LIMIT {
            return Err(INVALID);
        }
        Ok(Some(bytes))
    }

    pub(in crate::surface) fn restore_layers(
        &mut self,
        bytes: &[u8],
        crop: Area,
        output: (u32, u32),
    ) -> bool {
        if bytes.len() > LIMIT || self.busy() || self.composing {
            return false;
        }
        let Ok(layers) = serde_json::from_slice::<Layers<'_>>(bytes) else {
            return false;
        };
        if layers.dimensions(crop) != Some(output) {
            return false;
        }
        // A revision is a new baseline. Keep the current monitor and window
        // state, never inherit the previous session's selection or undo list.
        self.pick(Tool::Select);
        self.undo.clear();
        self.redo.clear();
        self.cursor = 0;
        self.items = layers.items.into_owned();
        self.points = self.items.iter().map(Shape::point_cost).sum();
        self.next_serial = layers.serial;
        self.output = layers.output;
        true
    }
}
