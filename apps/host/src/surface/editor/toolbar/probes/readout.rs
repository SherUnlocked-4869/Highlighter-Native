//! One visual unit next to the active point. No actions or hit rectangles
//! here: the user can sample a pixel the readout just covered.
use super::*;

impl Readout {
    pub(super) fn paint(&self, c: &Canvas, dc: HDC, text: &Text) {
        let r = rect(self.area);
        if unsafe { RectVisible(dc, &r) } == 0 {
            return;
        }
        let theme = c.editor.toolbar_theme;
        let t = theme.tones;
        let s = |v| px(v, self.dpi);
        let state = self.state;
        let Some((point, color)) = state.current.or(state.first) else {
            return;
        };
        round(
            dc,
            r,
            colorref(t.surface),
            colorref(t.outline),
            s(theme.radius * 2),
        );
        let line = |x, y, end, label: &str, ink| {
            let bounds = RECT {
                left: r.left + s(x),
                right: (r.left + s(end)).min(r.right - s(8)),
                top: r.top + s(y),
                bottom: r.top + s(y + 22),
            };
            if bounds.right > bounds.left {
                text.draw(
                    bounds,
                    &wide(label),
                    ink,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        };
        let chip = |x, y, size, value| {
            let bounds = RECT {
                left: r.left + s(x),
                top: r.top + s(y),
                right: r.left + s(x + size),
                bottom: r.top + s(y + size),
            };
            // Samples already use COLORREF. Only the chrome is themed.
            round(
                dc,
                bounds,
                value,
                colorref(t.outline),
                s(theme.button_radius.min(size / 4) * 2),
            );
        };
        if state.mode == probe::Mode::Distance {
            let compact = self.area.h < s(110);
            if self.zoom {
                let zoom = s(7);
                let side = if compact { 9 } else { 13 };
                let size = side * zoom;
                let left = r.left + (self.area.h - size) / 2;
                let top = r.top + (self.area.h - size) / 2;
                let frame = RECT {
                    left: left - 1,
                    top: top - 1,
                    right: left + size + 1,
                    bottom: top + size + 1,
                };
                round(dc, frame, colorref(t.canvas), colorref(t.outline), 0);
                c.lens_pixels(dc, point, (left, top), side, zoom);
            }
            let x = if !self.zoom {
                12
            } else if compact {
                88
            } else {
                112
            };
            let y = if compact { 8 } else { 20 };
            line(x, y, x + 196, &state.distance_label(), t.link);
            let (detail, location) = if let (Some(((ax, ay), _)), Some(((bx, by), _))) =
                (state.first, state.preview_point())
            {
                let (dx, dy, _) = probe::distance((ax, ay), (bx, by));
                (
                    platform_win::tr_format!(
                        "水平 {dx} px    垂直 {dy} px",
                        "X {dx} px    Y {dy} px",
                        "水平 {dx} px    垂直 {dy} px"
                    ),
                    format!("A {ax}, {ay}   →   B {bx}, {by}"),
                )
            } else {
                let note = if c.editor.marked() {
                    pick(
                        "有标注，已关闭放大",
                        "Zoom off for marks",
                        "有標註，已關閉放大",
                    )
                } else {
                    pick("按原图像素测量", "Source pixels", "按原圖像素測量")
                };
                (format!("X {}    Y {}", point.0, point.1), note.to_owned())
            };
            line(x, y + 24, x + 198, &detail, t.ink);
            line(x, y + 48, x + 198, &location, t.secondary);
            return;
        }
        if let Some((a, b)) = state.colors() {
            for (x, name, value) in [(12, "A", a), (139, "B", b)] {
                chip(x, 10, 20, value);
                line(
                    x + 27,
                    9,
                    x + 119,
                    &format!("{name}  {}", hex(value)),
                    t.ink,
                );
            }
            let ratio = probe::ratio(a, b);
            line(12, 33, 118, &probe::ratio_text(ratio), t.link);
            line(120, 33, 254, probe::threshold(ratio), t.ink);
            let hint = if state.locked {
                pick(
                    "截图像素估算 · 已固定，点击重选",
                    "Pixel estimate · Locked, click to reset",
                    "截圖像素估算 · 已固定，點擊重選",
                )
            } else {
                pick(
                    "截图像素估算 · 点击固定 B",
                    "Pixel estimate · Click to set B",
                    "截圖像素估算 · 點擊固定 B",
                )
            };
            line(12, 55, 254, hint, t.secondary);
        } else {
            chip(10, 10, 38, color);
            line(58, 7, 194, &hex(color), t.ink);
            let info = if state.mode == probe::Mode::Contrast {
                if state.first.is_some() {
                    pick("点击第二种颜色 B", "Pick color B", "點擊第二種顏色 B")
                } else {
                    pick("点击第一种颜色 A", "Pick color A", "點擊第一種顏色 A")
                }
                .to_owned()
            } else {
                format!(
                    "RGB({}, {}, {})",
                    color & 255,
                    color >> 8 & 255,
                    color >> 16 & 255
                )
            };
            line(58, 29, 194, &info, t.secondary);
        }
    }
}
