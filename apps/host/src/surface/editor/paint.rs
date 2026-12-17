//! Geometry stays in source pixels. Only the output DC origin changes for a crop.
use super::*;

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    }
}

fn overlap(a: Area, b: Area) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

pub(super) fn with_bitmap(dc: HDC, w: i32, h: i32, draw: impl FnOnce(HDC) -> bool) -> bool {
    unsafe {
        let temp = CreateCompatibleDC(dc);
        if temp.is_null() {
            return false;
        }
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(temp, bmp);
        let ok = !old.is_null() && draw(temp);
        if !old.is_null() {
            SelectObject(temp, old);
        }
        DeleteDC(temp);
        DeleteObject(bmp);
        ok
    }
}

// Blend through the current path clip. The temporary source is one pixel,
// even for a translucent shape covering the entire display.
fn tint(dc: HDC, area: Area, color: u32, percent: u8) -> bool {
    with_bitmap(dc, 1, 1, |patch| unsafe {
        SetPixelV(patch, 0, 0, color) != 0
            && AlphaBlend(
                dc,
                area.x,
                area.y,
                area.w,
                area.h,
                patch,
                0,
                0,
                1,
                1,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: ((u16::from(percent) * 255 + 50) / 100) as u8,
                    AlphaFormat: 0,
                },
            ) != 0
    })
}

fn shape(dc: HDC, item: &Shape) -> bool {
    let r = item.rect;
    let (x, y, right, bottom) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let diameter = (2 * item.style.scaled(item.style.radius)).min(r.w).min(r.h);
    unsafe {
        let outline = || {
            if item.tool == Tool::Ellipse {
                Ellipse(dc, x, y, right, bottom) != 0
            } else if diameter > 1 {
                RoundRect(dc, x, y, right, bottom, diameter, diameter) != 0
            } else {
                Rectangle(dc, x, y, right, bottom) != 0
            }
        };
        match item.style.fill {
            1 if r.w > 1 && r.h > 1 => {
                let saved = SaveDC(dc);
                if saved == 0 {
                    return false;
                }
                let ok = BeginPath(dc) != 0
                    && outline()
                    && EndPath(dc) != 0
                    && SelectClipPath(dc, RGN_AND) != 0
                    && tint(dc, r, item.style.color, 28);
                if !ok {
                    AbortPath(dc);
                }
                if RestoreDC(dc, saved) == 0 || !ok {
                    return false;
                }
            }
            2 => {
                SetDCBrushColor(dc, item.style.color);
                if SelectObject(dc, GetStockObject(DC_BRUSH)).is_null() {
                    return false;
                }
            }
            _ => {}
        }
        outline()
    }
}

fn line(dc: HDC, item: &Shape, p: Pt, q: Pt) -> bool {
    let points = [POINT { x: p.0, y: p.1 }, POINT { x: q.0, y: q.1 }];
    unsafe {
        if Polyline(dc, points.as_ptr(), 2) == 0 {
            return false;
        }
        if item.tool == Tool::Line || p == q {
            return true;
        }
        // The shaft can be dashed. Arrowheads are always solid triangles.
        SetDCBrushColor(dc, item.style.color);
        if SelectObject(dc, GetStockObject(DC_BRUSH)).is_null()
            || SelectObject(dc, GetStockObject(NULL_PEN)).is_null()
        {
            return false;
        }
        let head = |tip: Pt, from: Pt| {
            let (dx, dy) = ((tip.0 - from.0) as f64, (tip.1 - from.1) as f64);
            let size = f64::from((item.style.thickness(item.tool) * 3).max(10)) / dx.hypot(dy);
            let point = |sign: f64| POINT {
                x: tip.0 - ((dx * 0.8660254 + dy * sign) * size).round() as i32,
                y: tip.1 - ((dy * 0.8660254 - dx * sign) * size).round() as i32,
            };
            let triangle = [POINT { x: tip.0, y: tip.1 }, point(0.5), point(-0.5)];
            Polygon(dc, triangle.as_ptr(), 3) != 0
        };
        (!item.style.start_head || head(p, q)) && (!item.style.end_head || head(q, p))
    }
}

