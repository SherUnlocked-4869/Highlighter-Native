use super::*;

pub(super) const FIELD: u32 = 0x302e2e;
const EDGE: u32 = 0x464343;
const MUTED: u32 = 0xc1c1c1;
const ACCENT: u32 = 0xec9950;

pub(super) fn draw(panel: HWND, display: HDC, mark: &Watermark, ui: Controls) {
    let scale = Scale::for_window(panel);
    let px = |v| scale.px(v);
    let w = px(WIDTH);
    let h = px(HEIGHT);
    let font = unsafe { GetWindowLongPtrW(panel, GWLP_USERDATA) } as HFONT;
    let focus = unsafe { GetFocus() };
    let focused = focus == panel || unsafe { IsChild(panel, focus) } != 0;
    let edge = |id| {
        if focused && ui.focus == id {
            ACCENT
        } else if ui.hover == id {
            0x888888
        } else {
            EDGE
        }
    };
    paint::with_bitmap(display, w, h, |dc| unsafe {
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as _);
        let rounded = |x, y, w, h, r, fill, border| {
            toolbar::round(dc, scale.rect(x, y, w, h), fill, border, px(r));
        };
        let text = |x, y, w, h, value: &str, color, align| {
            let label = wide(tr(value));
            SetTextColor(dc, color);
            DrawTextW(
                dc,
                label.as_ptr(),
                label.len() as i32 - 1,
                &mut scale.rect(x, y, w, h),
                DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | align,
            );
        };
        FillRect(
            dc,
            &scale.rect(0, 0, WIDTH, HEIGHT),
            GetStockObject(BLACK_BRUSH),
        );
        rounded(0, 0, WIDTH, HEIGHT, 18, 0x201c1c, EDGE);
        for (i, name) in ["内容", "日期", "透明度", "颜色", "间距", "大小", "角度"]
            .into_iter()
            .enumerate()
        {
            let y = ROWS[i];
            let id = i as u8 + 1;
            text(8, y, 51, 26, name, MUTED, DT_LEFT);
            match id {
                TEXT => rounded(60, y, 180, 26, 8, FIELD, edge(id)),
                DATE => {
                    let bg = if mark.date { ACCENT } else { FIELD };
                    rounded(60, y + 6, 14, 14, 4, bg, edge(id));
                    if mark.date {
                        text(59, y, 16, 26, "✓", 0xffffff, DT_CENTER);
                    }
                    text(80, y, 150, 26, "追加日期后缀", 0xeaeaea, DT_LEFT);
                }
                OPACITY | SPACING => {
                    let v = if id == OPACITY {
                        mark.opacity
                    } else {
                        mark.grid.spacing
                    };
                    let dx = ((i32::from(v) - 5) * 130 + 47) / 95;
                    rounded(64, y + 11, 132, 4, 4, 0x5c5959, 0x5c5959);
                    if dx > 0 {
                        rounded(64, y + 11, dx + 1, 4, 4, ACCENT, ACCENT);
                    }
                    rounded(
                        59 + dx,
                        y + 7,
                        12,
                        12,
                        12,
                        ACCENT,
                        if focused && ui.focus == id {
                            0xffffff
                        } else {
                            ACCENT
                        },
                    );
                    text(200, y, 40, 26, &format!("{v}%"), MUTED, DT_RIGHT);
                }
                COLOR => {
                    rounded(60, y + 1, 44, 24, 6, FIELD, edge(id));
                    rounded(64, y + 5, 36, 16, 3, mark.color, mark.color);
                }
                SIZE | ANGLE => {
                    rounded(60, y, 68, 26, 8, FIELD, edge(id));
                    text(109, y, 18, 13, "▴", MUTED, DT_CENTER);
                    text(109, y + 12, 18, 13, "▾", MUTED, DT_CENTER);
                    text(
                        135,
                        y,
                        30,
                        26,
                        if id == SIZE { "px" } else { "°" },
                        MUTED,
                        DT_LEFT,
                    );
                }
                _ => {}
            }
        }
        for (id, x, width, label) in [(CANCEL, 91, 57, "取消"), (APPLY, 156, 84, "添加水印")]
        {
            let fill = match (id, ui.hover == id) {
                (APPLY, true) => 0xf2ae6e,
                (APPLY, false) => 0xda7d31,
                (_, true) => 0x504d4d,
                _ => 0x383636,
            };
            rounded(
                x,
                244,
                width,
                30,
                9,
                fill,
                if ui.focus == id && focused {
                    0xffffff
                } else {
                    fill
                },
            );
            text(x, 244, width, 30, label, 0xffffff, DT_CENTER);
        }
        BitBlt(display, 0, 0, w, h, dc, 0, 0, SRCCOPY) != 0
    });
}
