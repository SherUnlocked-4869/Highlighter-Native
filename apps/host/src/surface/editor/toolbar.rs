use super::*;
mod icons;

const TOOLS: &[(Action, &str)] = &[
    (Action::Pick(Tool::Select), "选择"),
    (Action::Pick(Tool::Box), "矩形"),
    (Action::Pick(Tool::Ellipse), "椭圆"),
    (Action::Pick(Tool::Arrow), "箭头"),
    (Action::Pick(Tool::Line), "直线"),
    (Action::Pick(Tool::Pen), "画笔"),
    (Action::Pick(Tool::Highlight), "高亮"),
    (Action::Pick(Tool::Mosaic), "马赛克"),
    (Action::Pick(Tool::Mask), "遮挡"),
    (Action::Pick(Tool::Text), "文字"),
    (Action::Pick(Tool::Serial), "序号"),
    (Action::Pick(Tool::Watermark), "水印"),
    (Action::Pick(Tool::Lens), "放大镜"),
    (Action::Sample, "取色"),
    (Action::Palette, "颜色"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
    (Action::Long, "长截图"),
    (Action::Qr, "二维码识别"),
    (Action::Table, "表格"),
    (Action::Ocr, "识字"),
    (Action::Translate, "翻译"),
    (Action::Document, "文档识别…"),
    (Action::Annotate, "文字标注"),
    (Action::ConvertMenu, "图片转文档"),
];
const OUTPUT: &[(Action, &str)] = &[
    (Action::Pin, "贴图"),
    (Action::LivePin, "实时贴图"),
    (Action::Save, "保存"),
    (Action::Pdf, "导出 PDF"),
    (Action::OutputStyle, "成品样式"),
    (Action::Copy, "复制"),
    (Action::Close, "关闭"),
];
const COLORS: &[(Action, &str)] = &[
    (Action::Color(0x303bff), "红色    #FF3B30"),
    (Action::Color(0x0095ff), "橙色    #FF9500"),
    (Action::Color(0x00ccff), "黄色    #FFCC00"),
    (Action::Color(0x59c734), "绿色    #34C759"),
    (Action::Color(0xff8716), "蓝色    #1687FF"),
    (Action::Color(0x111111), "黑色    #111111"),
    (Action::Color(0xffffff), "白色    #FFFFFF"),
];

const EDGE: i32 = 7;
const SIDE: i32 = 30;
const GAP: i32 = 3;
const WIDTHS: &[(Action, &str)] = &[
    (Action::Width(2), "线宽 2"),
    (Action::Width(4), "线宽 4"),
    (Action::Width(8), "线宽 8"),
];
const EXTRA: &[(Action, &str)] = &[
    (Action::Arrange, "层级"),
    (Action::Delete, "删除"),
    (Action::Collect, "收图"),
    (Action::Recognize, "收录识字"),
    (Action::Split, "拆图…"),
];

fn separator(a: Action) -> bool {
    matches!(
        a,
        Action::Sample | Action::Undo | Action::Long | Action::Pin
    )
}

pub(super) struct CachedStrip {
    key: (Area, Area, bool, bool, i32),
    layout: Rc<Strip>,
}

struct Strip {
    outer: Area,
    items: Vec<(Action, &'static str, RECT)>,
    overflow: Vec<(Action, &'static str)>,
    dividers: Vec<RECT>,
}

fn strip(area: Area, screen: Area, picker: bool, options: bool) -> Strip {
    let available = (screen.w - 20 - EDGE * 2).max(SIDE);
    let max_rows = ((screen.h - 12 - 2 * EDGE + GAP) / (SIDE + GAP)).max(1) as usize;
    let mut tools = TOOLS
        .iter()
        .copied()
        .filter(|(a, _)| picker || *a != Action::Sample)
        .collect::<Vec<_>>();
    let mut overflow = Vec::new();
    let show_width = options && max_rows > 1 && available >= SIDE * 3 + GAP * 2;
    let limit = max_rows - usize::from(show_width);
    // Keep the same groups and three-pixel gaps, wrapping on a narrow
    // display. Only move tools into More when complete rows cannot fit.
    let mut items = Vec::new();
    let mut dividers = Vec::new();
    let (width, rows) = loop {
        let (mut left, mut row, mut width) = (0, 0i32, 0);
        items.clear();
        dividers.clear();
        for &(action, label) in tools
            .iter()
            .chain(std::iter::once(&(Action::More, "更多")))
            .chain(OUTPUT)
        {
            let sep = left > 0 && (separator(action) || (!picker && action == Action::Palette));
            if left + SIDE + if sep { 10 } else { 0 } > available {
                row += 1;
                left = 0;
            }
            let top = row * (SIDE + GAP);
            if left > 0 && sep {
                dividers.push(RECT {
                    left: left + 3,
                    right: left + 4,
                    top: top + 4,
                    bottom: top + 26,
                });
                left += 10;
            }
            let r = RECT {
                left,
                top,
                right: left + SIDE,
                bottom: top + SIDE,
            };
            width = width.max(r.right);
            items.push((action, label, r));
            left += SIDE + GAP;
        }
        if row as usize + 1 <= limit || tools.is_empty() {
            break (width, row + 1);
        }
        if let Some(t) = tools.pop() {
            overflow.insert(0, t);
        }
    };
    if !show_width {
        overflow.extend_from_slice(WIDTHS);
    }
    overflow.extend_from_slice(EXTRA);
    let h = EDGE * 2 + rows * (SIDE + GAP) - GAP + if show_width { SIDE + 4 } else { 0 };
    let w = width + EDGE * 2;
    let x = (area.x + area.w - w).clamp(6, (screen.w - w - 6).max(6));
    let below = area.y + area.h + 10;
    let above = below + h > screen.h - 6 && area.y - 10 - h >= 6;
    let y = if below + h <= screen.h - 6 {
        below
    } else if above {
        area.y - 10 - h
    } else {
        (area.y + area.h - h - 10).clamp(6, (screen.h - h - 6).max(6))
    };
    // Flip the second row along with the main strip as in capture.css.
    let dy = y + EDGE + if show_width && above { SIDE + 4 } else { 0 };
    for r in items.iter_mut().map(|(_, _, r)| r).chain(&mut dividers) {
        r.left += x + EDGE;
        r.right += x + EDGE;
        r.top += dy;
        r.bottom += dy;
    }
    if show_width {
        let top = if above { y + EDGE } else { y + h - EDGE - SIDE };
        for (i, &(a, label)) in WIDTHS.iter().enumerate() {
            let left = x + EDGE + i as i32 * (SIDE + GAP);
            items.push((
                a,
                label,
                RECT {
                    left,
                    top,
                    right: left + SIDE,
                    bottom: top + SIDE,
                },
            ));
        }
    }
    Strip {
        outer: Area { x, y, w, h },
        items,
        overflow,
        dividers,
    }
}

#[cfg(test)]
pub(in crate::surface) fn buttons(
    a: Area,
    screen: Area,
) -> impl Iterator<Item = (Action, &'static str, RECT)> {
    strip(a, screen, true, false).items.into_iter()
}

fn round(dc: HDC, r: RECT, fill: u32, edge: u32, radius: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    }
}

fn tooltip(dc: HDC, screen: Area, bar: Area, r: RECT, label: &str) {
    unsafe {
        let mut label = wide(label);
        let mut size = windows_sys::Win32::Foundation::SIZE::default();
        if GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size) == 0 {
            return;
        }
        let w = (size.cx + 20).min(screen.w);
        let left = ((r.left + r.right - w) / 2).clamp(0, (screen.w - w).max(0));
        let top = if bar.y >= 34 {
            bar.y - 33
        } else {
            (bar.y + bar.h + 5).min(screen.h - 28)
        };
        let mut bounds = RECT {
            left,
            top,
            right: left + w,
            bottom: top + 28,
        };
        round(dc, bounds, 0x2b2520, 0x5c5148, 10);
        SetTextColor(dc, 0xffffff);
        DrawTextW(
            dc,
            label.as_mut_ptr(),
            -1,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

impl Editor {
    fn active(&self, action: Action) -> bool {
        let style = self.current().map_or(self.style, |item| item.style);
        match action {
            Action::Pick(t) => !self.sampling && self.tool == t,
            Action::Sample => self.sampling,
            Action::OutputStyle => self.output.enabled,
            Action::Color(c) => style.color == c,
            Action::Width(w) => style.width == w,
            _ => false,
        }
    }

    fn disabled(&self, action: Action) -> bool {
        match action {
            Action::Undo => self.cursor == 0,
            Action::Redo => self.redo.is_empty(),
            Action::Arrange | Action::Delete => self.selected.is_none(),
            _ => transfer(action) && session::waiting(),
        }
    }
}

fn popup(hwnd: HWND, choices: &[(Action, &str)]) {
    if !session::foreground(hwnd) {
        return;
    }
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let token = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            for (i, &(action, label)) in choices.iter().enumerate() {
                let flags = if c.editor.disabled(action) {
                    MF_GRAYED
                } else if c.editor.active(action) {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(m, flags, 1 + i, wide(label).as_ptr());
            }
            Some(c.bmp)
        });
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        let choice = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_WORKAREA,
            p.x,
            p.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(m);
        if choice > 0
            && session::foreground(hwnd)
            && CANVASES.with_borrow(|all| {
                all.get(&hwnd)
                    .is_some_and(|c| !c.pinned && Some(c.bmp) == token)
            })
            && let Some(&(action, _)) = choices.get(choice as usize - 1)
        {
            execute(hwnd, action);
        }
    }
}

pub(in crate::surface) fn menu(hwnd: HWND, action: Action) {
    match action {
        Action::Palette => popup(hwnd, COLORS),
        Action::ConvertMenu => popup(
            hwnd,
            &[
                (Action::Convert(false), "转为 Markdown"),
                (Action::Convert(true), "转为 HTML"),
            ],
        ),
        Action::Arrange => popup(
            hwnd,
            &[
                (Action::Layer(2048), "置于顶层"),
                (Action::Layer(1), "上移一层"),
                (Action::Layer(-1), "下移一层"),
                (Action::Layer(-2048), "置于底层"),
            ],
        ),
        Action::More => {
            let overflow =
                CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| c.strip().overflow.clone()));
            if let Some(items) = overflow {
                popup(hwnd, &items);
            }
        }
        _ => {}
    }
}

