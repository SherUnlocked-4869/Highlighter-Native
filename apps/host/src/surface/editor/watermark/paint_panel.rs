use super::*;
use crate::surface::UiText;

pub(super) fn shell(dc: HDC, r: RECT, theme: ToolbarTheme) {
    let t = theme.tones;
    let d = Scale(r.right - r.left).diameter(theme);
    toolbar::round(
        dc,
        r,
        colorref(t.surface),
        colorref(if t.high_contrast() { t.ink } else { t.divider }),
        d,
    );
}

pub(super) fn draw(
    dc: HDC,
    scale: Scale,
    mark: &Watermark,
    ui: Controls,
    theme: ToolbarTheme,
    focused: bool,
) {
    let px = |v| scale.px(v);
    let t = theme.tones;
    let field = t.raised;
    let accent = t.primary;
    let edge = |id| {
        if focused && ui.focus == id {
            t.link
        } else if ui.hover == id || t.high_contrast() {
            t.ink
        } else {
            t.outline
        }
    };
    let rounded = |x, y, w, h, d: i32, fill, border| {
        let diameter = if t.high_contrast() || theme.button_radius == 0 {
            0
        } else {
            px(d.min(theme.button_radius * 2))
        };
        toolbar::round(
            dc,
            scale.rect(x, y, w, h),
            colorref(fill),
            colorref(border),
            diameter,
        );
    };
    let font = UiText::new(dc, px(13).max(1));
    let text = |x, y, w, h, value: &str, color, align| {
        font.draw(
            scale.rect(x, y, w, h),
            &wide(tr(value)),
            color,
            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | align,
        );
    };
    let r = scale.rect(0, 0, WIDTH, HEIGHT);
    // Only opaque center strips belong to the child. The clipped-out
    // corners blend with the actual parent image, never a black matte.
    unsafe {
        SetBkMode(dc, TRANSPARENT as _);
        SetDCBrushColor(dc, colorref(t.surface));
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
    }
    shell(dc, r, theme);
    for (i, name) in ["内容", "日期", "透明度", "颜色", "间距", "大小", "角度"]
        .into_iter()
        .enumerate()
    {
        let y = ROWS[i];
        if unsafe { RectVisible(dc, &scale.rect(8, y, 232, 26)) } == 0 {
            continue;
        }
        let id = i as u8 + 1;
        text(8, y, 51, 26, name, t.secondary, DT_LEFT);
        match id {
            TEXT => rounded(60, y, 180, 26, 8, field, edge(id)),
            DATE => {
                let bg = if mark.date { accent } else { field };
                rounded(60, y + 6, 14, 14, 4, bg, edge(id));
                if mark.date {
                    text(59, y, 16, 26, "✓", t.on_primary, DT_CENTER);
                }
                text(80, y, DATE_END - 80, 26, "追加日期后缀", t.ink, DT_LEFT);
            }
            OPACITY | SPACING => {
                let v = if id == OPACITY {
                    mark.opacity
                } else {
                    mark.grid.spacing
                };
                let dx = ((i32::from(v) - 5) * 130 + 47) / 95;
                rounded(64, y + 11, 132, 4, 4, t.outline, t.outline);
                if dx > 0 {
                    rounded(64, y + 11, dx + 1, 4, 4, accent, accent);
                }
                let rect = scale.rect(59 + dx, y + 7, 12, 12);
                let rim = if ui.hover == id || (focused && ui.focus == id) {
                    t.ink
                } else {
                    t.link
                };
                toolbar::round(dc, rect, colorref(accent), colorref(rim), px(12));
                text(200, y, 40, 26, &format!("{v}%"), t.secondary, DT_RIGHT);
            }
            COLOR => {
                rounded(60, y + 1, 44, 24, 6, field, edge(id));
                // Watermark colors already use COLORREF, unlike theme RGB.
                toolbar::round(
                    dc,
                    scale.rect(64, y + 5, 36, 16),
                    mark.color,
                    colorref(t.outline),
                    px(3),
                );
            }
            SIZE | ANGLE => {
                rounded(60, y, 68, 26, 8, field, edge(id));
                text(109, y, 18, 13, "▴", t.secondary, DT_CENTER);
                text(109, y + 12, 18, 13, "▾", t.secondary, DT_CENTER);
                text(
                    135,
                    y,
                    30,
                    26,
                    if id == SIZE { "px" } else { "°" },
                    t.secondary,
                    DT_LEFT,
                );
            }
            _ => {}
        }
    }
    for (id, x, width, label) in ACTIONS {
        let hot = ui.hover == id;
        let mut b = theme.button(id == APPLY, false, hot, hot && ui.pressed == id, false);
        if focused && ui.focus == id {
            b.edge = b.ink;
        } else if id == CANCEL && !hot {
            b.fill = t.raised;
            b.edge = if t.high_contrast() { t.ink } else { t.divider };
        }
        rounded(x, 244, width, 30, 12, b.fill, b.edge);
        text(x, 244, width, 30, label, b.ink, DT_CENTER);
    }
}
