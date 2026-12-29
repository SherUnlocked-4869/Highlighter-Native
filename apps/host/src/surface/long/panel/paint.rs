use super::*;
use crate::{
    chrome::round,
    surface::{
        UiText,
        editor::panel_icons::{self, Glyph},
    },
};

pub(super) struct Paint {
    pub dc: HDC,
    pub target: HDC,
    pub dpi: Dpi,
    pub theme: ToolbarTheme,
}

impl Paint {
    // The update rectangle can span disjoint old and new buttons. Check
    // the actual paint clip as well before resampling the preview.
    fn visible(&self, r: RECT) -> bool {
        unsafe { RectVisible(self.dc, &r) != 0 && RectVisible(self.target, &r) != 0 }
    }
    fn surface(&self, r: RECT, radius: i32, fill: u32, edge: u32) {
        let rect = self.dpi.bounds(r);
        if !self.visible(rect) {
            return;
        }
        let diameter = if self.theme.tones.high_contrast() {
            0
        } else {
            self.dpi.px(2 * radius.min(self.theme.radius))
        };
        round(self.dc, rect, color(fill), color(edge), diameter);
    }

    fn face(&self, size: i32) -> UiText {
        let text = UiText::new(self.dc, self.dpi.px(size).max(1));
        if size >= 13 { text.heading() } else { text }
    }