fn outline_pen(item: &Shape) -> HPEN {
    let width = item.style.thickness(item.tool);
    if item.style.dash == 0
        || !matches!(
            item.tool,
            Tool::Box | Tool::Ellipse | Tool::Line | Tool::Arrow
        )
    {
        return unsafe { CreatePen(PS_SOLID, width, item.style.color) };
    }
    let n = width as u32;
    let dashes = if item.style.dash == 1 {
        [3 * n, 2 * n]
    } else {
        [n, (3 * n + 1) / 2]
    };
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: item.style.color,
        lbHatch: 0,
    };
    unsafe {
        ExtCreatePen(
            (PS_GEOMETRIC | PS_USERSTYLE | PS_ENDCAP_ROUND | PS_JOIN_ROUND) as u32,
            n,
            &brush,
            2,
            dashes.as_ptr(),
        )
    }
}

fn stroke(dc: HDC, item: &Shape, source: HDC, crop: Area) -> bool {
    let mut points: Vec<POINT> = item
        .path
        .iter()
        .map(|&p| {
            let (x, y) = item.point(p);
            POINT { x, y }
        })
        .collect();
    if points.len() == 2 && points[0].x == points[1].x && points[0].y == points[1].y {
        points[1].x += 1;
    }
    unsafe {
        if item.tool == Tool::Pen {
            return Polyline(dc, points.as_ptr(), points.len() as i32) != 0;
        }
        // Create a single stroke mask, so a highlighter never darkens its own bends.
        // WidenPath outlines a thick polyline as overlapping segment and join
        // contours. The default ALTERNATE fill rule cancels those overlaps into
        // holes when the path becomes a region (SelectClipPath -> PathToRegion).
        // WINDING keeps the whole widened stroke solid. render_item wraps this in
        // SaveDC/RestoreDC, so the temporary fill mode is restored afterwards.
        if BeginPath(dc) == 0
            || Polyline(dc, points.as_ptr(), points.len() as i32) == 0
            || EndPath(dc) == 0
            || WidenPath(dc) == 0
            || SetPolyFillMode(dc, WINDING) == 0
            || SelectClipPath(dc, RGN_AND) == 0
        {
            AbortPath(dc);
            return false;
        }
        let r = item.rect;
        let pad = item.style.thickness(item.tool) / 2 + 2;
        let x = (r.x - pad).max(crop.x);
        let y = (r.y - pad).max(crop.y);
        let w = (r.x + r.w + pad).min(crop.x + crop.w) - x;
        let h = (r.y + r.h + pad).min(crop.y + crop.h) - y;
        if w <= 0 || h <= 0 {
            return true;
        }
        if item.tool == Tool::Highlight {
            return tint(dc, Area { x, y, w, h }, item.style.color, item.style.alpha);
        }
        let block = item.style.scaled(12).max(1);
        let (pw, ph) = ((w / block).max(1), (h / block).max(1));
        !source.is_null()
            && with_bitmap(dc, pw, ph, |patch| {
                SetStretchBltMode(patch, HALFTONE) != 0
                    && SetBrushOrgEx(patch, 0, 0, null_mut()) != 0
                    && StretchBlt(patch, 0, 0, pw, ph, source, x, y, w, h, SRCCOPY) != 0
                    && SetStretchBltMode(dc, COLORONCOLOR) != 0
                    && StretchBlt(dc, x, y, w, h, patch, 0, 0, pw, ph, SRCCOPY) != 0
            })
    }
}