pub(in crate::surface) fn pin_menu(hwnd: HWND) {
    popup(
        hwnd,
        &[
            (Action::Pin, "贴图"),
            (Action::PinCopy, "贴图并复制"),
            (Action::Split, "拆图…"),
        ],
    );
}

impl Canvas {
    fn strip(&self) -> Rc<Strip> {
        let tool = self
            .editor
            .current()
            .map_or(self.editor.tool, |item| item.tool);
        let options = matches!(
            tool,
            Tool::Box
                | Tool::Ellipse
                | Tool::Arrow
                | Tool::Line
                | Tool::Pen
                | Tool::Highlight
                | Tool::Mosaic
                | Tool::Text
        );
        let dpi = self.editor.strip_dpi.max(96);
        let key = (
            self.image_view(),
            self.screen,
            self.editor.show_picker,
            options,
            dpi,
        );
        let mut cache = self.editor.strip_cache.borrow_mut();
        if let Some(entry) = cache.as_ref().filter(|entry| entry.key == key) {
            return entry.layout.clone();
        }
        // One layout drives painting, hover, the popup anchor, pointer
        // capture and the region used by the pin re-annotation window.
        let dip = |r: Area| Area {
            x: r.x * 96 / dpi,
            y: r.y * 96 / dpi,
            w: r.w * 96 / dpi,
            h: r.h * 96 / dpi,
        };
        let mut layout = strip(dip(key.0), dip(self.screen), key.2, options);
        let px = |v: i32| (v * dpi + 48) / 96;
        for rect in layout
            .items
            .iter_mut()
            .map(|(_, _, r)| r)
            .chain(&mut layout.dividers)
        {
            rect.left = px(rect.left);
            rect.top = px(rect.top);
            rect.right = px(rect.right);
            rect.bottom = px(rect.bottom);
        }
        let a = layout.outer;
        layout.outer = Area {
            x: px(a.x),
            y: px(a.y),
            w: px(a.x + a.w) - px(a.x),
            h: px(a.y + a.h) - px(a.y),
        };
        let layout = Rc::new(layout);
        *cache = Some(CachedStrip {
            key,
            layout: layout.clone(),
        });
        layout
    }

