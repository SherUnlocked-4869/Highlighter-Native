use super::*;
use platform_win::appearance::{Tones, colorref};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW,
};

const W: i32 = 286;
const H: i32 = 480;
const ROW: i32 = 25;
const TOP: i32 = 170;
const LEFT: i32 = 102;
const RIGHT: i32 = 222;
const PREVIEW_W: i32 = 260;
const PREVIEW_H: i32 = 96;
const LABELS: [&str; 12] = [
    "留白",
    "圆角",
    "背景色",
    "背景不透明度",
    "边框",
    "边框颜色",
    "阴影",
    "模糊",
    "水平偏移",
    "垂直偏移",
    "阴影颜色",
    "阴影不透明度",
];
const NAMES: [&str; 3] = ["原图", "浅色卡片", "深色卡片"];

// All coordinates in the panel are client pixels. The snapshot only exists
// while opening the panel. Dragging never re-rasterizes the full screenshot.
pub(in crate::surface) struct Panel {
    x: i32,
    y: i32,
    h: i32,
    scroll: i32,
    thumbnail: Vec<[u8; 4]>,
    drag: Option<(usize, Style)>,
    focused: Option<usize>,
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn fill(dc: HDC, box_: RECT, color: u32) {
    unsafe {
        SetDCBrushColor(dc, colorref(color));
        FillRect(dc, &box_, GetStockObject(DC_BRUSH));
    }
}
fn label(dc: HDC, mut bounds: RECT, text: &str, align: u32, color: u32) {
    let mut text = wide(tr(text));
    unsafe {
        SetTextColor(dc, colorref(color));
        DrawTextW(
            dc,
            text.as_mut_ptr(),
            -1,
            &mut bounds,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}
fn slider(s: &mut Style, row: usize) -> Option<(&mut i32, i32, i32)> {
    Some(match row {
        0 => (&mut s.padding, 0, 512),
        1 => (&mut s.radius, 0, 512),
        3 => (&mut s.opacity, 0, 100),
        4 => (&mut s.border, 0, 64),
        7 => (&mut s.blur, 0, 256),
        8 => (&mut s.dx, -256, 256),
        9 => (&mut s.dy, -256, 256),
        11 => (&mut s.density, 0, 100),
        _ => return None,
    })
}
fn color(s: &mut Style, row: usize) -> Option<&mut u32> {
    match row {
        2 => Some(&mut s.background),
        5 => Some(&mut s.line),
        10 => Some(&mut s.shade),
        _ => None,
    }
}

impl Style {
    // Check the panel's actual limits before geometry uses persisted values.
    pub(in crate::surface) fn valid_for_history(mut self) -> bool {
        (0..LABELS.len()).all(|row| {
            if let Some((value, low, high)) = slider(&mut self, row) {
                return (low..=high).contains(value);
            }
            color(&mut self, row).is_none_or(|value| *value <= 0xffffff)
        })
    }
}

fn choose_color(hwnd: HWND, old: u32) -> Option<u32> {
    let mut custom = [0u32; 16];
    let mut choose = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: colorref(old),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    (unsafe { ChooseColorW(&mut choose) } != 0).then(|| colorref(choose.rgbResult))
}

impl Panel {
    pub(in crate::surface) fn bounds(&self) -> Area {
        Area {
            x: self.x,
            y: self.y,
            w: W,
            h: self.h,
        }
    }
    fn new(c: &Canvas) -> Option<Self> {
        let anchor = c.style_anchor()?;
        let h = H.min(c.screen.h - 16).max(1);
        let x = (anchor.right - W).clamp(8, (c.screen.w - W - 8).max(8));
        // A wrapped toolbar and its tool properties can span more than the
        // trigger's row. Avoid the whole group when there is room.
        let strip = c.strip_bounds()?;
        let above = strip.y - h - 8;
        let y = if above >= 8 {
            above
        } else {
            (strip.y + strip.h + 8).min(c.screen.h - h - 8).max(0)
        };
        let snapshot = Snapshot::render(c)?;
        let (w, height, data) = snapshot.frame();
        let mut thumbnail = Vec::with_capacity((PREVIEW_W * PREVIEW_H) as usize);
        for y in 0..PREVIEW_H {
            let sy = height - 1 - (y as u32 * height / PREVIEW_H as u32);
            for x in 0..PREVIEW_W {
                let sx = x as u32 * w / PREVIEW_W as u32;
                let i = ((sy * w + sx) * 4) as usize;
                thumbnail.push([data[i], data[i + 1], data[i + 2], 255]);
            }
        }
        Some(Self {
            x,
            y,
            h,
            scroll: 0,
            thumbnail,
            drag: None,
            focused: None,
        })
    }
    fn preview(&self, dc: HDC, plan: Plan, tones: &Tones) {
        let scale = (PREVIEW_W as f32 / plan.w as f32)
            .min(PREVIEW_H as f32 / plan.h as f32)
            .min(1.);
        let origin_x = (PREVIEW_W as f32 - plan.w as f32 * scale) / 2.;
        let origin_y = (PREVIEW_H as f32 - plan.h as f32 * scale) / 2.;
        let mut image = Vec::with_capacity((PREVIEW_W * PREVIEW_H) as usize);
        for y in 0..PREVIEW_H {
            for x in 0..PREVIEW_W {
                let w = (x as f32 + 0.5 - origin_x) / scale;
                let h = (y as f32 + 0.5 - origin_y) / scale;
                let checker = if (x / 6 + y / 6) % 2 == 0 {
                    tones.divider
                } else {
                    tones.raised
                };
                let [b, g, r, _] = u32::to_le_bytes(checker);
                let mut pixel = [b, g, r, 255];
                if w >= 0. && w < plan.w as f32 && h >= 0. && h < plan.h as f32 {
                    let a = plan.content;
                    let (sx, sy) = (w - a.x as f32, h - a.y as f32);
                    let u = ((sx * PREVIEW_W as f32 / a.w as f32) as i32).clamp(0, PREVIEW_W - 1);
                    let v = ((sy * PREVIEW_H as f32 / a.h as f32) as i32).clamp(0, PREVIEW_H - 1);
                    let source = self.thumbnail[(v * PREVIEW_W + u) as usize];
                    let top = if plan.s.enabled {
                        plan.pixel(sx, sy, source, scale)
                    } else {
                        source
                    };
                    pixel = over(pixel, u32::from_le_bytes(top), top[3] as f32 / 255.);
                }
                image.push(pixel);
            }
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: PREVIEW_W,
                biHeight: -PREVIEW_H,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetDIBitsToDevice(
                dc,
                13,
                66,
                PREVIEW_W as u32,
                PREVIEW_H as u32,
                0,
                0,
                0,
                PREVIEW_H as u32,
                image.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    }
    pub(in crate::surface) fn paint(&self, dc: HDC, c: &Canvas) {
        let theme = &c.editor.toolbar_theme;
        let tones = &theme.tones;
        let mut style = self.drag.map(|(_, s)| s).unwrap_or(c.editor.output);
        let plan = style.plan(c.selection);
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        unsafe {
            if IntersectClipRect(dc, self.x, self.y, self.x + W, self.y + self.h) <= 1 {
                RestoreDC(dc, saved);
                return;
            }
            OffsetViewportOrgEx(dc, self.x, self.y - self.scroll, null_mut());
            SetBkMode(dc, TRANSPARENT as _);
        }
        // The existing controls and hit targets here use physical pixels.
        editor::select_toolbar_font(dc, 96);
        let round = |bounds, fill, edge, radius| {
            editor::round(dc, bounds, colorref(fill), colorref(edge), 2 * radius)
        };
        round(
            rect(0, self.scroll, W, self.h),
            tones.surface,
            tones.divider,
            theme.radius,
        );
        label(dc, rect(12, 6, 91, 22), "成品样式", DT_LEFT, tones.ink);
        label(
            dc,
            rect(104, 6, 169, 22),
            &format!("{} {} × {}", tr("成品尺寸"), plan.w, plan.h),
            DT_RIGHT,
            tones.secondary,
        );
        for (i, name) in NAMES.iter().enumerate() {
            let active = style == Style::preset(i as u32);
            let x = 13 + i as i32 * 88;
            let button = theme.button(false, active, false, false, false);
            let bounds = rect(x, 33, 84, 26);
            round(
                bounds,
                if active { button.fill } else { tones.raised },
                if active { button.edge } else { tones.divider },
                theme.button_radius,
            );
            label(dc, bounds, name, DT_CENTER, button.ink);
        }
        self.preview(dc, plan, tones);
        let primary = theme.button(true, false, false, false, false);
        for (i, name) in LABELS.iter().enumerate() {
            let y = TOP + ROW * i as i32;
            label(dc, rect(13, y, 88, ROW), name, DT_LEFT, tones.ink);
            if let Some((v, lo, hi)) = slider(&mut style, i) {
                let x = LEFT + (*v - lo) * (RIGHT - LEFT) / (hi - lo);
                fill(dc, rect(LEFT, y + 11, RIGHT - LEFT, 3), tones.divider);
                fill(dc, rect(LEFT, y + 11, x - LEFT, 3), tones.primary);
                if self.focused == Some(i) {
                    round(rect(x - 8, y + 4, 17, 17), tones.surface, tones.link, 9);
                }
                round(rect(x - 6, y + 6, 13, 13), primary.fill, primary.edge, 7);
                let unit = if hi == 100 { "%" } else { "px" };
                label(
                    dc,
                    rect(225, y, 49, ROW),
                    &format!("{v}{unit}"),
                    DT_RIGHT,
                    tones.secondary,
                );
            } else if let Some(v) = color(&mut style, i) {
                round(
                    rect(LEFT, y + 2, 44, 21),
                    *v,
                    tones.outline,
                    theme.button_radius,
                );
            } else {
                round(
                    rect(LEFT, y + 5, 14, 14),
                    if style.shadow {
                        primary.fill
                    } else {
                        tones.surface
                    },
                    if style.shadow {
                        primary.edge
                    } else {
                        tones.outline
                    },
                    theme.button_radius.min(4),
                );
                if style.shadow {
                    label(dc, rect(LEFT, y + 1, 14, 23), "✓", DT_CENTER, primary.ink);
                }
                label(
                    dc,
                    rect(LEFT + 21, y, 112, ROW),
                    "启用阴影",
                    DT_LEFT,
                    tones.ink,
                );
            }
        }
        if self.h < H {
            let margin = theme.radius.min(self.h / 4);
            let track = self.h - 2 * margin;
            let top = self.scroll + margin + self.scroll * track / H;
            round(
                rect(W - 5, top, 3, (track * self.h / H).max(1)),
                tones.outline,
                tones.outline,
                2,
            );
        }
        unsafe {
            RestoreDC(dc, saved);
        }
    }
    fn track(&mut self, x: i32) {
        if let Some((row, s)) = &mut self.drag
            && let Some((v, lo, hi)) = slider(s, *row)
        {
            *v = lo
                + ((x - self.x - LEFT).clamp(0, RIGHT - LEFT) * (hi - lo) + (RIGHT - LEFT) / 2)
                    / (RIGHT - LEFT);
            s.enabled = true;
        }
    }
}

#[test]
fn themed_panel_preserves_the_output_colors_and_avoids_both_toolbar_rows() {
    use platform_win::appearance::ToolbarTheme;
    let screen = Area {
        w: 1024,
        h: 800,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(220)).unwrap();
    let dest = Canvas::allocate_dib(screen, BitmapSource::Fill(0)).unwrap();
    c.editing = true;
    c.editor.tool = Tool::Box;
    c.editor.strip_dpi = 96;
    c.selection = Area {
        x: 20,
        y: 20,
        w: 900,
        h: 100,
    };
    let strip = c.strip_bounds().unwrap();
    for dark in [false, true] {
        let t = Tones::resolve(dark, 0x7357bf);
        c.editor.toolbar_theme = ToolbarTheme::new(t, 13, false);
        let style = Style::preset(if dark { 1 } else { 2 });
        c.editor.output = style;
        let panel = Panel::new(&c).unwrap();
        assert!(panel.y > strip.y + strip.h);
        panel.paint(dest.dc, &c);
        let at = |x, y| unsafe { GetPixel(dest.dc, panel.x + x, panel.y + y) };
        assert_eq!(at(6, 80), colorref(t.surface));
        assert_eq!(
            at(LEFT + 22, TOP + ROW * 2 + 12),
            colorref(style.background)
        );
        assert!(c.editor.output == style);
    }
}

pub(in crate::surface) fn toggle(hwnd: HWND) {
    update(hwnd, |c| {
        if c.output_panel.take().is_none() {
            c.output_panel = Panel::new(c);
            if c.output_panel.is_none() {
                c.editor.status = Some("无法生成成品预览");
            }
        }
    });
}

fn apply(c: &mut Canvas, style: Style) {
    if style.plan(c.selection).overflow {
        c.editor.finish_style(Style::default());
        c.editor.status = Some(TOO_LARGE);
    } else {
        c.editor.finish_style(style);
    }
}

pub(in crate::surface) fn event(hwnd: HWND, msg: u32, wp: usize, (x, y): Pt) -> bool {
    if !matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_RBUTTONDOWN
            | WM_KEYDOWN
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
    ) {
        return false;
    }
    let mut consumed = false;
    let mut repaint = false;
    let mut capture = false;
    let mut release = false;
    let mut picker = None;
    let mut preset = None;
    update(hwnd, |c| {
        let Some(panel) = &mut c.output_panel else {
            return;
        };
        let local = (x - panel.x, y - panel.y + panel.scroll);
        let inside = (0..W).contains(&local.0) && (0..panel.h).contains(&(y - panel.y));
        let mut next = None;
        match msg {
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                repaint = panel.drag.take().is_some();
                return;
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                release = panel.drag.is_some();
                c.output_panel = None;
                consumed = true;
                repaint = true;
                return;
            }
            WM_KEYDOWN
                if matches!(wp as u16, VK_LEFT | VK_RIGHT | VK_DOWN | VK_UP)
                    && panel.focused.is_some() =>
            {
                let mut s = c.editor.output;
                if let Some((v, lo, hi)) = slider(&mut s, panel.focused.unwrap()) {
                    *v = (*v
                        + if matches!(wp as u16, VK_LEFT | VK_DOWN) {
                            -1
                        } else {
                            1
                        })
                    .clamp(lo, hi);
                    s.enabled = true;
                    next = Some(s);
                }
            }
            WM_KEYDOWN => {
                if matches!(wp as u16, VK_CONTROL | VK_SHIFT | VK_Z | VK_Y) {
                    return;
                }
                c.output_panel = None;
                repaint = true;
                return;
            }
            WM_MOUSEWHEEL => {
                let delta = (wp >> 16) as i16 as i32;
                panel.scroll = (panel.scroll - delta.signum() * 50).clamp(0, H - panel.h);
            }
            WM_MOUSEMOVE if panel.drag.is_some() => panel.track(x),
            WM_MOUSEMOVE => {
                consumed = inside;
                return;
            }
            WM_LBUTTONUP if panel.drag.is_some() => {
                panel.track(x);
                next = panel.drag.take().map(|(_, s)| s);
                release = true;
            }
            WM_LBUTTONUP => {
                consumed = inside;
                return;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN if !inside => {
                consumed = c.button((x, y)) == Some(Action::OutputStyle);
                c.output_panel = None;
                repaint = true;
                return;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                panel.focused = None;
                if (33..59).contains(&local.1) && (13..273).contains(&local.0) {
                    let id = ((local.0 - 13) / 88) as u32;
                    preset = Some(id);
                    next = Some(Style::preset(id));
                } else if (TOP..TOP + ROW * 12).contains(&local.1) {
                    let row = ((local.1 - TOP) / ROW) as usize;
                    let mut s = c.editor.output;
                    if slider(&mut s, row).is_some() && (LEFT - 6..=RIGHT + 6).contains(&local.0) {
                        panel.focused = Some(row);
                        panel.drag = Some((row, s));
                        panel.track(x);
                        capture = true;
                    } else if let Some(v) = color(&mut s, row)
                        && (LEFT..LEFT + 44).contains(&local.0)
                    {
                        picker = Some((c.bmp, row, *v));
                    } else if row == 6 && (LEFT..LEFT + 110).contains(&local.0) {
                        s.shadow = !s.shadow;
                        s.enabled = true;
                        next = Some(s);
                    }
                }
            }
            _ => {}
        }
        if let Some(s) = next {
            apply(c, s);
        }
        consumed = true;
        repaint = true;
    });
    // Native dialogs, capture changes and invalidation can synchronously
    // dispatch back into the surface. Never hold CANVASES across these calls.
    if let Some(id) = preset
        && !crate::preferences::set(PRESET, id)
    {
        update(hwnd, |c| {
            c.editor.status = Some("成品预设未保存，仅本次有效")
        });
    }
    if let Some((token, row, old)) = picker
        && let Some(chosen) = choose_color(hwnd, old)
    {
        update(hwnd, |c| {
            let mut s = c.editor.output;
            if c.bmp == token
                && c.output_panel.is_some()
                && let Some(v) = color(&mut s, row)
            {
                *v = chosen;
                s.enabled = true;
                apply(c, s);
            }
        });
    }
    unsafe {
        if capture {
            SetCapture(hwnd);
        }
        if release && GetCapture() == hwnd {
            ReleaseCapture();
        }
        if repaint {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
    consumed
}
