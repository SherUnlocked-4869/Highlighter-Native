use super::*;
use platform_win::appearance::colorref;
pub(in crate::surface) mod chooser;
mod corners;
mod direct;
mod history;
mod mode;
mod pins;
mod probes;
use crate::settings::pinned_tools::Slots;
use mode::Mode;
mod icons;
pub(super) mod text;
use text::{CENTER, Text};
pub(in crate::surface) mod palette;
#[cfg(test)]
mod tests;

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
    (Action::Ocr, "本机识字"),
    (Action::Translate, "翻译 · 发送识别文字和指令"),
    (Action::ImageTranslate, "图片翻译 · 发送选区图片"),
    (Action::Document, "文档识别 · 多图预览…"),
    (Action::Annotate, "文字标注"),
    (Action::ConvertMenu, "快速转文档 · 预览后确认发送图片"),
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
// Keep the actual labels in TOOLS and OUTPUT so hover, hit testing and
// menu items cannot diverge between layouts.
const SIMPLE_TOOLS: [Action; 7] = [
    Action::Pick(Tool::Select), Action::Pick(Tool::Box), Action::Pick(Tool::Arrow),
    Action::Pick(Tool::Text), Action::Pick(Tool::Mask), Action::Undo, Action::Ocr,
];
const SIMPLE_OUTPUT: [Action; 4] = [Action::Pin, Action::Save, Action::Copy, Action::Close];

const EDGE: i32 = 6;
const GAP: i32 = 2;
const DIVIDER: i32 = 10;
const PANEL_GAP: i32 = 6;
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
    (Action::ReviewCopy, "分享前复核…"),
    (Action::Measure, "量间距"),
    (Action::Arrange, "层级"),
    (Action::Delete, "删除"),
    (Action::Collect, "收图"),
    (Action::Recognize, "收录识字"),
    (Action::Todo, "识字转待办"),
    (Action::Split, "拆图…"),
];

fn separator(a: Action) -> bool {
    matches!(
        a,
        Action::Sample | Action::Undo | Action::Long | Action::Pin
    )
}

#[derive(PartialEq)]
struct StripKey {
    view: Area,
    screen: Area,
    picker: bool,
    tool: Tool,
    dpi: i32,
    side: i32,
    pins: Option<pins::Layout>,
    mode: Mode,
    direct: bool,
    history_controls: bool,
}

pub(super) struct CachedStrip {
    key: StripKey,
    layout: Rc<Strip>,
}

