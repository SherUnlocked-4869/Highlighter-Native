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

fn with_bitmap(dc: HDC, w: i32, h: i32, draw: impl FnOnce(HDC) -> bool) -> bool {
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
        if BeginPath(dc) == 0
            || Polyline(dc, points.as_ptr(), points.len() as i32) == 0
            || EndPath(dc) == 0
            || WidenPath(dc) == 0
            || SelectClipPath(dc, RGN_AND) == 0
        {
            AbortPath(dc);
            return false;
        }
        let r = item.rect;
        let pad = item.style.width * 2 + 2;
        let x = (r.x - pad).max(crop.x);
        let y = (r.y - pad).max(crop.y);
        let w = (r.x + r.w + pad).min(crop.x + crop.w) - x;
        let h = (r.y + r.h + pad).min(crop.y + crop.h) - y;
        if w <= 0 || h <= 0 {
            return true;
        }
        if item.tool == Tool::Highlight {
            return with_bitmap(dc, 1, 1, |patch| {
                SetPixelV(patch, 0, 0, item.style.color) != 0
                    && AlphaBlend(
                        dc,
                        x,
                        y,
                        w,
                        h,
                        patch,
                        0,
                        0,
                        1,
                        1,
                        BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 102,
                            AlphaFormat: 0,
                        },
                    ) != 0
            });
        }
        let block = item.style.width * 2;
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

fn label(dc: HDC, item: &Shape) -> bool {
    let r = item.rect;
    unsafe {
        SetTextColor(dc, item.style.color);
        SetBkMode(dc, TRANSPARENT as _);
        if item.tool == Tool::Watermark {
            let font = CreateFontW(
                -24,
                0,
                300,
                300,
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
            let old = SelectObject(dc, font);
            let mut size = SIZE::default();
            let mut ok = !old.is_null()
                && GetTextExtentPoint32W(dc, item.text.as_ptr(), item.text.len() as i32, &mut size)
                    != 0
                && IntersectClipRect(dc, r.x, r.y, r.x + r.w, r.y + r.h) > 1;
            let stride = (size.cx + 30).max(80) as usize;
            for y in (r.y..r.y + r.h + size.cx / 2 + 32).step_by(68) {
                for x in (r.x..r.x + r.w).step_by(stride) {
                    ok = ok && TextOutW(dc, x, y, item.text.as_ptr(), item.text.len() as i32) != 0;
                }
            }
            SelectObject(dc, old);
            DeleteObject(font);
            return ok;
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
        let size = if item.tool == Tool::Text {
            r.h
        } else {
            r.h * 2 / 3
        };
        let font = CreateFontW(
            -size.clamp(6, 512),
            0,
            0,
            0,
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
                Tool::Box => Rectangle(dc, x, y, right, bottom) != 0,
                Tool::Ellipse => Ellipse(dc, x, y, right, bottom) != 0,
                Tool::Pen | Tool::Highlight | Tool::Mosaic => stroke(dc, item, source, crop),
                Tool::Line | Tool::Arrow => {
                    let (dx, dy) = ((q.0 - p.0) as f64, (q.1 - p.1) as f64);
                    let scale = ((11 + item.style.width) as f64 / dx.hypot(dy).max(1.)).min(0.6);
                    let wing = |side: f64| POINT {
                        x: q.0 - ((dx + dy * side) * scale).round() as i32,
                        y: q.1 - ((dy - dx * side) * scale).round() as i32,
                    };
                    let q = POINT { x: q.0, y: q.1 };
                    let path = [POINT { x: p.0, y: p.1 }, q, wing(0.5), q, wing(-0.5)];
                    Polyline(
                        dc,
                        path.as_ptr(),
                        if item.tool == Tool::Line { 2 } else { 5 },
                    ) != 0
                }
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
                                Tool::Mosaic => v.style.width * 2 + 2,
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
            let width = item.style.width
                * if matches!(item.tool, Tool::Highlight | Tool::Mosaic) {
                    4
                } else {
                    1
                };
            let pen = CreatePen(PS_SOLID, width, item.style.color);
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
            let mut ok = (!crop || SetViewportOrgEx(dc, -a.x, -a.y, null_mut()) != 0)
                && IntersectClipRect(dc, a.x, a.y, a.x + a.w, a.y + a.h) > 1;
            // Solid redactions always have the final say, irrespective of z-order.
            for mask in [false, true] {
                for item in (0..self.items.len())
                    .map(|i| self.visible(i))
                    .chain(self.draft.iter())
                    .chain(self.watermark.iter())
                {
                    if (item.tool == Tool::Mask) == mask {
                        ok = ok && self.render_item(item, dc, source, a);
                    }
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