    pub(in crate::surface) fn strip_bounds(&self) -> Option<Area> {
        (!self.editor.hide_tools).then(|| self.strip().outer)
    }
    pub(in crate::surface) fn style_anchor(&self) -> Option<RECT> {
        self.strip()
            .items
            .iter()
            .copied()
            .find_map(|(a, _, r)| (a == Action::OutputStyle).then_some(r))
    }
    pub(in crate::surface) fn button(&self, (x, y): Pt) -> Option<Action> {
        if self.pinned {
            return self.editor.recognition.button(self.screen, (x, y));
        }
        if !self.editing || self.editor.hide_tools {
            return None;
        }
        self.strip()
            .items
            .iter()
            .copied()
            .find_map(|(action, _, r)| {
                ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
            })
    }

    pub(in crate::surface) fn hover_button(&mut self, hwnd: HWND, p: Pt) {
        if self.pinned || !self.editing || self.editor.busy() || self.editor.adjusting.is_some() {
            return;
        }
        let hover = if p.0 < 0 || p.1 < 0 {
            None
        } else {
            self.button(p)
        };
        if self.editor.hover_tool == hover {
            return;
        }
        self.editor.hover_tool = hover;
        unsafe {
            if hover.is_some() {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            if let Some(a) = self.strip_bounds() {
                let dirty = RECT {
                    left: 0,
                    top: a.y - 36,
                    right: self.screen.w,
                    bottom: a.y + a.h + 36,
                };
                InvalidateRect(hwnd, &dirty, 0);
            }
        }
    }

    pub(in crate::surface) fn toolbar(&self, dc: HDC) {
        if self.pinned || !self.editing || self.editor.hide_tools || self.editor.adjusting.is_some()
        {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as _);
            let layout = self.strip();
            let a = layout.outer;
            round(
                dc,
                RECT {
                    left: a.x,
                    top: a.y,
                    right: a.x + a.w,
                    bottom: a.y + a.h,
                },
                0x201d1c,
                0x433f3d,
                18,
            );
            SetDCBrushColor(dc, 0x44403f);
            for r in &layout.dividers {
                FillRect(dc, r, GetStockObject(DC_BRUSH));
            }
            let accent = self
                .editor
                .current()
                .map_or(self.editor.style.color, |item| item.style.color);
            let mut hint = None;
            for &(action, label, mut r) in &layout.items {
                let selected = self.editor.active(action)
                    || (action == Action::OutputStyle && self.output_panel.is_some());
                let hover = self.editor.hover_tool == Some(action);
                let fill = if action == Action::Copy {
                    Some(if hover { 0xc27420 } else { 0xaf6218 })
                } else if selected || self.editor.pressed == Some(action) {
                    Some(0x514a47)
                } else if hover {
                    Some(0x403b39)
                } else {
                    None
                };
                if let Some(color) = fill {
                    round(dc, r, color, color, 10);
                }
                let color = if self.editor.disabled(action) {
                    0x898481
                } else if selected || hover {
                    0xffffff
                } else {
                    0xe8e8e8
                };
                let saved_icon = SaveDC(dc);
                let drawn = saved_icon != 0 && icons::paint(dc, r, action, color, accent);
                if saved_icon != 0 {
                    RestoreDC(dc, saved_icon);
                }
                if !drawn {
                    SetTextColor(dc, color);
                    let mut short = wide(&label.chars().take(2).collect::<String>());
                    DrawTextW(
                        dc,
                        short.as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                    );
                }
                if hover && self.editor.pressed.is_none() {
                    hint = Some((r, label));
                }
            }
            if let Some((r, label)) = hint {
                tooltip(dc, self.screen, a, r, label);
            }
            if self.editor.sampling
                && let Some(((x, y), color)) = self.editor.sample
            {
                let label = wide(&format!(
                    "{}   RGB({}, {}, {})   Enter 复制",
                    hex(color),
                    color & 255,
                    (color >> 8) & 255,
                    (color >> 16) & 255
                ));
                SetBkMode(dc, OPAQUE as _);
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                TextOutW(
                    dc,
                    (x + 18).min(self.screen.w - 370).max(0),
                    if y > 50 { y - 34 } else { y + 24 },
                    label.as_ptr(),
                    label.len() as i32 - 1,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}

pub(in crate::surface) fn hex(color: u32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        color & 255,
        (color >> 8) & 255,
        (color >> 16) & 255
    )
}