struct Strip {
    // The envelope positions adjacent popups. Only the two actual panels
    // are painted, included in a pin's window region, and own the mouse.
    outer: Area,
    main: Area,
    properties: Option<Area>,
    // Capture-only metadata row. The reserved properties footprint is
    // never a paint or hit target when there are no options.
    info: Option<Area>,
    captions: Vec<(&'static str, RECT)>,
    items: Vec<(Action, &'static str, RECT)>,
    overflow: Vec<(Action, &'static str)>,
    dividers: Vec<RECT>,
}

fn caption(action: Action) -> &'static str {
    use platform_win::locale::pick;
    match action {
        Action::Param(Parameter::Fill(_)) => pick("填充", "Fill", "填充"),
        Action::Param(Parameter::Dash(_)) => pick("线型", "Line", "線型"),
        Action::Param(Parameter::Radius(_)) => pick("圆角", "Radius", "圓角"),
        Action::Param(Parameter::StartHead) => pick("端点", "Ends", "端點"),
        Action::Param(Parameter::Alpha(_)) => pick("浓度", "Opacity", "濃度"),
        Action::Param(Parameter::Bold) => pick("字重", "Weight", "字重"),
        _ => "",
    }
}

// More and the output commands stay directly accessible. Only the row
// containing Pin needs a divider between those two groups.
fn output_width(rows: usize, side: i32) -> i32 {
    let columns = (OUTPUT.len() + 1).div_ceil(rows) as i32;
    columns * (side + GAP) - GAP + DIVIDER
}

fn strip(
    area: Area,
    screen: Area,
    picker: bool,
    tool: Tool,
    side: i32,
    pins: Option<pins::Layout>,
    mode: Mode,
) -> Strip {
    let simple = pins.is_some();
    let available = (screen.w - HORIZONTAL_INSET).max(side);
    let max_rows = ((screen.h - VERTICAL_INSET + GAP) / (side + GAP)).max(1) as usize;
    let mut overflow = Vec::new();
    let all_output = mode.output();
    let simple_output;
    let output;
    let mut tools;
    if let Some(pins) = pins {
        let direct = |action: &Action| {
            TOOLS.iter().chain(all_output).find(|(a, _)| a == action).copied()
        };
        tools = SIMPLE_TOOLS.iter().filter_map(direct).collect::<Vec<_>>();
        for extra in pins.slots.tools() {
            let action = pins::action(extra);
            if mode.available(action) && (picker || action != Action::Sample)
                && let Some((_, label)) = direct(&action)
            {
                tools.push((action, if action == Action::ConvertMenu { extra.label() } else { label }));
            }
        }
        simple_output = mode.simple_output().iter().filter_map(direct).collect::<Vec<_>>();
        output = simple_output.as_slice();
        overflow.extend(TOOLS.iter().chain(all_output).copied().filter(|(a, _)| {
            mode.available(*a) && (picker || *a != Action::Sample)
                && *a != Action::Document
                && !tools.iter().any(|(tool, _)| tool == a) && !mode.simple_output().contains(a)
        }).map(|(a, label)| {
            (a, if a == Action::ConvertMenu { "文档 · 预览或快速转换…" } else { label })
        }));
    } else {
        tools = TOOLS.iter().copied().filter(|(a, _)| mode.available(*a) && (picker || *a != Action::Sample)).collect();
        output = all_output;
    }
    let groups = groups(tool);
    let mut options = Vec::new();
    let mut separators = Vec::new();
    let (mut left, mut y) = (0, 0);
    let mut options_width = 0;
    let mut captions = Vec::new();
    let step = side + GAP;
    // Add labels only when the entire set still fits in one row.
    let label_width = platform_win::locale::pick(42, 62, 42);
    let labeled_width: i32 = groups
        .iter()
        .map(|g| label_width + step * g.len() as i32 + DIVIDER)
        .sum();
    let labeled = side > 30 && labeled_width - DIVIDER - GAP <= available;
    for &group in groups {
        let group_width = step * group.len() as i32 - GAP + if labeled { label_width } else { 0 };
        if left > 0 && left + DIVIDER + group_width > available {
            left = 0;
            y += side + GAP;
        }
        if left > 0 {
            separators.push(RECT {
                left: left + 3,
                right: left + 4,
                top: y + side / 2 - 8,
                bottom: y + side / 2 + 8,
            });
            left += DIVIDER;
        }
        if labeled {
            captions.push((
                caption(group[0].0),
                RECT {
                    left,
                    right: left + label_width,
                    top: y,
                    bottom: y + side,
                },
            ));
            left += label_width;
        }
        for &(action, label) in group {
            if left + side > available {
                left = 0;
                y += side + GAP;
            }
            options.push((
                action,
                label,
                RECT {
                    left,
                    right: left + side,
                    top: y,
                    bottom: y + side,
                },
            ));
            options_width = options_width.max(left + side);
            left += step;
        }
    }
    let option_height = y + side + 2 * EDGE;
    let required_rows = if available >= output_width(1, side) {
        1
    } else {
        2
    };
    let option_room = screen.h - VERTICAL_INSET - option_height - PANEL_GAP;
    let rows_with_options = ((option_room + GAP) / (side + GAP)).max(0) as usize;
    let show_options = !options.is_empty() && required_rows <= rows_with_options;
    let limit = if show_options {
        rows_with_options
    } else {
        max_rows
    };
    // When a single row is just too wide, break between the editing and
    // capture groups instead of leaving a few output commands on their own.
    let full_width = (tools.len() + 1 + output.len()) as i32 * step - GAP + 4 * DIVIDER;
    let balance = !simple && limit >= 2 && full_width > available;
    let mut items = Vec::new();
    let mut dividers = Vec::new();
    let (mut width, rows) = loop {
        let (mut left, mut row, mut width) = (0, 0i32, 0);
        items.clear();
        dividers.clear();
        for &(action, label) in tools
            .iter()
            .chain(std::iter::once(&(Action::More, "更多")))
            .chain(output)
        {
            let sep = left > 0 && (separator(action) || (!picker && action == Action::Palette)
                || mode.edits_image() && action == Action::Qr || action == output[0].0);
            if (balance && row == 0 && action == mode.row_break())
                || left + side + if sep { DIVIDER } else { 0 } > available
            {
                row += 1;
                left = 0;
            }
            let top = row * (side + GAP);
            if left > 0 && sep {
                dividers.push(RECT {
                    left: left + 3,
                    right: left + 4,
                    top: top + side / 2 - 8,
                    bottom: top + side / 2 + 8,
                });
                left += DIVIDER;
            }
            let r = RECT {
                left,
                top,
                right: left + side,
                bottom: top + side,
            };
            width = width.max(r.right);
            items.push((action, label, r));
            left += side + GAP;
        }
        if (row as usize) < limit || tools.is_empty() {
            break (width, row + 1);
        }
        // Preserve the configured order whenever it fits. In a tight row
        // move a disabled optional pin to More before a usable one.
        let index = pins
            .and_then(|pins| tools.iter().rposition(|(a, _)| pins.disabled.contains(&Some(*a))))
            .unwrap_or(tools.len() - 1);
        overflow.insert(0, tools.remove(index));
    };
    // Keep the two pin actions adjacent even on the compact toolbar.
    if mode == Mode::Pin {
        mode::label_updates(&mut items, side, available, &mut width);
    } else if let [.., (Action::Copy, _, copy), (Action::Close, _, close)] = items.as_mut_slice()
        && side > 30
        && copy.top == close.top
        && close.right + 42 <= available
    {
        copy.right += 42;
        close.left += 42;
        close.right += 42;
        width = width.max(close.right);
    }
    // Align the output group with the right edge on a balanced two-row bar.
    let output_start = items.len() - output.len();
    if balance
        && rows == 2
        && overflow.is_empty()
        && let Some(outputs) = items.get_mut(output_start..)
        && outputs[0].2.top == step
    {
        let dx = width - outputs[output.len() - 1].2.right;
        if let Some(divider) = dividers.last_mut()
            && divider.top >= step
        {
            divider.left += dx;
            divider.right += dx;
        }
        for (_, _, rect) in outputs {
            rect.left += dx;
            rect.right += dx;
        }
    }
    if !show_options {
        captions.clear();
        for &group in groups {
            overflow.extend_from_slice(group);
        }
    }
    if mode == Mode::History {
        overflow.splice(0..0, [
            (Action::SavePng, "另存 PNG"),
            (Action::SaveCopy, "存为副本 · Ctrl+Shift+S"),
        ]);
    }
    overflow.extend(EXTRA.iter().copied().filter(|(a, _)| mode.available(*a)));
    let extra = if show_options {
        option_height + PANEL_GAP
    } else {
        0
    };
    let h = EDGE * 2 + rows * (side + GAP) - GAP + extra;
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
    let main = Area {
        x,
        y: if above { y + extra } else { y },
        w,
        h: h - extra,
    };
    for r in items.iter_mut().map(|(_, _, r)| r).chain(&mut dividers) {
        r.left += main.x + EDGE;
        r.right += main.x + EDGE;
        r.top += main.y + EDGE;
        r.bottom += main.y + EDGE;
    }
    let properties = show_options.then(|| {
        let panel_width = options_width + 2 * EDGE;
        let panel = Area {
            x: x + (w - panel_width) / 2,
            y: if above { y } else { y + h - option_height },
            w: panel_width,
            h: option_height,
        };
        for rect in options
            .iter_mut()
            .map(|(_, _, r)| r)
            .chain(&mut separators)
            .chain(captions.iter_mut().map(|(_, r)| r))
        {
            rect.left += panel.x + EDGE;
            rect.right += panel.x + EDGE;
            rect.top += panel.y + EDGE;
            rect.bottom += panel.y + EDGE;
        }
        items.extend(options);
        dividers.extend(separators);
        panel
    });
    Strip {
        outer: Area { x, y, w, h },
        main,
        properties,
        info: None,
        captions,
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
                        let panel = if matches!(action, Action::Param(_)) {
                            layout.properties.unwrap()
                        } else {
                            layout.main
                        };
                        assert!(r.left >= panel.x && r.right <= panel.x + panel.w);
                        assert!(r.top >= panel.y && r.bottom <= panel.y + panel.h);
                        if let Some(tip) = c.tip_bounds(bar, r, label) {
                            assert!(tip.top >= 0 && tip.bottom <= h);
                            assert!(tip.left >= 0 && tip.right <= w);
                            assert!(
                                tip.left >= toggle.x + toggle.w
                                    || tip.right <= toggle.x
                                    || tip.top >= toggle.y + toggle.h
                                    || tip.bottom <= toggle.y
                            );
                        }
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

// The caption font is tied to source pixels. These labels scale with the
// toolbar, including when its DPI is capped to fit a small display.
struct ToolbarFont(i32, HFONT);
impl Drop for ToolbarFont {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.1);
        }
    }
}

pub(in crate::surface) fn select_toolbar_font(dc: HDC, dpi: i32) {
    thread_local! {
        // Fixed-size style panel and scaled toolbar can be visible together.
        static FONTS: RefCell<[Option<ToolbarFont>; 2]> = const { RefCell::new([None, None]) };
    }
    let size = px(13, dpi);
    FONTS.with_borrow_mut(|fonts| {
        let slot = &mut fonts[usize::from(size != 13)];
        if slot.as_ref().is_none_or(|font| font.0 != size) {
            *slot = Some(ToolbarFont(size, labels::font(size, false)));
        }
        if let Some(font) = slot
            && !font.1.is_null()
        {
            unsafe {
                SelectObject(dc, font.1);
            }
        }
    });
}

fn px(dip: i32, dpi: i32) -> i32 {
    (dip * dpi + 48) / 96
}

pub(in crate::surface) fn round(dc: HDC, r: RECT, fill: u32, edge: u32, diameter: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        if diameter <= 1 {
            Rectangle(dc, r.left, r.top, r.right, r.bottom);
        } else if !corners::paint(dc, r, fill, edge, diameter) {
            RoundRect(dc, r.left, r.top, r.right, r.bottom, diameter, diameter);
        }
    }
}