// Use a bounded scratch tile even for a full-resolution export. Render the
// anti-aliased glyphs over the existing image, then blend back at the user's
// chosen opacity. Neither the crop nor an editor repaint moves the grid.
fn watermark(dc: HDC, item: &Shape) -> bool {
    let r = item.rect;
    if item.style.alpha == 0 || item.text.is_empty() {
        return true;
    }
    unsafe {
        let mut clip = RECT::default();
        match IntersectClipRect(dc, r.x, r.y, r.x + r.w, r.y + r.h) {
            NULLREGION => return true,
            0 => return false,
            _ => {}
        }
        if GetClipBox(dc, &mut clip) <= 1 {
            return false;
        }
        let width = (clip.right - clip.left).min(512);
        let height = (clip.bottom - clip.top).min(512);
        if width <= 0 || height <= 0 {
            return true;
        }
        let grid = item.style.grid;
        let font_size = i32::from(grid.font_size);
        // GDI's positive angles run counterclockwise in tenths of a degree.
        let angle = -i32::from(grid.rotation) * 10;
        let font = CreateFontW(
            -font_size,
            0,
            angle,
            angle,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Microsoft YaHei UI"),
        );
        if font.is_null() {
            return false;
        }
        let ok = with_bitmap(dc, width, height, |tile| {
            let mut size = SIZE::default();
            if SelectObject(tile, font).is_null()
                || GetTextExtentPoint32W(
                    tile,
                    item.text.as_ptr(),
                    item.text.len() as i32,
                    &mut size,
                ) == 0
            {
                return false;
            }
            SetTextAlign(tile, TA_CENTER | TA_BASELINE);
            SetBkMode(tile, TRANSPARENT as _);
            SetTextColor(tile, item.style.color);
            let reach = f64::from(r.w).hypot(f64::from(r.h)) / 2.;
            let spacing = f64::from(grid.spacing) / 100.;
            let step = |extent| (spacing * f64::from(extent)).max(f64::from(2 * font_size));
            let (sx, sy) = (step(r.w), step(r.h));
            let (sin, cos) = f64::from(grid.rotation).to_radians().sin_cos();
            let baseline = f64::from(font_size) / 3.;
            let cx = f64::from(r.x) + f64::from(r.w) / 2.;
            let cy = f64::from(r.y) + f64::from(r.h) / 2.;
            // Project each tile into grid space. Dense patterns on long
            // images must not traverse the entire document for every tile.
            let span = |center: f64, radius: f64, step: f64| {
                let start = ((center - radius + reach) / step).ceil().max(0.) as i32;
                let end = ((center + radius + reach).min(2. * reach) / step).floor() as i32;
                start..=end
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: ((u16::from(item.style.alpha) * 255 + 50) / 100) as u8,
                AlphaFormat: 0,
            };
            for y in (clip.top..clip.bottom).step_by(height as usize) {
                for x in (clip.left..clip.right).step_by(width as usize) {
                    let w = (clip.right - x).min(width);
                    let h = (clip.bottom - y).min(height);
                    if BitBlt(tile, 0, 0, w, h, dc, x, y, SRCCOPY) == 0 {
                        return false;
                    }
                    let (hw, hh) = (f64::from(w) / 2., f64::from(h) / 2.);
                    let (dx, dy) = (f64::from(x) + hw - cx, f64::from(y) + hh - cy);
                    let pad = f64::from(size.cy.max(font_size) + 4);
                    let columns = span(
                        dx * cos + dy * sin,
                        hw * cos.abs() + hh * sin.abs() + f64::from(size.cx) / 2. + pad,
                        sx,
                    );
                    let rows = span(
                        dy * cos - dx * sin,
                        hw * sin.abs() + hh * cos.abs() + pad,
                        sy,
                    );
                    for row in rows {
                        let v = f64::from(row) * sy - reach + baseline;
                        for col in columns.clone() {
                            let u = f64::from(col) * sx - reach;
                            let tx = (cx + u * cos - v * sin).round() as i32 - x;
                            let ty = (cy + u * sin + v * cos).round() as i32 - y;
                            if TextOutW(tile, tx, ty, item.text.as_ptr(), item.text.len() as i32)
                                == 0
                            {
                                return false;
                            }
                        }
                    }
                    if AlphaBlend(dc, x, y, w, h, tile, 0, 0, w, h, blend) == 0 {
                        return false;
                    }
                }
            }
            true
        });
        DeleteObject(font);
        ok
    }
}

