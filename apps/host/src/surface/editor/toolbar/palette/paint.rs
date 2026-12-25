use super::*;
use platform_win::appearance::{ToolbarTheme, colorref};

// Draw into the editor's existing clipped back buffer. Both the hit targets
// and thumb positions use the same physical endpoints at fractional DPI.
fn gradient(dc: HDC, r: RECT, pixels: &[u32], radius: i32) {
    let height = pixels.len() as i32 / spectrum::WIDTH;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: spectrum::WIDTH,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 && BeginPath(dc) != 0 {
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
            EndPath(dc);
            SelectClipPath(dc, RGN_AND);
        }
        SetStretchBltMode(dc, COLORONCOLOR);
        StretchDIBits(
            dc,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            0,
            0,
            spectrum::WIDTH,
            height,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(dc, saved);
        }
    }
}

fn inset(mut r: RECT, n: i32) -> RECT {
    unsafe {
        InflateRect(&mut r, -n, -n);
    }
    r
}

fn thumb(dc: HDC, r: RECT, pos: (f32, f32), radius: i32, stroke: i32, fill: u32) {
    let cx = r.left + ((r.right - r.left - 1) as f32 * pos.0).round() as i32;
    let cy = r.top + ((r.bottom - r.top - 1) as f32 * pos.1).round() as i32;
    let dot = RECT {
        left: cx - radius,
        top: cy - radius,
        right: cx + radius + 1,
        bottom: cy + radius + 1,
    };
    let diameter = 2 * radius + 1;
    round(dc, dot, 0xffffff, 0x413a34, diameter);
    round(dc, inset(dot, stroke + 1), fill, 0x615852, diameter);
}

impl Panel {
    fn presets(&self, dc: HDC, theme: &ToolbarTheme) {
        let l = self.layout;
        let tones = &theme.tones;
        let background = colorref(tones.surface);
        let diameter = theme.button_radius * 2;
        let current = self.color();
        for i in 0..RGB.len() {
            let r = l.target(Hit::Swatch(i));
            let color = swatch(i);
            let selected = current == Some(color);
            let hover = self.hover == Some(Hit::Swatch(i));
            if selected || hover {
                let ring = colorref(if selected { tones.link } else { tones.outline });
                round(dc, r, ring, ring, l.px(diameter));
                round(
                    dc,
                    inset(r, l.px(if selected { 2 } else { 1 })),
                    background,
                    background,
                    l.px((diameter - 2).max(0)),
                );
            }
            // The editor supplies COLORREF swatches. Only convert the UI chrome.
            let edge = match color {
                0x111111 | 0xffffff => colorref(tones.outline),
                _ => color,
            };
            round(
                dc,
                inset(r, l.px(3)),
                color,
                edge,
                l.px((diameter - 4).max(0)),
            );
        }
    }

    fn footer(&self, dc: HDC, theme: &ToolbarTheme) {
        let l = self.layout;
        let tones = &theme.tones;
        let diameter = l.px(theme.button_radius * 2);
        let color = self.hsv.color();
        let hover = self.hover == Some(Hit::Apply);
        let valid = self.color().is_some();
        let edge = if self.input.is_some() {
            tones.link
        } else if self.hover == Some(Hit::Hex) {
            tones.secondary
        } else {
            tones.outline
        };
        round(
            dc,
            l.rect(12, 217, 29, 28),
            color,
            colorref(tones.outline),
            diameter,
        );
        let field = l.target(Hit::Hex);
        round(dc, field, colorref(tones.surface), colorref(edge), diameter);
        let apply = l.target(Hit::Apply);
        let button = theme.button(true, false, hover, self.pressed == Some(Hit::Apply), !valid);
        round(
            dc,
            apply,
            colorref(button.fill),
            colorref(button.edge),
            diameter,
        );
        unsafe {
            SelectObject(dc, self.font);
            SetBkMode(dc, TRANSPARENT as _);
            let text = Text::new(dc, l.px(14).clamp(6, 512));
            text.draw(apply, &wide(pick("确定", "OK", "確定")), button.ink, CENTER);
            let value = match &self.input {
                Some(s) if self.select_all => format!("#{s}"),
                Some(s) => format!("#{s}|"),
                None => hex(color),
            };
            let value = wide(&value);
            let mut ink = tones.ink;
            if self.input.is_some()
                && self.select_all
                && let Some(size) = text.measure(&value)
            {
                // The transparent text mask does not paint GDI's OPAQUE
                // selection background. Keep it confined to the value.
                let w = size.cx.min(field.right - field.left);
                let h = size.cy.min(field.bottom - field.top);
                let left = (field.left + field.right - w) / 2;
                let top = (field.top + field.bottom - h) / 2;
                let selection = RECT {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                };
                SetDCBrushColor(dc, colorref(tones.primary));
                if FillRect(dc, &selection, GetStockObject(DC_BRUSH)) != 0 {
                    ink = tones.on_primary;
                }
            }
            text.draw(field, &value, ink, CENTER);
        }
    }

    pub(in crate::surface) fn paint(&mut self, dc: HDC, theme: &ToolbarTheme) {
        let l = self.layout;
        let r = l.rect(0, 0, W, H);
        unsafe {
            if RectVisible(dc, &r) == 0 {
                return;
            }
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            round(
                dc,
                r,
                colorref(theme.tones.surface),
                colorref(theme.tones.divider),
                l.px(theme.radius * 2),
            );
            self.presets(dc, theme);
            let field = l.target(Hit::Field);
            let diameter = l.px(theme.button_radius.min(6) * 2);
            // White and black are both part of the spectrum. Keep its
            // perimeter visible without covering the selectable endpoints.
            let edge = colorref(theme.tones.divider);
            round(dc, inset(field, -1), edge, edge, diameter + 2);
            gradient(dc, field, self.spectrum.field(self.hsv.h), diameter);
            thumb(
                dc,
                field,
                (self.hsv.s, 1. - self.hsv.v),
                l.px(6),
                l.px(2),
                self.hsv.color(),
            );
            let hue = l.rect(12, 193, spectrum::WIDTH, 12);
            gradient(dc, hue, self.spectrum.strip(), diameter);
            thumb(
                dc,
                hue,
                (self.hsv.h, 0.5),
                l.px(8),
                l.px(2),
                Hsv {
                    h: self.hsv.h,
                    s: 1.,
                    v: 1.,
                }
                .color(),
            );
            self.footer(dc, theme);
            RestoreDC(dc, saved);
        }
    }
}