impl Canvas {
    // Reserve a conservative label slot for both paint and damage. Keep the
    // tooltip off the history switch even on a very short work area.
    fn tip_bounds(&self, bar: Area, r: RECT, label: &str) -> Option<RECT> {
        let dpi = self.toolbar_dpi();
        let w = (tr(label).encode_utf16().count() as i32 * px(16, dpi) + px(20, dpi))
            .min(self.screen.w);
        let h = px(28, dpi);
        let gap = px(5, dpi);
        let history = self.history_bounds();
        let dock = self.probe_panel().map(|p| p.area);
        let ideal = ((r.left + r.right - w) / 2).clamp(0, self.screen.w - w);
        let mut fallback = None;
        for top in [bar.y - gap - h, bar.y + bar.h + gap] {
            if top < 0 || top + h > self.screen.h {
                continue;
            }
            let mut left = ideal;
            for a in history
                .into_iter()
                .flatten()
                .chain(self.capture_size())
                .chain(dock)
            {
                if top < a.y + a.h && top + h > a.y && left + w > a.x && left < a.x + a.w {
                    left = a.x + a.w + gap;
                }
            }
            let bounds = RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            };
            if left == ideal {
                return Some(bounds);
            }
            if bounds.right <= self.screen.w {
                fallback = Some(bounds);
            }
        }
        fallback
    }

    fn tooltip(&self, dc: HDC, text: &Text, bar: Area, r: RECT, label: &str) {
        let Some(mut bounds) = self.tip_bounds(bar, r, label) else {
            return;
        };
        let dpi = self.toolbar_dpi();
        let theme = &self.editor.toolbar_theme;
        let label = wide(tr(label));
        let Some(size) = text.measure(&label) else { return };
        let width = (size.cx + px(20, dpi)).min(bounds.right - bounds.left);
        bounds.left = ((r.left + r.right - width) / 2).clamp(bounds.left, bounds.right - width);
        bounds.right = bounds.left + width;
        let t = theme.tones;
        round(
            dc,
            bounds,
            colorref(t.surface),
            colorref(t.divider),
            px(theme.button_radius * 2, dpi),
        );
        text.draw(bounds, &label, t.ink, CENTER | DT_END_ELLIPSIS);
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
            Action::Pick(t) => self.sampling.is_none() && self.tool == t,
            Action::Sample => self
                .sampling
                .is_some_and(|s| s.mode != probe::Mode::Distance),
            Action::Measure => self
                .sampling
                .is_some_and(|s| s.mode == probe::Mode::Distance),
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
            Action::Compare => !self.can_compare(),
            Action::CopyContrast => !self.can_compare() || !self.sampling.is_some_and(|s| s.locked),
            Action::Undo => {
                self.cursor == 0 || (self.direct_toolbar() && self.tool == Tool::Watermark)
            }
            Action::Redo => {
                self.redo.is_empty() || (self.direct_toolbar() && self.tool == Tool::Watermark)
            }
            Action::Palette if self.direct_toolbar() => matches!(
                self.current().map_or(self.tool, |v| v.tool),
                Tool::Select | Tool::Mask | Tool::Mosaic
            ),
            Action::Arrange | Action::Delete => self.selected.is_none(),
            Action::RecordRegion => self.whiteboard || self.reedit.is_some(),
            Action::Privacy => self.tool == Tool::Watermark,
            Action::ReviewCopy => self.whiteboard || self.reedit.is_some() || self.tool == Tool::Watermark,
            _ => transfer(action) && session::waiting(),
        }
    }

    pub(in crate::surface) fn blocked_button(&self, action: Action) -> bool {
        self.direct_toolbar() && self.disabled(action)
    }
}

