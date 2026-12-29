//! The capture bar owns one fixed row. Tool changes may change a second
//! row, but never the location of the first or its four output buttons.
use super::*;
use Choices::*;
#[cfg(test)]
mod tests;

pub(super) const DRAWING: Group = &[
    (Action::Pick(Tool::Box), "矩形"),
    (Action::Pick(Tool::Arrow), "箭头"),
    (Action::Pick(Tool::Text), "文字"),
    (Action::Pick(Tool::Mask), "实心遮挡"),
];
const NAV: Group = &[
    (Action::Pick(Tool::Select), "选择"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
];
const WIDTHS: Group = &[
    (Action::Width(2), "细"),
    (Action::Width(4), "中"),
    (Action::Width(8), "粗"),
];
const TEXT_SIZES: Group = &[
    (Action::Width(2), "小号文字"),
    (Action::Width(4), "中号文字"),
    (Action::Width(8), "大号文字"),
];
const MARGIN: i32 = 10;

pub(super) fn folded_width(side: i32) -> i32 {
    2 * MARGIN + 2 * EDGE + 7 * (side + GAP) - GAP + DIVIDER
}

impl Editor {
    pub(super) fn interactive_capture(&self) -> bool {
        Mode::from_editor(self) == Mode::Capture && self.auto_action.is_none()
    }

    pub(in crate::surface) fn direct_toolbar(&self) -> bool {
        self.simple_toolbar && self.interactive_capture()
    }

    // Only explicit button activation toggles the current tool. Repeated
    // function-key presses and programmatic selections remain idempotent.
    pub(in crate::surface) fn activate_button(&self, action: Action) -> Action {
        if self.direct_toolbar()
            && self.sampling.is_none()
            && action == Action::Pick(self.tool)
            && self.tool != Tool::Select
        {
            Action::Pick(Tool::Select)
        } else {
            action
        }
    }
}

fn styling(tool: Tool) -> Group {
    match tool {
        Tool::Box => &[
            (Action::Options(Line), "线型"),
            (Action::Options(Shape), "填充与圆角"),
        ],
        Tool::Ellipse => &[
            (Action::Options(Line), "线型"),
            (Action::Options(Shape), "填充"),
        ],
        Tool::Line => &[(Action::Options(Line), "线型")],
        Tool::Arrow => &[
            (Action::Options(Line), "线型"),
            (Action::Options(Ends), "箭头端点"),
        ],
        Tool::Highlight => &[(Action::Options(Opacity), "浓度")],
        Tool::Text => WEIGHT,
        _ => &[],
    }
}

pub(super) fn options(which: Choices, tool: Tool) -> Vec<(Action, &'static str)> {
    match which {
        Drawing => DRAWING.to_vec(),
        Line => DASH.to_vec(),
        Shape if tool == Tool::Box => [FILL, RADIUS].concat(),
        Shape => FILL.to_vec(),
        Ends => HEADS.to_vec(),
        Opacity => ALPHA.to_vec(),
        Style => groups(tool).concat(),
    }
}

#[derive(Default)]
struct Row {
    items: Vec<(Action, &'static str)>,
    breaks: Vec<usize>,
}

impl Row {
    fn contains(&self, action: Action) -> bool {
        self.items.iter().any(|v| v.0 == action)
    }

    fn group(&mut self, items: &[(Action, &'static str)]) {
        if !items.is_empty() && !self.items.is_empty() {
            self.breaks.push(self.items.len());
        }
        self.items.extend_from_slice(items);
    }

    fn width(&self, side: i32, label: i32) -> i32 {
        2 * EDGE + (side + GAP) * self.items.len() as i32 - GAP
            + self.breaks.len() as i32 * DIVIDER
            + label
    }

    fn place(self, strip: &mut Strip, panel: Area, side: i32, label: i32) {
        let mut left = panel.x + EDGE;
        let top = panel.y + EDGE;
        for (i, (action, title)) in self.items.into_iter().enumerate() {
            if self.breaks.contains(&i) {
                strip.dividers.push(RECT {
                    left: left + 4,
                    right: left + 5,
                    top: top + side / 2 - 8,
                    bottom: top + side / 2 + 8,
                });
                left += DIVIDER;
            }
            let right = left + side + if action == Action::Copy { label } else { 0 };
            strip.items.push((
                action,
                title,
                RECT {
                    left,
                    right,
                    top,
                    bottom: top + side,
                },
            ));
            left = right + GAP;
        }
    }
}

fn primary(available: i32, side: i32, picker: bool, pins: pins::Layout) -> (Row, i32) {
    let step = side + GAP;
    let label = if side > 30 { 42 } else { 0 };
    let normal = 10 * step - GAP + 2 * EDGE + 2 * DIVIDER + label;
    let folded = available < normal;
    let mut row = Row::default();
    if folded {
        row.items.push((Action::Options(Drawing), "标注"));
    } else {
        row.group(DRAWING);
    }
    let mut extras = pins
        .slots
        .tools()
        .map(|t| (pins::action(t), t.label()))
        .filter(|v| picker || v.0 != Action::Sample)
        .collect::<Vec<_>>();
    let base = if folded {
        normal - 3 * step - DIVIDER
    } else {
        normal
    };
    while !extras.is_empty() && base + extras.len() as i32 * step > available {
        let first = extras
            .iter()
            .rposition(|v| pins.disabled.contains(&Some(v.0)))
            .unwrap_or(extras.len() - 1);
        extras.remove(first);
    }
    row.items.extend(extras);
    if !folded {
        row.breaks.push(row.items.len());
    }
    row.items
        .extend([(Action::Ocr, "本机识字"), (Action::More, "更多")]);
    row.breaks.push(row.items.len());
    row.items.extend(
        OUTPUT
            .iter()
            .copied()
            .filter(|v| SIMPLE_OUTPUT.contains(&v.0)),
    );
    // Only sub-292 DIP displays need to move commands into More. Never
    // shrink individual icons or leave an invisible hit box off-screen.
    for action in [
        Action::Ocr,
        Action::Options(Drawing),
        Action::Save,
        Action::Pin,
    ] {
        if row.width(side, 0) <= available {
            break;
        }
        if let Some(i) = row.items.iter().position(|v| v.0 == action) {
            row.items.remove(i);
            for mark in &mut row.breaks {
                if *mark > i {
                    *mark -= 1;
                }
            }
        }
    }
    let extra = if row.width(side, label) <= available {
        label
    } else {
        0
    };
    (row, extra)
}

fn properties(main: &Row, tool: Tool, edited: bool, side: i32, available: i32) -> Row {
    let mut row = Row::default();
    if tool == Tool::Select && !edited {
        return row;
    }
    row.items
        .extend(NAV.iter().copied().filter(|v| !main.contains(v.0)));
    if matches!(tool, Tool::Select | Tool::Mask) {
        return row;
    }
    let mut brush = Vec::new();
    if tool != Tool::Mosaic && !main.contains(Action::Palette) {
        brush.push((Action::Palette, "颜色"));
    }
    brush.extend_from_slice(if tool == Tool::Text {
        TEXT_SIZES
    } else {
        WIDTHS
    });
    if row.width(side, 0) + DIVIDER + (side + GAP) * brush.len() as i32 > available {
        // The remaining properties will be accessible in More.
        return row;
    }
    row.group(&brush);
    let options = styling(tool);
    let room = available - row.width(side, 0) - DIVIDER;
    if room >= (side + GAP) * options.len() as i32 {
        row.group(options);
    } else if !options.is_empty() && room >= side + GAP {
        row.group(&[(Action::Options(Style), "工具属性")]);
    }
    row
}

fn overflow(
    main: &Row,
    sub: &Row,
    tool: Tool,
    picker: bool,
    slots: Slots,
    edited: bool,
) -> Vec<(Action, &'static str)> {
    let mut more = Vec::new();
    for &(a, label) in TOOLS
        .iter()
        .chain(OUTPUT)
        .chain(EXTRA)
        .chain(&[(Action::PinCopy, "贴图并复制")])
    {
        let pinned = slots.tools().any(|t| pins::action(t) == a);
        if main.contains(a)
            || sub.contains(a)
            || a == Action::Document
            || (a == Action::Sample && !picker)
            || (main.contains(Action::Options(Drawing)) && DRAWING.iter().any(|v| v.0 == a))
            || (!pinned
                && matches!(a, Action::Palette | Action::Width(_))
                && matches!(tool, Tool::Select | Tool::Mask))
            || (!pinned && a == Action::Palette && tool == Tool::Mosaic)
            || (a == Action::Pick(Tool::Select) && tool == Tool::Select)
            || (!pinned
                && !edited
                && matches!(a, Action::Undo | Action::Redo)
                && tool == Tool::Select)
        {
            continue;
        }
        more.push((
            a,
            match a {
                Action::ConvertMenu => "文档 · 预览或快速转换…",
                Action::Pick(Tool::Mask) => "实心遮挡",
                _ => label,
            },
        ));
    }
    if !styling(tool).is_empty()
        && !sub.contains(styling(tool)[0].0)
        && !sub.contains(Action::Options(Style))
    {
        more.extend(groups(tool).concat());
    }
    more
}

/// All input geometry is in client DIP. Reserve both rows up front, including
/// when the current tool doesn't use properties. A side dock also bounds the
/// property row to the main width so it cannot straddle a resize handle.
pub(super) fn layout(
    area: Area,
    screen: Area,
    picker: bool,
    tool: Tool,
    side: i32,
    pins: pins::Layout,
    edited: bool,
) -> Strip {
    let available = screen.w - MARGIN * 2;
    let (row, label) = primary(available, side, picker, pins);
    let w = row.width(side, label);
    let h = side + 2 * EDGE;
    let room = screen.h >= 2 * h + PANEL_GAP + history::SPACE + 12;
    let reserve = if room { 2 * h + PANEL_GAP } else { h };
    let bottom = area.y + area.h;
    let right = area.x + area.w;
    let mut x = (right - w).clamp(MARGIN, (screen.w - w - MARGIN).max(MARGIN));
    let below = bottom + MARGIN;
    let above = area.y - MARGIN - h;
    let mut side_dock = false;
    let (mut y, up) = if below + reserve <= screen.h - 6 {
        (below, false)
    } else if area.y - MARGIN - reserve >= 6 {
        (above, true)
    } else if screen.w - right >= w + 2 * MARGIN || area.x >= w + 2 * MARGIN {
        side_dock = true;
        x = if screen.w - right >= w + 2 * MARGIN {
            right + MARGIN
        } else {
            area.x - w - MARGIN
        };
        (
            (bottom - reserve).clamp(6, (screen.h - reserve - 6).max(6)),
            false,
        )
    } else {
        x = (x - 14).max(MARGIN);
        (
            (bottom - h - 14).clamp(reserve - h + 6, (screen.h - h - 6).max(reserve - h + 6)),
            true,
        )
    };
    let mut top = if up { y + h - reserve } else { y };
    // On unusually short screens the two slivers either side of the
    // toolbar might each be too short for the history toggle.
    if top < history::SPACE + 6 && top + reserve + history::SPACE + 6 > screen.h {
        y -= top - 6;
        top = 6;
    }
    let main = Area { x, y, w, h };
    let sub = if room {
        properties(
            &row,
            tool,
            edited,
            side,
            if side_dock { w } else { available },
        )
    } else {
        Row::default()
    };
    let properties = (!sub.items.is_empty()).then(|| {
        let width = sub.width(side, 0);
        Area {
            x: (x + w - width).clamp(MARGIN, (screen.w - width - MARGIN).max(MARGIN)),
            y: if up {
                y - h - PANEL_GAP
            } else {
                y + h + PANEL_GAP
            },
            w: width,
            h,
        }
    });
    let outer = properties.map_or(main, |p| Area {
        x: p.x.min(x),
        y: p.y.min(y),
        w: (p.x + p.w).max(x + w) - p.x.min(x),
        h: reserve,
    });
    let info = metadata(area, screen, main, top, reserve, up);
    let overflow = overflow(&row, &sub, tool, picker, pins.slots, edited);
    let mut strip = Strip {
        main,
        properties,
        info: Some(info),
        outer,
        overflow,
        items: Vec::new(),
        dividers: Vec::new(),
        captions: Vec::new(),
    };
    row.place(&mut strip, main, side, label);
    if let Some(p) = properties {
        sub.place(&mut strip, p, side, 0);
    }
    strip
}

fn metadata(area: Area, screen: Area, main: Area, top: i32, reserve: i32, up: bool) -> Area {
    let h = 25;
    let w = 118 + 5 + 110;
    let x = area.x.clamp(6, (screen.w - w - 6).max(6));
    let before = area.y - MARGIN - h;
    let after = area.y + area.h + MARGIN;
    let outside = if up { [after, before] } else { [before, after] };
    let y = outside
        .into_iter()
        .chain([
            area.y + 12,
            area.y + area.h - h - 12,
            top - h - 5,
            top + reserve + 5,
            12,
            screen.h - h - 12,
            6,
            screen.h - h - 6,
        ])
        .filter(|&y| {
            y >= 4 && y + h <= screen.h - 4 && (y + h + 4 <= top || y >= top + reserve + 4)
        })
        .min_by_key(|&y| {
            let grip = [area.y, area.y + area.h / 2, area.y + area.h]
                .into_iter()
                .any(|cy| cy + 9 > y && cy - 9 < y + h);
            (grip, y < area.y + area.h && y + h > area.y)
        })
        .unwrap_or(if main.y > screen.h / 2 {
            4
        } else {
            screen.h - h - 4
        });
    Area {
        x,
        y,
        w: w.min(screen.w - 12),
        h,
    }
}
