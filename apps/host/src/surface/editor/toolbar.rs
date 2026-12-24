use super::*;
mod history;
mod icons;
pub(in crate::surface) mod palette;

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
    (Action::Privacy, "一键隐私涂抹"),
    (Action::Pick(Tool::Text), "文字"),
    (Action::Pick(Tool::Serial), "序号"),
    (Action::Pick(Tool::Watermark), "水印"),
    (Action::Pick(Tool::Lens), "放大镜"),
    (Action::Sample, "取色"),
    (Action::Palette, "颜色"),
    (Action::Width(2), "细"),
    (Action::Width(4), "中"),
    (Action::Width(8), "粗"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
    (Action::Long, "长截图"),
    (Action::RecordRegion, "区域录制"),
    (Action::Qr, "二维码识别"),
    (Action::Table, "表格"),
    (Action::Ocr, "识字"),
    (Action::Translate, "翻译"),
    (Action::ImageTranslate, "图片翻译"),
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
const EDGE: i32 = 7;
const SIDE: i32 = 30;
const GAP: i32 = 3;
const DIVIDER: i32 = 10;
const HORIZONTAL_INSET: i32 = 20 + 2 * EDGE;
const VERTICAL_INSET: i32 = 12 + 2 * EDGE + history::SPACE;
type Group = &'static [(Action, &'static str)];
const FILL: Group = &[
    (Action::Param(Parameter::Fill(0)), "空心"),
    (Action::Param(Parameter::Fill(1)), "半透明"),
    (Action::Param(Parameter::Fill(2)), "实心"),
];
const DASH: Group = &[
    (Action::Param(Parameter::Dash(0)), "实线"),
    (Action::Param(Parameter::Dash(1)), "虚线"),
    (Action::Param(Parameter::Dash(2)), "点线"),
];
const RADIUS: Group = &[
    (Action::Param(Parameter::Radius(0)), "直角"),
    (Action::Param(Parameter::Radius(4)), "圆角 4"),
    (Action::Param(Parameter::Radius(8)), "圆角 8"),
];
const HEADS: Group = &[
    (Action::Param(Parameter::StartHead), "起点"),
    (Action::Param(Parameter::EndHead), "终点"),
];
const ALPHA: Group = &[
    (Action::Param(Parameter::Alpha(18)), "淡"),
    (Action::Param(Parameter::Alpha(28)), "中"),
    (Action::Param(Parameter::Alpha(45)), "浓"),
];
const WEIGHT: Group = &[(Action::Param(Parameter::Bold), "粗体")];
fn groups(tool: Tool) -> &'static [Group] {
    match tool {
        Tool::Box => &[FILL, DASH, RADIUS],
        Tool::Ellipse => &[FILL, DASH],
        Tool::Line => &[DASH],
        Tool::Arrow => &[DASH, HEADS],
        Tool::Highlight => &[ALPHA],
        Tool::Text => &[WEIGHT],
        _ => &[],
    }
}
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
    key: (Area, Area, bool, Tool, i32),
    layout: Rc<Strip>,
}