fn popup(hwnd: HWND, choices: &[(Action, &str)]) {
    popup_with_pins(hwnd, choices, false);
}

fn popup_with_pins(hwnd: HWND, choices: &[(Action, &str)], more: bool) {
    if !session::foreground(hwnd) {
        return;
    }
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let mut slots = None;
        let token = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            if more && c.editor.simple_toolbar && c.editor.privacy.is_none() {
                slots = Some((c.editor.pinned_tools, Mode::from_editor(&c.editor), c.editor.show_picker));
            }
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
            Some((c.bmp, reannotate::epoch(c)))
        });
        if let Some((pins, mode, picker)) = slots {
            pins::append(m, pins, mode, picker);
        }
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
                    .is_some_and(|c| !c.pinned && Some((c.bmp, reannotate::epoch(c))) == token)
            })
        {
            if let Some(&(action, _)) = choices.get(choice as usize - 1) {
                execute(hwnd, action);
            } else if let Some((pins, mode, picker)) = slots {
                pins::apply(hwnd, choice as usize, pins, mode, picker);
            }
        }
        resize::cursor(hwnd, true);
    }
}

fn document_actions(simple: bool) -> &'static [(Action, &'static str)] {
    if simple {
        &[
            (Action::Document, "文档识别 · 多图预览…"),
            (Action::Convert(false), "快速转 Markdown · 确认后发送图片"),
            (Action::Convert(true), "快速转 HTML · 确认后发送图片"),
        ]
    } else {
        &[
            (Action::Convert(false), "快速转 Markdown · 确认后发送图片"),
            (Action::Convert(true), "快速转 HTML · 确认后发送图片"),
        ]
    }
}

