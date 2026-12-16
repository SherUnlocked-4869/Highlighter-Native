//! Source pixels touched by the current annotation preview. The caller unions
//! the bounds before and after a move, including either position of a lens.
use super::*;

fn padded(r: Area, pad: i32) -> Area {
    Area {
        x: r.x - pad,
        y: r.y - pad,
        w: r.w + 2 * pad,
        h: r.h + 2 * pad,
    }
}

fn include_lens(mut damage: Area, lens: &Shape, crop: Area) -> Area {
    let r = padded(
        lens.lens_rect(crop),
        lens.style.thickness(Tool::Lens) / 2 + 2,
    );
    damage = objects::include(damage, (r.x, r.y));
    objects::include(damage, (r.x + r.w - 1, r.y + r.h - 1))
}

impl Editor {
    pub(in crate::surface) fn annotation_damage(&self, crop: Area) -> Option<Area> {
        let (item, drawing) = match (&self.draft, &self.drag) {
            (Some(item), None) => (item, true),
            (None, Some(drag)) => (&drag.preview, false),
            _ => return None,
        };
        let width = item.style.thickness(item.tool);
        // Include both the selected object's 9 px grips and round pen caps.
        let mut pad = (width / 2 + 3).max(5);
        let r = match item.tool {
            Tool::Select | Tool::Text | Tool::Serial | Tool::Watermark => return None,
            Tool::Pen | Tool::Highlight if drawing => {
                // Extending a freehand path leaves all earlier points fixed.
                let [.., a, b] = item.path.as_slice() else {
                    return None;
                };
                objects::include(objects::dot(item.point(*a)), item.point(*b))
            }
            Tool::Arrow => {
                pad = (width * 3).max(10) + 2;
                item.rect
            }
            // Moving or resizing transforms the whole stroke. Mosaic also
            // reanchors its sampling grid whenever the stroke bounds change.
            _ => item.rect,
        };
        let mut damage = padded(r, pad);
        if item.tool == Tool::Lens {
            damage = include_lens(damage, item, crop);
        } else if matches!(item.tool, Tool::Mask | Tool::Mosaic) {
            // A redaction covering even part of a lens source switches the
            // entire remote image to black, independently of drawing order.
            let mask = damage;
            for lens in self.items.iter().filter(|v| v.tool == Tool::Lens) {
                let a = lens.rect;
                if mask.x < a.x + a.w
                    && a.x < mask.x + mask.w
                    && mask.y < a.y + a.h
                    && a.y < mask.y + mask.h
                {
                    damage = include_lens(damage, lens, crop);
                }
            }
        }
        let x = damage.x.max(crop.x);
        let y = damage.y.max(crop.y);
        let w = (damage.x + damage.w).min(crop.x + crop.w) - x;
        let h = (damage.y + damage.h).min(crop.y + crop.h) - y;
        (w > 0 && h > 0).then_some(Area { x, y, w, h })
    }
}