impl Shape {
    pub(super) fn label_height(&self) -> i32 {
        if self.tool == Tool::Text {
            ((self.style.text_size() as i64 * self.rect.h as i64) / self.base.h.max(1) as i64)
                .clamp(6, 512) as i32
        } else {
            (self.rect.h / 2).clamp(6, 512)
        }
    }
}

fn label(dc: HDC, item: &Shape) -> bool {
    let r = item.rect;
    unsafe {
        SetTextColor(dc, item.style.color);
        SetBkMode(dc, TRANSPARENT as _);
        if item.tool == Tool::Watermark {
            return watermark(dc, item);
        }
        if item.tool == Tool::Serial {
            SetDCBrushColor(dc, item.style.color);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            if Ellipse(dc, r.x, r.y, r.x + r.w, r.y + r.h) == 0 {
                return false;
            }
            SetTextColor(
                dc,
                if item.style.color == 0xffffff {
                    0
                } else {
                    0xffffff
                },
            );
        }
        let font = labels::font(
            item.label_height(),
            item.tool == Tool::Serial || item.style.bold,
        );
        if font.is_null() {
            return false;
        }
        let old = SelectObject(dc, font);
        let mut text = item.text.clone();
        let ok = !old.is_null()
            && DrawTextW(
                dc,
                text.as_mut_ptr(),
                text.len() as i32,
                &mut rect(r),
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
            ) != 0;
        SelectObject(dc, old);
        DeleteObject(font);
        ok
    }
}

impl Editor {
    fn draw_item(&self, item: &Shape, dc: HDC, source: HDC, crop: Area) -> bool {
        let r = item.rect;
        let (x, y, right, bottom) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let (p, q) = (item.point(item.path[0]), item.point(item.path[1]));
        unsafe {
            match item.tool {
                Tool::Box | Tool::Ellipse => shape(dc, item),
                Tool::Pen | Tool::Highlight | Tool::Mosaic => stroke(dc, item, source, crop),
                Tool::Line | Tool::Arrow => line(dc, item, p, q),
                Tool::Text | Tool::Serial | Tool::Watermark => label(dc, item),
                Tool::Lens => {
                    let l = item.lens_rect(crop);
                    // Never enlarge raw pixels under any redaction, including
                    // one drawn after the lens. Moving the lens cannot reveal them.
                    let protected = (0..self.items.len())
                        .map(|i| self.visible(i))
                        .chain(self.draft.iter())
                        .any(|v| {
                            let pad = match v.tool {
                                Tool::Mask => 0,
                                Tool::Mosaic => v.style.thickness(v.tool) / 2 + 2,
                                _ => return false,
                            };
                            overlap(
                                r,
                                Area {
                                    x: v.rect.x - pad,
                                    y: v.rect.y - pad,
                                    w: v.rect.w + 2 * pad,
                                    h: v.rect.h + 2 * pad,
                                },
                            )
                        });
                    let sampled = if protected {
                        FillRect(dc, &rect(l), GetStockObject(BLACK_BRUSH)) != 0
                    } else {
                        !source.is_null()
                            && SetStretchBltMode(dc, COLORONCOLOR) != 0
                            && StretchBlt(dc, l.x, l.y, l.w, l.h, source, x, y, r.w, r.h, SRCCOPY)
                                != 0
                    };
                    sampled
                        && Rectangle(dc, x, y, right, bottom) != 0
                        && Rectangle(dc, l.x, l.y, l.x + l.w, l.y + l.h) != 0
                }
                Tool::Mask => FillRect(dc, &rect(r), GetStockObject(BLACK_BRUSH)) != 0,
                Tool::Select => false,
            }
        }
    }