const LAYERS: Group = &[
    (Action::Layer(2048), "置于顶层"),
    (Action::Layer(1), "上移一层"),
    (Action::Layer(-1), "下移一层"),
    (Action::Layer(-2048), "置于底层"),
];

pub(in crate::surface) fn menu(hwnd: HWND, action: Action) {
    if chooser::open(hwnd, action, false) {
        return;
    }
    match action {
        Action::Options(which) => {
            let items = CANVASES.with_borrow(|all| {
                all.get(&hwnd).map(|c| {
                    let tool = c.editor.current().map_or(c.editor.tool, |item| item.tool);
                    direct::options(which, tool)
                })
            });
            if let Some(items) = items {
                popup(hwnd, &items);
            }
        }
        Action::ConvertMenu => {
            let layout =
                CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| c.editor.simple_toolbar));
            if let Some(simple) = layout {
                popup(hwnd, document_actions(simple));
            }
        }
        Action::Arrange => popup(hwnd, LAYERS),
        Action::More => {
            let overflow =
                CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| c.strip().overflow.clone()));
            if let Some(items) = overflow {
                popup_with_pins(hwnd, &items, true);
            }
        }
        _ => {}
    }
}

const PIN_OUTPUT: Group = &[
    (Action::Pin, "贴图"),
    (Action::PinCopy, "贴图并复制"),
    (Action::Split, "拆图…"),
];