    fn label(&self, bounds: RECT, text: &str, rgb: u32, align: u32, size: i32) {
        let r = self.dpi.bounds(bounds);
        if self.visible(r) {
            self.face(size).draw(
                r,
                &wide(tr(text)),
                rgb,
                align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
        }
    }
    fn button(&self, s: &State, b: Button, r: RECT) {
        use Button::*;
        let physical = self.dpi.bounds(r);
        if b == Drag || !self.visible(physical) {
            return;
        }
        let label = match b {
            Drag => return,
            Close => "",
            SkipHistory if s.skip_history => {
                pick("✓ 本次不存历史", "✓ Skip history", "✓ 本次不存歷史")
            }
            SkipHistory => pick("□ 本次不存历史", "□ Skip history", "□ 本次不存歷史"),
            Vertical => "纵向",
            Horizontal => "横向",
            Adjust if s.adjusting => "完成",
            Adjust => "选区",
            Toggle if s.running => "暂停",
            Toggle if s.count > 0 => "继续",
            Toggle => "开始",
            Undo => "撤回上一段",
            Pin => pick("贴图", "Pin", "貼圖"),
            Save => "保存",
            Fast => pick("快存", "Quick save", "快存"),
            Copy => "复制",
        };
        let active = match b {
            SkipHistory => s.skip_history,
            Vertical => !s.horizontal,
            Horizontal => s.horizontal,
            Adjust => s.adjusting,
            _ => false,
        };
        let enabled = s.enabled(b);
        let hover = enabled && s.hover == Some(b);
        let pressed = hover && s.pressed == Some(b);
        let primary = matches!(b, Toggle | Copy);

        let t = self.theme.tones;
        let mut style = self.theme.button(primary, active, hover, pressed, !enabled);
        if !enabled && active {
            style.fill = t.raised;
            style.edge = t.divider;
        } else if !enabled && primary {
            style.fill = t.rail;
            style.edge = t.divider;
        }
        if t.high_contrast() && !hover {
            style.edge = t.ink;
        }
        if active || hover || primary || t.high_contrast() {
            self.surface(r, self.theme.button_radius, style.fill, style.edge);
        }
        let ink = style.ink;
        let glyph = match b {
            Close => Glyph::Command(Action::Close),
            Pin => Glyph::Command(Action::Pin),
            Save => Glyph::Disk,
            Fast => Glyph::Command(Action::Save),
            Copy => Glyph::Command(Action::Copy),
            Vertical => Glyph::Vertical,
            Horizontal => Glyph::Horizontal,
            Adjust => Glyph::SelectRegion,
            _ => return self.label(r, label, ink, DT_CENTER, 13),
        };
        let flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let font = self.face(12);
        if b == Close {
            if !panel_icons::glyph(self.dc, physical, glyph, ink, self.dpi.0) {
                font.draw(physical, &wide("×"), ink, flags);
            }
            return;
        }
        let name = wide(tr(label));
        let width = font
            .measure(&name)
            .map_or(physical.right - physical.left, |s| s.cx + self.dpi.px(3));
        let edge = self.dpi.px(18);
        let gap = self.dpi.px(4);
        let origin = (physical.left + physical.right - width - gap - edge) / 2;
        let icon = RECT {
            left: origin,
            right: origin + edge,
            ..physical
        };
        let text = if origin >= physical.left + self.dpi.px(3)
            && panel_icons::glyph(self.dc, icon, glyph, ink, self.dpi.0)
        {
            let left = icon.right + gap;
            RECT {
                left,
                right: left + width,
                ..physical
            }
        } else {
            physical
        };
        font.draw(text, &name, ink, flags);
    }

    fn preview(&self, s: &State) {
        // Hovering a command must never rescale the entire preview.
        let frame = rect(21, 63, 378, 258);
        if !self.visible(self.dpi.bounds(frame)) {
            return;
        }
        let t = self.theme.tones;
        self.surface(frame, 9, t.canvas, t.divider);
        let Some(p) = s.preview.as_ref().filter(|p| {
            p.width > 0
                && p.height > 0
                && i64::from(p.width) * i64::from(p.height) == (p.bgra.len() / 4) as i64
        }) else {
            self.label(
                rect(22, 64, 376, 256),
                "等待开始",
                t.secondary,
                DT_CENTER,
                12,
            );
            return;
        };
        // The preview frame has a one-physical-pixel edge. Finish the
        // rectangular stretch with the exact inverse corner coverage, so a
        // full-width image or a seam cannot square off the painted frame.
        let mut dest = self.dpi.bounds(frame);
        unsafe {
            InflateRect(&mut dest, -1, -1);
            SetDCBrushColor(self.dc, color(t.canvas));
            FillRect(self.dc, &dest, GetStockObject(DC_BRUSH));
        }
        let scale = (f64::from(dest.right - dest.left) / f64::from(p.width))
            .min(f64::from(dest.bottom - dest.top) / f64::from(p.height))
            .min(f64::from(self.dpi.0) / 96.);
        let w = (f64::from(p.width) * scale).round().max(1.) as i32;
        let h = (f64::from(p.height) * scale).round().max(1.) as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: p.width,
                biHeight: -p.height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            StretchDIBits(
                self.dc,
                (dest.left + dest.right - w) / 2,
                (dest.top + dest.bottom - h) / 2,
                w,
                h,
                0,
                0,
                p.width,
                p.height,
                p.bgra.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if !s.running
                && !s.sampling
                && let Some(seam) = s.seam
            {
                let length = if s.horizontal { s.width } else { s.height };
                let (x, y) = (
                    (dest.left + dest.right - w) / 2,
                    (dest.top + dest.bottom - h) / 2,
                );
                let thick = self.dpi.px(2).max(1);
                let at = |span: i32| ((seam * span as usize) / length.max(1)) as i32;
                let line = if s.horizontal {
                    rect(x + at(w).min((w - thick).max(0)), y, thick.min(w), h)
                } else {
                    rect(x, y + at(h).min((h - thick).max(0)), w, thick.min(h))
                };
                SetDCBrushColor(
                    self.dc,
                    color(if seam == 0 || seam == length {
                        t.secondary
                    } else {
                        t.primary
                    }),
                );
                FillRect(self.dc, &line, GetStockObject(DC_BRUSH));
            }
        }
        let diameter = self.dpi.px(self.theme.radius.min(9) * 2) - 2;
        crate::chrome::finish_image(self.dc, dest, color(t.surface), color(t.divider), diameter);
    }

    pub(super) fn draw(&self, s: &State, focus: Option<i32>) {
        let t = self.theme.tones;
        let area = self.dpi.bounds(FRAME);
        unsafe {
            SetDCBrushColor(self.dc, color(t.surface));
            FillRect(self.dc, &area, GetStockObject(DC_BRUSH));
            SetBkMode(self.dc, TRANSPARENT as _);
        }
        if s.region || t.high_contrast() || self.theme.radius == 0 {
            self.surface(
                FRAME,
                self.theme.radius,
                t.surface,
                if t.high_contrast() { t.ink } else { t.divider },
            );
        }
        self.surface(rect(9, 52, 402, 1), 0, t.divider, t.divider);
        self.surface(rect(9, 507, 402, 1), 0, t.divider, t.divider);
        let dot = if s.running { t.success } else { t.secondary };
        let r = self.dpi.bounds(rect(23, 26, 9, 9));
        round(self.dc, r, color(dot), color(dot), self.dpi.px(9));
        self.label(rect(41, 9, 162, 43), "长截图", t.ink, DT_LEFT, 14);
        self.surface(rect(21, 385, 378, 38), 9, t.canvas, t.divider);
        self.preview(s);
        self.label(rect(23, 339, 374, 20), &s.status, t.ink, DT_LEFT, 12);
        for (button, r) in BUTTONS {
            self.button(s, button, r);
        }
        if self.visible(self.dpi.bounds(rect(23, 359, 374, 18))) {
            let confidence = if s.count == 0 {
                "--".to_owned()
            } else {
                format!("{}%", s.confidence)
            };
            self.label(
                rect(23, 359, 225, 18),
                &format!("{} × {}", s.width, s.height),
                t.secondary,
                DT_LEFT,
                11,
            );
            self.label(
                rect(253, 359, 97, 18),
                &platform_win::tr_format!("{} 段", "{} parts", "{} 段", s.count),
                t.secondary,
                DT_RIGHT,
                11,
            );
            self.label(
                rect(353, 359, 44, 18),
                &confidence,
                t.secondary,
                DT_RIGHT,
                11,
            );
        }
        for (id, x) in INPUTS {
            let enabled = s.count > 0 && !s.running && !s.busy;
            self.label(
                rect(x - 37, 426, 33, 39),
                if id == 71 { "裁前" } else { "裁后" },
                t.secondary,
                DT_RIGHT,
                11,
            );
            let edge = if enabled && focus == Some(id) {
                t.link
            } else if enabled || t.high_contrast() {
                t.outline
            } else {
                t.divider
            };
            self.surface(
                rect(x, 432, 66, 28),
                self.theme.button_radius,
                if enabled { t.raised } else { t.canvas },
                edge,
            );
        }
        self.label(rect(306, 426, 20, 39), "px", t.secondary, DT_LEFT, 11);
    }
}
