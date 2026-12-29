//! Same groups as the pin quick bar. The compact form omits widths and
//! clear-all, leaving the three marker colors, both lines and clear-selection.
use super::paint::{color, fill};
use super::*;
use Command::*;

const H: i32 = 34;
const FULL: i32 = 323;
const COMPACT: i32 = 198;
const BUTTONS: [Command; 10] = [
    Color(1),
    Color(2),
    Color(3),
    Underline,
    Strike,
    Width(1),
    Width(2),
    Width(3),
    Clear,
    ClearAll,
];

pub(super) struct Bar {
    pub area: Area,
    compact: bool,
}
impl Bar {
    pub fn new(state: &State, scene: &Scene) -> Option<Self> {
        let screen = scene.screen;
        let (mut left, mut top, mut right, mut bottom) = (screen.w, screen.h, 0, 0);
        scene.fragments(state.range()?, |a, _| {
            left = left.min(a.x.max(0));
            top = top.min(a.y.max(0));
            right = right.max((a.x + a.w).min(screen.w));
            bottom = bottom.max((a.y + a.h).min(screen.h));
        });
        if right <= left || bottom <= top {
            return None;
        }
        let compact = screen.w < FULL + 8;
        let w = (if compact { COMPACT } else { FULL }).min(screen.w - 8);
        let h = H.min(screen.h - scene.top - 8);
        if w < 42 || h < 12 {
            return None;
        }
        let x = if compact {
            4
        } else {
            ((left + right - w) / 2).clamp(4, screen.w - w - 4)
        };
        let y = if top - 8 - h >= scene.top + 4 {
            top - 8 - h
        } else {
            (bottom + 8).clamp(scene.top + 4, screen.h - h - 4)
        };
        Some(Self {
            area: Area { x, y, w, h },
            compact,
        })
    }

    fn buttons(&self) -> impl Iterator<Item = (Command, Area, bool)> + '_ {
        let outer = self.area;
        let scale = move |x| outer.x + x * outer.w / (if self.compact { COMPACT } else { FULL });
        let mut x = 5;
        BUTTONS
            .into_iter()
            .filter(move |cmd| !self.compact || !matches!(cmd, Width(_) | ClearAll))
            .map(move |cmd| {
                let separator = matches!(cmd, Underline | Width(1) | Clear);
                if separator {
                    x += 5;
                }
                let area = Area {
                    x: scale(x),
                    y: outer.y + 3,
                    w: (scale(x + 28) - scale(x)).max(1),
                    h: outer.h - 6,
                };
                x += 30;
                (cmd, area, separator)
            })
    }
    pub fn hit(&self, p: Pt) -> Option<Command> {
        self.buttons()
            .find_map(|(cmd, a, _)| inside(a, p).then_some(cmd))
    }

    pub fn paint(
        &self,
        dc: HDC,
        state: &State,
        scene: &Scene,
        theme: &platform_win::appearance::ToolbarTheme,
    ) {
        let t = theme.tones;
        let rect = |x, y, w, h| RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            let a = self.area;
            crate::chrome::round(
                dc,
                rect(a.x, a.y, a.w, a.h),
                color(t.surface),
                color(t.divider),
                theme.radius.min(8) * 2,
            );
            let text = UiText::new(dc, 13);
            let center = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
            SetBkMode(dc, TRANSPARENT as i32);
            for (cmd, button, separator) in self.buttons() {
                let Area { x, y, w, h } = button;
                let (cx, cy) = (x + w / 2, y + h / 2);
                if separator {
                    fill(
                        dc,
                        Area {
                            x: x - 4,
                            y: y + 2,
                            w: 1,
                            h: h - 4,
                        },
                        t.divider,
                    );
                }
                let active = state.applied(cmd);
                let hot = state.hover == Some(cmd);
                let style = theme.button(false, active, hot, false, false);
                if active || hot {
                    let diameter = if matches!(cmd, Color(_)) {
                        w
                    } else {
                        theme.button_radius.min(6) * 2
                    };
                    let edge = if active { t.selected_ink } else { style.edge };
                    crate::chrome::round(
                        dc,
                        rect(x, y, w, h),
                        color(style.fill),
                        color(edge),
                        diameter,
                    );
                }
                let extent = (w.min(h) / 2 - 1).max(1);
                match cmd {
                    Color(n) => {
                        let r = extent.min(9);
                        // The three marker colors are document data. Theme only the rim.
                        crate::chrome::round(
                            dc,
                            rect(cx - r, cy - r, r * 2, r * 2),
                            color(COLORS[n as usize - 1]),
                            color(t.outline),
                            r * 2,
                        );
                    }
                    Underline | Strike => {
                        let r = extent.min(if cmd == Underline { 8 } else { 9 });
                        let y = cy + if cmd == Underline { 4 } else { -1 };
                        fill(
                            dc,
                            Area {
                                x: cx - r,
                                y,
                                w: r * 2,
                                h: 2,
                            },
                            style.ink,
                        );
                    }
                    Width(n) => {
                        text.draw(rect(x, y, w, h), &wide(&n.to_string()), style.ink, center);
                    }
                    Clear | ClearAll => {
                        let r = extent.min(7);
                        SetDCPenColor(
                            dc,
                            color(if t.high_contrast() {
                                style.ink
                            } else {
                                t.danger
                            }),
                        );
                        for dx in [-1, 0, 1] {
                            MoveToEx(dc, cx - r + dx, cy + r, null_mut());
                            LineTo(dc, cx + r + dx, cy - r);
                            if cmd == ClearAll {
                                MoveToEx(dc, cx - r + dx, cy - r, null_mut());
                                LineTo(dc, cx + r + dx, cy + r);
                            }
                        }
                    }
                }
            }
            if let Some(command) = state.hover
                && state.press.is_none()
                && let Some((_, button, _)) = self.buttons().find(|(cmd, _, _)| *cmd == command)
            {
                let label = match command {
                    Color(_) => tr("高亮").to_owned(),
                    Underline => tr("下划线").to_owned(),
                    Strike => tr("删除线").to_owned(),
                    Width(_) => tr("线宽").to_owned(),
                    Clear => tr("清除选区标注").to_owned(),
                    ClearAll => platform_win::tr_format!(
                        "清除全部 {} 处标注（可撤销）",
                        "Clear all marks ({}, undoable)",
                        "清除全部 {} 處標註（可復原）",
                        state.runs.len()
                    ),
                };
                let w = (label.chars().count() as i32 * 12 + 16).min(scene.screen.w);
                let x = (button.x + (button.w - w) / 2).clamp(0, scene.screen.w - w);
                let y = if a.y - 29 >= scene.top {
                    a.y - 29
                } else {
                    a.y + a.h + 5
                };
                if y + 24 <= scene.screen.h {
                    let r = rect(x, y, w, 24);
                    crate::chrome::round(
                        dc,
                        r,
                        color(t.ink),
                        color(t.ink),
                        theme.radius.min(6) * 2,
                    );
                    text.draw(r, &wide(&label), t.surface, center);
                }
            }
        }
    }
}