pub(in crate::surface) fn pin_menu(hwnd: HWND) {
    // Only the secondary click / hold path comes here. A primary click
    // still dispatches Pin immediately without opening a menu.
    if !chooser::open(hwnd, Action::Pin, false) {
        popup(hwnd, PIN_OUTPUT);
    }
}

impl Canvas {
    fn toolbar_side(&self) -> i32 {
        // Preserve the minimum width for More and all output commands.
        let side = self.editor.toolbar_theme.side;
        let minimum = if self.editor.direct_toolbar() {
            direct::folded_width(side)
        } else {
            HORIZONTAL_INSET + output_width(1, side)
        };
        if self.screen.w < minimum { 30 } else { side }
    }

    fn toolbar_dpi(&self) -> i32 {
        let side = self.toolbar_side();
        if self.editor.direct_toolbar() {
            let fit = (self.screen.w * 96 / direct::folded_width(side))
                .min(self.screen.h * 96 / (VERTICAL_INSET + side));
            return self.editor.strip_dpi.min(fit).max(96);
        }
        // On a very small work area cap only the controls' scale, never
        // the image or stroke scale. Prefer the larger of the two fits.
        let fit = |rows| {
            let w = HORIZONTAL_INSET + output_width(rows, side);
            let h = VERTICAL_INSET + rows as i32 * (side + GAP) - GAP;
            (self.screen.w * 96 / w).min(self.screen.h * 96 / h)
        };
        self.editor.strip_dpi.min(fit(1).max(fit(2))).max(96)
    }