struct Strip {
    outer: Area,
    items: Vec<(Action, &'static str, RECT)>,
    overflow: Vec<(Action, &'static str)>,
    dividers: Vec<RECT>,
}

// More and the output commands stay directly accessible. Only the row
// containing Pin needs a divider between those two groups.
fn output_width(rows: usize) -> i32 {
    let columns = (OUTPUT.len() + 1).div_ceil(rows) as i32;
    columns * (SIDE + GAP) - GAP + DIVIDER
}

fn strip(area: Area, screen: Area, picker: bool, tool: Tool) -> Strip {
    let available = (screen.w - HORIZONTAL_INSET).max(SIDE);
    let max_rows = ((screen.h - VERTICAL_INSET + GAP) / (SIDE + GAP)).max(1) as usize;
    let mut tools = TOOLS
        .iter()
        .copied()
        .filter(|(a, _)| picker || *a != Action::Sample)
        .collect::<Vec<_>>();
    let mut overflow = Vec::new();
    let groups = groups(tool);
    let mut options = Vec::new();
    let mut separators = Vec::new();
    let (mut left, mut y) = (0, 0);
    let mut options_width = 0;
    for &group in groups {
        let group_width = (SIDE + 2) * group.len() as i32 - 2;
        if left > 0 && left + 12 + group_width > available {
            left = 0;
            y += SIDE + GAP;
        }
        if left > 0 {
            separators.push(RECT {
                left: left + 3,
                right: left + 4,
                top: y + 4,
                bottom: y + SIDE - 4,
            });
            left += 10;
        }
        for &(action, label) in group {
            if left + SIDE > available {
                left = 0;
                y += SIDE + GAP;
            }
            options.push((
                action,
                label,
                RECT {
                    left,
                    right: left + SIDE,
                    top: y,
                    bottom: y + SIDE,
                },
            ));
            options_width = options_width.max(left + SIDE);
            left += SIDE + 2;
        }
    }
    let option_rows = if options.is_empty() {
        0
    } else {
        (y / (SIDE + GAP) + 1) as usize
    };
    let required_rows = if available >= output_width(1) { 1 } else { 2 };
    let show_options = option_rows > 0 && option_rows + required_rows <= max_rows;
    let limit = max_rows - if show_options { option_rows } else { 0 };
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
            if left + SIDE + if sep { DIVIDER } else { 0 } > available {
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
                left += DIVIDER;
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
    if !show_options {
        for &group in groups {
            overflow.extend_from_slice(group);
        }
    }
    overflow.extend_from_slice(EXTRA);
    let extra = if show_options { y + SIDE + 4 } else { 0 };
    let h = EDGE * 2 + rows * (SIDE + GAP) - GAP + extra;
    let w = width.max(if show_options { options_width } else { 0 }) + EDGE * 2;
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
    // When the toggle cannot go above the strip, leave space below it.
    let y = if y < history::SPACE + 6 {
        y.min((screen.h - h - history::SPACE - 6).max(6))
    } else {
        y
    };
    // Flip the second row along with the main strip as in capture.css.
    let dy = y + EDGE + if above { extra } else { 0 };
    for r in items.iter_mut().map(|(_, _, r)| r).chain(&mut dividers) {
        r.left += x + EDGE;
        r.right += x + EDGE;
        r.top += dy;
        r.bottom += dy;
    }
    if show_options {
        let top = if above {
            y + EDGE
        } else {
            y + h - EDGE - extra + 4
        };
        for rect in options.iter_mut().map(|(_, _, r)| r).chain(&mut separators) {
            rect.left += x + EDGE;
            rect.right += x + EDGE;
            rect.top += top;
            rect.bottom += top;
        }
        items.extend(options);
        dividers.extend(separators);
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
    c: &Canvas,
) -> impl Iterator<Item = (Action, &'static str, RECT)> {
    c.strip().items.clone().into_iter()
}

#[test]
fn wrapped_strip_and_history_fit_and_hit_at_fractional_dpi() {
    for (w, h) in [(320, 100), (320, 160), (480, 250), (1280, 720)] {
        let screen = Area {
            w,
            h,
            ..Area::default()
        };
        let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
        c.editing = true;
        c.selection = Area {
            x: 23,
            y: 19,
            w: 250,
            h: 120.min(h - 19),
        };
        for dpi in [96, 120, 144, 192] {
            c.editor.strip_dpi = dpi;
            for picker in [false, true] {
                c.editor.show_picker = picker;
                for tool in [
                    Tool::Select,
                    Tool::Arrow,
                    Tool::Box,
                    Tool::Text,
                    Tool::Pen,
                    Tool::Highlight,
                    Tool::Mosaic,
                ] {
                    c.editor.tool = tool;
                    let layout = c.strip();
                    let bar = layout.outer;
                    let toggle = c.history_bounds()[0].unwrap();
                    for a in [bar, toggle] {
                        assert!(
                            a.x >= 0 && a.y >= 0 && a.x + a.w <= w && a.y + a.h <= h,
                            "{a:?} outside {w}x{h} at {dpi} dpi"
                        );
                    }
                    assert!(toggle.y + toggle.h <= bar.y || bar.y + bar.h <= toggle.y);
                    let center = (toggle.x + toggle.w / 2, toggle.y + toggle.h / 2);
                    assert!(c.button(center) == Some(Action::SkipHistory));
                    for &(action, label, r) in &layout.items {
                        assert!(r.left >= bar.x && r.right <= bar.x + bar.w);
                        assert!(r.top >= bar.y && r.bottom <= bar.y + bar.h);
                        let center = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                        assert!(c.button(center) == Some(action), "{label} at {center:?}");
                    }
                    let visible = |a| layout.items.iter().any(|item| item.0 == a);
                    assert!(visible(Action::More) && OUTPUT.iter().all(|&(a, _)| visible(a)));
                    for &(a, label) in TOOLS
                        .iter()
                        .chain(groups(tool).iter().flat_map(|g| g.iter()))
                    {
                        let reachable =
                            visible(a) || layout.overflow.iter().any(|item| item.0 == a);
                        assert_eq!(reachable, picker || a != Action::Sample, "{label}");
                    }
                    if w == 1280 {
                        assert_eq!(c.toolbar_dpi(), dpi);
                        assert!(visible(Action::Palette));
                        assert!(visible(Action::Privacy));
                    }
                }
            }
        }
    }
}

pub(super) fn round(dc: HDC, r: RECT, fill: u32, edge: u32, radius: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    }
}

fn tip_bounds(screen: Area, bar: Area, r: RECT, width: i32) -> RECT {
    let w = (width + 20).min(screen.w);
    let left = ((r.left + r.right - w) / 2).clamp(0, (screen.w - w).max(0));
    let top = if bar.y >= 34 {
        bar.y - 33
    } else {
        (bar.y + bar.h + 5).min(screen.h - 28)
    };
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + 28,
    }
}

fn tooltip(dc: HDC, screen: Area, bar: Area, r: RECT, label: &str) {
    unsafe {
        let mut label = wide(tr(label));
        let mut size = windows_sys::Win32::Foundation::SIZE::default();
        if GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size) == 0 {
            return;
        }
        let mut bounds = tip_bounds(screen, bar, r, size.cx);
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
    fn annotation_color(&self) -> u32 {
        self.current()
            .map_or(self.style.color, |item| item.style.color)
    }

    fn active(&self, action: Action) -> bool {
        let style = self.current().map_or(self.style, |item| item.style);
        match action {
            Action::Pick(t) => !self.sampling && self.tool == t,
            Action::Sample => self.sampling,
            Action::Privacy => self.privacy.is_some(),
            Action::OutputStyle => self.output.enabled,
            Action::Palette => self.palette.is_some(),
            Action::Width(w) => style.width == w,
            Action::Param(p) => style.active(p),
            Action::SkipHistory => self.skip_history,
            _ => false,
        }
    }

    fn disabled(&self, action: Action) -> bool {
        if self.privacy.is_some() {
            return action != Action::Privacy;
        }
        match action {
            Action::Undo => self.cursor == 0,
            Action::Redo => self.redo.is_empty(),
            Action::Arrange | Action::Delete => self.selected.is_none(),
            Action::RecordRegion => self.whiteboard || self.reedit.is_some(),
            Action::Privacy => self.tool == Tool::Watermark,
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
                AppendMenuW(m, flags, 1 + i, wide(tr(label)).as_ptr());
            }
            Some(c.bmp)
        });
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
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
        resize::cursor(hwnd, true);
    }
}

