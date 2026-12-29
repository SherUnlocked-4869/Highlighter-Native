//! A capture-local switch lives outside the strip and never enters the bitmap.
use super::*;

pub(super) const SPACE: i32 = 30; // 25 DIP switch and its gap from the strip.

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    }
}
const SCOPE: &str = "本次不写入截图历史、修订和缩略图，复制时的自动保存也会跳过。复制仍会进入 Windows 剪贴板，系统和其他工具可能保留副本。长截图会沿用此选择。区域录制单独保存。";
const TIP: &str = "本次截图不写入历史、修订或缩略图，只对这次截图有效，不改变设置";

impl Canvas {
    pub(super) fn capture_size(&self) -> Option<Area> {
        if !self.editor.direct_toolbar()
            || self.editor.hide_tools
            || self.pinned
            || !self.editing
            || self.editor.adjusting.is_some()
            || self.editor.sampling.is_some()
        {
            return None;
        }
        let mut row = self.strip().info?;
        let inset = px(123, self.toolbar_dpi());
        row.x += inset;
        row.w -= inset;
        (row.w >= px(74, self.toolbar_dpi())).then_some(row)
    }

    pub(in crate::surface) fn history_bounds(&self) -> [Option<Area>; 2] {
        let e = &self.editor;
        if self.pinned
            || !self.editing
            || e.hide_tools
            || self.selection.w < 2
            || self.selection.h < 2
            || self.anchor.is_some()
            || e.drag.is_some()
            || e.draft.is_some()
            || e.adjusting.is_some()
            || e.placing.is_some()
            || self.output_panel.is_some()
            || e.palette.is_some()
        {
            return [None, None];
        }
        let strip = self.strip();
        let bar = strip.outer;
        let dpi = self.toolbar_dpi();
        let px = |n| (n * dpi + 48) / 96;
        let (width, height) = (px(118), px(25));
        let x = bar.x.clamp(4, (self.screen.w - width - 4).max(4));
        let y = if bar.y >= px(SPACE) + 4 {
            bar.y - px(SPACE)
        } else {
            bar.y + bar.h + 4
        };
        // During sampling, keep all fixed controls together, far from
        // the pixel readout at the opposite edge of the canvas.
        let info = strip.info.filter(|_| e.sampling.is_none());
        let toggle = Area {
            x: info.map_or(x, |a| a.x),
            y: info.map_or(y, |a| a.y),
            w: width,
            h: height,
        };
        let (x, y) = (toggle.x, toggle.y);
        let hovered = e.hover_tool == Some(Action::SkipHistory)
            || e.keyboard_tool == Some(Action::SkipHistory);
        if !hovered && !e.skip_history {
            return [Some(toggle), None];
        }
        let w = px(520).min((self.screen.w - 12).max(1));
        let lines = if hovered && e.skip_history_locked && !e.skip_history {
            1
        } else if e.skip_history {
            3
        } else {
            2
        };
        let h = px(18 * lines + 14);
        let above = bar.y.min(y) - h - 5;
        let below = (bar.y + bar.h).max(y + height) + 5;
        let positions = if info.is_some() {
            [y - h - 5, y + height + 5, above, below]
        } else {
            [above, below, above, below]
        };
        let near = positions.into_iter().find(|&top| {
            top >= 4
                && top + h <= self.screen.h - 4
                && (top + h + 4 <= bar.y || top >= bar.y + bar.h + 4)
        });
        let hint = Area {
            x: x.min((self.screen.w - w - 6).max(0)),
            y: near.unwrap_or(below),
            w,
            h,
        };
        [Some(toggle), (hint.y + h <= self.screen.h).then_some(hint)]
    }
}

pub(super) fn paint(c: &Canvas, dc: HDC, text: &Text) {
    if let Some(size) = c.capture_size() {
        let theme = &c.editor.toolbar_theme;
        let t = theme.tones;
        let label = wide(&format!("{} × {}", c.selection.w, c.selection.h));
        let bounds = rect(size);
        round(
            dc,
            bounds,
            colorref(t.surface),
            colorref(t.divider),
            px(theme.button_radius * 2, c.toolbar_dpi()),
        );
        text.draw(bounds, &label, t.ink, CENTER | DT_END_ELLIPSIS);
    }
    let [Some(toggle), hint] = c.history_bounds() else {
        return;
    };
    let e = &c.editor;
    let hovered =
        e.hover_tool == Some(Action::SkipHistory) || e.keyboard_tool == Some(Action::SkipHistory);
    let theme = &e.toolbar_theme;
    let t = theme.tones;
    let px = |v| px(v, c.toolbar_dpi());
    let disabled = e.disabled(Action::SkipHistory);
    let state = theme.button(
        false,
        e.skip_history,
        hovered,
        e.pressed == Some(Action::SkipHistory),
        disabled,
    );
    let diameter = px(theme.button_radius * 2);
    let mut area = rect(toggle);
    let edge = if state.edge != state.fill {
        state.edge
    } else {
        t.divider
    };
    round(dc, area, colorref(state.fill), colorref(edge), diameter);
    let mark = RECT {
        left: area.left + px(8),
        top: area.top + px(6),
        right: area.left + px(21),
        bottom: area.top + px(19),
    };
    let check = theme.button(true, false, false, false, disabled);
    let (bg, border) = if e.skip_history {
        (check.fill, check.edge)
    } else {
        (t.surface, t.outline)
    };
    round(
        dc,
        mark,
        colorref(bg),
        colorref(border),
        diameter.min(px(6)),
    );
    unsafe {
        if e.skip_history {
            let mut tick = mark;
            InflateRect(&mut tick, 0, px(3));
            text.draw(tick, &wide("✓"), check.ink, CENTER);
        }
        area.left = mark.right + px(4);
        area.right -= px(6);
        text.caption(text::Caption::History, area, tr("本次不存历史"), state.ink);
        if let Some(body) = hint {
            let label = if hovered && e.skip_history_locked && !e.skip_history {
                "历史已关闭，勾选可跳过复制后自动保存"
            } else if e.skip_history {
                SCOPE
            } else {
                TIP
            };
            let mut bounds = rect(body);
            round(
                dc,
                bounds,
                colorref(t.surface),
                colorref(t.divider),
                diameter,
            );
            InflateRect(&mut bounds, -px(8), -px(5));
            text.draw(
                bounds,
                &wide(tr(label)),
                t.ink,
                DT_WORDBREAK | DT_END_ELLIPSIS,
            );
        }
    }
}
