use super::*;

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

fn text(dc: HDC, mut r: RECT, label: &str, fg: u32) {
    unsafe {
        SetTextColor(dc, fg);
        DrawTextW(
            dc,
            wide(label).as_mut_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
        );
    }
}

impl Panel {
    fn presets(&self, dc: HDC) {
        let l = self.layout;
        let current = self.color();
        for i in 0..RGB.len() {
            let r = l.target(Hit::Swatch(i));
            let color = swatch(i);
            let selected = current == Some(color);
            let hover = self.hover == Some(Hit::Swatch(i));
            if selected || hover {
                let ring = if selected { 0xffffff } else { 0xaaa29b };
                round(dc, r, ring, ring, l.px(14));
                round(dc, inset(r, l.px(2)), 0x201d1c, 0x201d1c, l.px(11));
            }
            let edge = if color == 0x111111 { 0x5a5652 } else { color };
            round(dc, inset(r, l.px(3)), color, edge, l.px(9));
        }
    }

    fn footer(&self, dc: HDC) {
        let l = self.layout;
        let color = self.hsv.color();
        let hover = self.hover == Some(Hit::Apply);
        let valid = self.color().is_some();
        let edge = if self.input.is_some() {
            0xffb060
        } else {
            0x524c49
        };
        round(dc, l.rect(12, 217, 29, 28), color, 0x655d58, l.px(10));
        let field = l.target(Hit::Hex);
        round(dc, field, 0x141211, edge, l.px(10));
        let apply = l.target(Hit::Apply);
        let button = if !valid {
            0x423e3b
        } else if hover {
            0xdc8029
        } else {
            0xb9681c
        };
        round(dc, apply, button, button, l.px(10));
        unsafe {
            SelectObject(dc, self.font);
            SetBkMode(dc, TRANSPARENT as _);
            text(
                dc,
                apply,
                pick("确定", "OK", "確定"),
                if valid { 0xffffff } else { 0x948e88 },
            );
            let value = match &self.input {
                Some(s) if self.select_all => {
                    SetBkColor(dc, 0x974d14);
                    SetBkMode(dc, OPAQUE as _);
                    format!("#{s}")
                }
                Some(s) => format!("#{s}|"),
                None => hex(color),
            };
            text(dc, field, &value, 0xffffff);
        }
    }

    pub(in crate::surface) fn paint(&mut self, dc: HDC) {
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
            round(dc, r, 0x201d1c, 0x514b47, l.px(22));
            self.presets(dc);
            let field = l.target(Hit::Field);
            gradient(dc, field, self.spectrum.field(self.hsv.h), l.px(10));
            thumb(
                dc,
                field,
                (self.hsv.s, 1. - self.hsv.v),
                l.px(6),
                l.px(2),
                self.hsv.color(),
            );
            let hue = l.rect(12, 193, spectrum::WIDTH, 12);
            gradient(dc, hue, self.spectrum.strip(), l.px(12));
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
            self.footer(dc);
            RestoreDC(dc, saved);
        }
    }
}