    fn strip(&self) -> Rc<Strip> {
        // A probe temporarily suspends the drawing tool. Keep its settings
        // intact, but reclaim the properties row until the user returns.
        let tool = if self.editor.sampling.is_some() {
            Tool::Select
        } else {
            self.editor
                .current()
                .map_or(self.editor.tool, |item| item.tool)
        };
        let dpi = self.toolbar_dpi();
        let direct = self.editor.direct_toolbar();
        let key = StripKey {
            view: self.image_view(),
            screen: self.screen,
            picker: self.editor.show_picker,
            tool,
            dpi,
            side: self.toolbar_side(),
            pins: self
                .editor
                .simple_toolbar
                .then(|| pins::Layout::current(&self.editor)),
            mode: Mode::from_editor(&self.editor),
            direct,
            history_controls: direct
                && tool == Tool::Select
                && self.editor.sampling.is_none()
                && (self.editor.cursor != 0 || !self.editor.redo.is_empty()),
        };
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
        let mut layout = if key.direct
            && let Some(pins) = key.pins
        {
            direct::layout(
                dip(key.view),
                dip(key.screen),
                key.picker,
                tool,
                key.side,
                pins,
                key.history_controls,
            )
        } else {
            strip(
                dip(key.view),
                dip(key.screen),
                key.picker,
                tool,
                key.side,
                key.pins,
                key.mode,
            )
        };
        let px = |v: i32| (v * dpi + 48) / 96;
        for rect in layout
            .items
            .iter_mut()
            .map(|(_, _, r)| r)
            .chain(&mut layout.dividers)
            .chain(layout.captions.iter_mut().map(|(_, r)| r))
        {
            rect.left = px(rect.left);
            rect.top = px(rect.top);
            rect.right = px(rect.right);
            rect.bottom = px(rect.bottom);
        }
        let scaled = |a: Area| Area {
            x: px(a.x),
            y: px(a.y),
            w: px(a.x + a.w) - px(a.x),
            h: px(a.y + a.h) - px(a.y),
        };
        layout.outer = scaled(layout.outer);
        layout.main = scaled(layout.main);
        layout.properties = layout.properties.map(scaled);
        layout.info = layout.info.map(scaled);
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
    pub(in crate::surface) fn strip_panels(&self) -> [Option<Area>; 2] {
        if self.editor.hide_tools {
            return [None, None];
        }
        let layout = self.strip();
        [Some(layout.main), layout.properties]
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
        if let Some(panel) = &self.editor.chooser {
            return Some(panel.cursor((x, y), &self.editor));
        }
        let inside = |a: Area| (a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y);
        if self
            .output_panel
            .as_ref()
            .is_some_and(|p| inside(p.bounds()))
        {
            return Some(IDC_ARROW);
        }
        if self.strip_panels().into_iter().flatten().any(inside)
            || self.history_bounds().into_iter().flatten().any(inside)
            || self.capture_size().is_some_and(inside)
            || self.probe_panel().is_some_and(|panel| inside(panel.area))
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
        let layout = self.strip();
        let find = |action| layout.items.iter().find_map(|&(a, _, r)| (a == action).then_some(r));
        find(Action::OutputStyle).or_else(|| find(Action::More))
    }
    pub(in crate::surface) fn button(&self, (x, y): Pt) -> Option<Action> {
        if self.pinned {
            return self.editor.recognition.button(self.screen, (x, y));
        }
        if !self.editing || self.editor.hide_tools {
            return None;
        }
        if let Some(button) = self.probe_panel().and_then(|panel| panel.hit((x, y))) {
            return Some(button);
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
        Self::invalidate_bar_area(hwnd, a);
    }

    pub(super) fn invalidate_bar_area(hwnd: HWND, a: Area) {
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
        if matches!(action, Action::Compare | Action::CopyContrast) {
            self.invalidate_probe(hwnd, true);
            return;
        }
        if action == Action::SkipHistory {
            // The expanding privacy note is also an obstacle for a
            // stationary reading. Invalidate both old and new locations.
            self.invalidate_probe(hwnd, true);
            for a in self
                .history_bounds()
                .into_iter()
                .flatten()
                .chain(self.capture_size())
            {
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
            if let Some(tip) = self.tip_bounds(layout.outer, rect, self.editor.hint(action, label)) {
                dirty(tip);
            }
        }
    }

    pub(in crate::surface) fn hover_button(&mut self, hwnd: HWND, p: Pt) {
        if self.editor.sampling.is_some()
            && (p.0 < 0 || p.1 < 0 || self.control_cursor(p).is_some())
        {
            self.sample_point(hwnd, None, false);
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
        let dpi = self.toolbar_dpi();
        let px = |v| (v * dpi + 48) / 96;
        let margin = px(4);
        let height = px(25);
        let width = px(150);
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

    fn size_chip(&self, dc: HDC, text: &Text) {
        let area = self.preview();
        let mut bounds = self.size_chip_bounds(area);
        unsafe {
            if RectVisible(dc, &bounds) == 0 {
                return;
            }
            let dpi = self.toolbar_dpi();
            let image_dpi = self.editor.strip_dpi.max(96);
            let dip = |v| (v * 96 + image_dpi / 2) / image_dpi;
            let label = wide(&format!("{} × {}", dip(area.w), dip(area.h)));
            let Some(size) = text.measure(&label) else { return };
            bounds.right = bounds.right.min(bounds.left + size.cx + 16 * dpi / 96);
            let theme = &self.editor.toolbar_theme;
            let t = theme.tones;
            round(
                dc,
                bounds,
                colorref(t.surface),
                colorref(t.divider),
                px(theme.button_radius * 2, dpi),
            );
            text.draw(bounds, &label, t.ink, CENTER);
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
            let theme = &self.editor.toolbar_theme;
            let t = theme.tones;
            let dpi = self.toolbar_dpi();
            select_toolbar_font(dc, dpi);
            SetBkMode(dc, TRANSPARENT as _);
            let text = Text::new(dc, px(13, dpi));
            if self.editor.whiteboard {
                self.size_chip(dc, &text);
            }
            if self.editor.adjusting.is_some() {
                RestoreDC(dc, saved);
                return;
            }
            let layout = self.strip();
            let a = layout.outer;
            // Readouts are display-only. Action surfaces always paint on top.
            let inspection = self.probe_panel();
            self.paint_probe(dc, &text, inspection.as_ref());
            for panel in [Some(layout.main), layout.properties].into_iter().flatten() {
                round(
                    dc,
                    RECT {
                        left: panel.x,
                        top: panel.y,
                        right: panel.x + panel.w,
                        bottom: panel.y + panel.h,
                    },
                    colorref(t.surface),
                    colorref(t.divider),
                    px(theme.radius * 2, dpi),
                );
            }
            for &(label, r) in &layout.captions {
                text.draw(r, &wide(label), t.secondary, CENTER);
            }
            SetDCBrushColor(dc, colorref(t.divider));
            for r in &layout.dividers {
                FillRect(dc, r, GetStockObject(DC_BRUSH));
            }
            let swatch = self.editor.annotation_color();
            let drawing = Action::Pick(self.editor.tool);
            let folded_tool = layout.info.is_some()
                && self.editor.sampling.is_none()
                && direct::DRAWING.iter().any(|v| v.0 == drawing);
            let mut hint = None;
            for &(action, label, mut r) in &layout.items {
                let focused = self.editor.keyboard_tool == Some(action);
                let hover = self.editor.hover_tool == Some(action) || focused;
                if hover && self.editor.pressed.is_none() {
                    hint = Some((r, self.editor.hint(action, label)));
                }
                if RectVisible(dc, &r) == 0 {
                    continue;
                }
                let selected = self.editor.active(action)
                    || (action == Action::Options(Choices::Drawing) && folded_tool)
                    || (action == Action::More
                        && layout.info.is_some()
                        && self.editor.tool != Tool::Select
                        && self.editor.sampling.is_none()
                        && layout.overflow.iter().any(|v| v.0 == drawing))
                    || self
                        .editor
                        .chooser
                        .as_ref()
                        .is_some_and(|p| p.trigger == action)
                    || (action == Action::OutputStyle && self.output_panel.is_some());
                let state = theme.button(
                    action == Action::Copy,
                    selected,
                    hover,
                    self.editor.pressed == Some(action),
                    self.editor.disabled(action),
                );
                if state.fill != t.surface || state.edge != t.surface || focused {
                    round(
                        dc,
                        r,
                        colorref(state.fill),
                        colorref(if focused { t.ink } else { state.edge }),
                        px(theme.button_radius * 2, dpi),
                    );
                }
                let color = colorref(state.ink);
                let mut icon = r;
                let copy_label = matches!(action, Action::Copy | Action::PinCopy) && r.right - r.left > px(50, dpi);
                if copy_label {
                    icon.left += px(10, dpi);
                    icon.right = icon.left + px(18, dpi);
                }
                let glyph = if folded_tool && action == Action::Options(Choices::Drawing) {
                    drawing
                } else {
                    Mode::from_editor(&self.editor).glyph(action)
                };
                let drawn = icons::paint(dc, icon, glyph, color, swatch, dpi);
                if layout.info.is_some() && matches!(action, Action::Pin | Action::Options(_)) {
                    let x = r.right - px(5, dpi);
                    let y = r.bottom - px(5, dpi);
                    let d = px(4, dpi);
                    SetDCBrushColor(dc, color);
                    SelectObject(dc, GetStockObject(DC_BRUSH));
                    SelectObject(dc, GetStockObject(NULL_PEN));
                    Polygon(
                        dc,
                        [POINT { x: x - d, y }, POINT { x, y: y - d }, POINT { x, y }].as_ptr(),
                        3,
                    );
                }
                if drawn && copy_label {
                    r.left = icon.right + px(5, dpi);
                    r.right -= px(7, dpi);
                    text.caption(text::Caption::Copy, r, tr(label), state.ink);
                } else if !drawn {
                    let short = wide(&tr(label).chars().take(2).collect::<String>());
                    text.draw(r, &short, state.ink, CENTER);
                }
            }
            history::paint(self, dc, &text);
            if let Some((r, label)) = hint {
                self.tooltip(dc, &text, a, r, label);
            }
            if let Some(panel) = inspection {
                panel.paint(self, dc, &text);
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