    fn render_item(&self, item: &Shape, dc: HDC, source: HDC, crop: Area) -> bool {
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let pen = outline_pen(item);
            SetBkMode(dc, TRANSPARENT as i32);
            let ok = !pen.is_null()
                && !SelectObject(dc, pen).is_null()
                && !SelectObject(dc, GetStockObject(NULL_BRUSH)).is_null()
                && self.draw_item(item, dc, source, crop);
            let restored = RestoreDC(dc, saved) != 0;
            DeleteObject(pen);
            ok && restored
        }
    }

    pub(in crate::surface) fn mask_source(&self, dc: HDC, source: HDC, a: Area) -> bool {
        // Recognition takes the unadorned source. Occlusion is independent
        // of decoration, and failure must not expose the original pixels.
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let ok = SetViewportOrgEx(dc, -a.x, -a.y, null_mut()) != 0
                && IntersectClipRect(dc, a.x, a.y, a.x + a.w, a.y + a.h) > 1
                // Mosaic samples the source. Paint every solid mask last,
                // even when a later mosaic overlaps a redacted area.
                && [Tool::Mosaic, Tool::Mask].into_iter().all(|kind| {
                    (0..self.items.len())
                        .map(|i| self.visible(i))
                        .chain(self.draft.iter())
                        .filter(|item| item.tool == kind)
                        .all(|item| self.render_item(item, dc, source, a))
                });
            RestoreDC(dc, saved) != 0 && ok
        }
    }

    pub(in crate::surface) fn paint_from(&self, dc: HDC, source: HDC, a: Area, crop: bool) -> bool {
        if self.items.is_empty()
            && self.draft.is_none()
            && self.watermark.is_none()
            && self.tool != Tool::Text
        {
            return true;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let mapped = !crop || SetViewportOrgEx(dc, -a.x, -a.y, null_mut()) != 0;
            let clip = IntersectClipRect(dc, a.x, a.y, a.x + a.w, a.y + a.h);
            // A toolbar-only repaint need not intersect any image pixels.
            // A failed clipping call or an empty export still fails closed.
            if !crop && clip == NULLREGION {
                return RestoreDC(dc, saved) != 0;
            }
            let mut ok = mapped && clip > 1;
            // A tile normally contains only a small part of the selection.
            // Avoid replaying unrelated paths (especially widened strokes and
            // mosaic resampling). Unclipped text has no reliable small bound.
            let mut visible = RECT::default();
            let visible = (!crop && GetClipBox(dc, &mut visible) > 1).then_some(Area {
                x: visible.left,
                y: visible.top,
                w: visible.right - visible.left,
                h: visible.bottom - visible.top,
            });
            // Solid redactions always have the final say, irrespective of z-order.
            for mask in [false, true] {
                for item in (0..self.items.len())
                    .map(|i| self.visible(i))
                    .chain(self.draft.iter())
                    .chain(self.watermark.iter())
                {
                    if (item.tool == Tool::Mask) != mask {
                        continue;
                    }
                    if let Some(tile) = visible
                        && let Some(bounds) = item.paint_bounds(a, false)
                        && !overlap(tile, bounds)
                    {
                        continue;
                    }
                    ok = ok && self.render_item(item, dc, source, a);
                }
            }
            if !crop && !self.hide_tools {
                if self.tool == Tool::Text {
                    SetDCBrushColor(dc, 0x47c8ff);
                    FillRect(dc, &self.caret(a), GetStockObject(DC_BRUSH));
                }
                if self.tool == Tool::Select
                    && let Some(index) = self.selected
                {
                    let r = self.visible(index).rect;
                    SelectObject(dc, GetStockObject(NULL_BRUSH));
                    SelectObject(dc, GetStockObject(DC_PEN));
                    SetDCPenColor(dc, 0xbc5619);
                    Rectangle(dc, r.x, r.y, r.x + r.w, r.y + r.h);
                    SelectObject(dc, GetStockObject(WHITE_BRUSH));
                    for (_, (x, y)) in objects::grips(r) {
                        Rectangle(dc, x - 4, y - 4, x + 5, y + 5);
                    }
                }
            }
            RestoreDC(dc, saved) != 0 && ok
        }
    }

    #[cfg(test)]
    pub(in crate::surface) fn paint(&self, dc: HDC, a: Area, crop: bool, _caption: &[u16]) -> bool {
        self.paint_from(dc, null_mut(), a, crop)
    }
}