pub(in crate::surface) fn menu(hwnd: HWND, action: Action) {
    match action {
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
    fn toolbar_dpi(&self) -> i32 {
        // On a very small work area cap only the controls' scale, never
        // the image or stroke scale. Prefer the larger of the two fits.
        let fit = |rows| {
            let w = HORIZONTAL_INSET + output_width(rows);
            let h = VERTICAL_INSET + rows as i32 * (SIDE + GAP) - GAP;
            (self.screen.w * 96 / w).min(self.screen.h * 96 / h)
        };
        self.editor.strip_dpi.min(fit(1).max(fit(2))).max(96)
    }

    fn strip(&self) -> Rc<Strip> {
        let tool = self
            .editor
            .current()
            .map_or(self.editor.tool, |item| item.tool);
        let dpi = self.toolbar_dpi();
        let key = (
            self.image_view(),
            self.screen,
            self.editor.show_picker,
            tool,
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
        let mut layout = strip(dip(key.0), dip(self.screen), key.2, tool);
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
    // Buttons, gaps and floating panels all own the mouse. Use the same
    // physical bounds for pointer feedback and for excluding canvas gestures.
    pub(in crate::surface) fn control_cursor(&self, (x, y): Pt) -> Option<*const u16> {
        if self.pinned || !self.editing || self.editor.adjusting.is_some() {
            return None;
        }
        if let Some(panel) = &self.editor.palette {
            return Some(panel.cursor((x, y)));
        }
        let inside = |a: Area| (a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y);
        if self
            .output_panel
            .as_ref()
            .is_some_and(|p| inside(p.bounds()))
        {
            return Some(IDC_ARROW);
        }
        if self.strip_bounds().is_some_and(inside)
            || self.history_bounds().into_iter().flatten().any(inside)
        {
            return Some(
                if self
                    .button((x, y))
                    .is_some_and(|a| !self.editor.disabled(a))
                {
                    IDC_HAND
                } else {
                    IDC_ARROW
                },
            );
        }
        self.editor
            .reedit
            .as_ref()
            .and_then(|s| s.header)
            .filter(|a| inside(*a))
            .map(|_| IDC_ARROW)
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
        if self.history_bounds()[0]
            .is_some_and(|r| (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y))
        {
            return Some(Action::SkipHistory);
        }
        self.strip()
            .items
            .iter()
            .copied()
            .find_map(|(action, _, r)| {
                ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
            })
    }

    pub(super) fn invalidate_strip(&self, hwnd: HWND) {
        let a = self.strip().outer;
        unsafe {
            InvalidateRect(
                hwnd,
                &RECT {
                    left: a.x - 1,
                    top: a.y - 1,
                    right: a.x + a.w + 1,
                    bottom: a.y + a.h + 1,
                },
                0,
            );
        }
    }

    pub(in crate::surface) fn invalidate_hover(&self, hwnd: HWND, action: Option<Action>) {
        let Some(action) = action else {
            return;
        };
        let dirty = |r: RECT| unsafe {
            InvalidateRect(hwnd, &r, 0);
        };
        if action == Action::SkipHistory {
            for a in self.history_bounds().into_iter().flatten() {
                dirty(RECT {
                    left: a.x,
                    top: a.y,
                    right: a.x + a.w,
                    bottom: a.y + a.h,
                });
            }
            return;
        }
        let layout = self.strip();
        if let Some(&(_, label, rect)) = layout.items.iter().find(|(a, _, _)| *a == action) {
            dirty(rect);
            // A conservative bound for the fixed 18 px caption font avoids
            // acquiring another DC to measure text on every mouse transition.
            let width = tr(label).chars().count() as i32 * 24;
            dirty(tip_bounds(self.screen, layout.outer, rect, width));
        }
    }

    fn sample_bounds(&self, (x, y): Pt) -> RECT {
        let left = (x + 18).min(self.screen.w - 370).max(0);
        let top = if y > 50 { y - 34 } else { y + 24 };
        RECT {
            left,
            top,
            right: left + 520,
            bottom: top + 32,
        }
    }

    pub(in crate::surface) fn set_sample(&mut self, hwnd: HWND, next: Option<(Pt, u32)>) {
        if self.editor.sample == next {
            return;
        }
        for (point, _) in [self.editor.sample, next].into_iter().flatten() {
            unsafe {
                InvalidateRect(hwnd, &self.sample_bounds(point), 0);
            }
        }
        self.editor.sample = next;
    }

    pub(in crate::surface) fn hover_button(&mut self, hwnd: HWND, p: Pt) {
        if self.editor.sample.is_some() && (p.0 < 0 || p.1 < 0 || self.control_cursor(p).is_some())
        {
            self.set_sample(hwnd, None);
        }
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
        let previous = self.editor.hover_tool;
        self.invalidate_hover(hwnd, previous);
        if hover == Some(Action::SkipHistory) {
            self.invalidate_hover(hwnd, hover);
        }
        self.editor.hover_tool = hover;
        self.invalidate_hover(hwnd, hover);
        if previous == Some(Action::SkipHistory) {
            self.invalidate_hover(hwnd, previous);
        }
        unsafe {
            if hover.is_some() && previous.is_none() {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
        }
    }

    // The whiteboard opens already selected. Its size chip follows the
    // crop without putting the regular shortcut guide across the drawing.
    pub(in crate::surface) fn size_chip_bounds(&self, area: Area) -> RECT {
        let dpi = self.editor.strip_dpi.max(96);
        let px = |v| (v * dpi + 48) / 96;
        let margin = px(4);
        let height = px(25);
        let width = 160 + px(16);
        let left = area
            .x
            .clamp(margin, (self.screen.w - width - margin).max(margin));
        let top = (area.y - px(27)).max(margin);
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn size_chip(&self, dc: HDC) {
        let area = self.preview();
        let mut bounds = self.size_chip_bounds(area);
        unsafe {
            if RectVisible(dc, &bounds) == 0 {
                return;
            }
            let dpi = self.editor.strip_dpi.max(96);
            let dip = |v| (v * 96 + dpi / 2) / dpi;
            let mut label = wide(&format!("{} × {}", dip(area.w), dip(area.h)));
            let mut size = windows_sys::Win32::Foundation::SIZE::default();
            if GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size) == 0 {
                return;
            }
            bounds.right = bounds.right.min(bounds.left + size.cx + 16 * dpi / 96);
            round(dc, bounds, 0x3d3d3d, 0x3d3d3d, 10 * dpi / 96);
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

    pub(in crate::surface) fn toolbar(&self, dc: HDC) {
        if self.pinned || !self.editing || self.editor.hide_tools {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as _);
            if self.editor.whiteboard {
                self.size_chip(dc);
            }
            if self.editor.adjusting.is_some() {
                RestoreDC(dc, saved);
                return;
            }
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
            let accent = self.editor.annotation_color();
            let dpi = self.toolbar_dpi();
            let mut hint = None;
            for &(action, label, mut r) in &layout.items {
                let hover = self.editor.hover_tool == Some(action);
                if hover && self.editor.pressed.is_none() {
                    hint = Some((r, label));
                }
                if RectVisible(dc, &r) == 0 {
                    continue;
                }
                let selected = self.editor.active(action)
                    || (action == Action::OutputStyle && self.output_panel.is_some());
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
                let drawn = icons::paint(dc, r, action, color, accent, dpi);
                if !drawn {
                    SetTextColor(dc, color);
                    let mut short = wide(&tr(label).chars().take(2).collect::<String>());
                    DrawTextW(
                        dc,
                        short.as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                    );
                }
            }
            history::paint(self, dc);
            if let Some((r, label)) = hint {
                tooltip(dc, self.screen, a, r, label);
            }
            if self.editor.sampling
                && let Some(((x, y), color)) = self.editor.sample
            {
                let label = wide(&format!(
                    "{}   RGB({}, {}, {})   Enter {}",
                    hex(color),
                    color & 255,
                    (color >> 8) & 255,
                    (color >> 16) & 255,
                    tr("复制")
                ));
                SetBkMode(dc, OPAQUE as _);
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                let area = self.sample_bounds((x, y));
                TextOutW(
                    dc,
                    area.left,
                    area.top,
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
