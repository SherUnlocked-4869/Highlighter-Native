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
const SCOPE: &str = "本次不写入截图历史、修订和缩略图，复制时的自动保存也会跳过。复制仍会进入 Windows 剪贴板，系统和其他工具可能保留副本。长截图与区域录制不受此开关影响。";
const TIP: &str = "本次截图不写入历史、修订或缩略图，只对这次截图有效，不改变设置";

impl Canvas {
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
        let bar = self.strip().outer;
        let dpi = self.toolbar_dpi();
        let px = |n| (n * dpi + 48) / 96;
        let (width, height) = (px(118), px(25));
        let x = bar.x.clamp(4, (self.screen.w - width - 4).max(4));
        let y = if bar.y >= px(SPACE) + 4 {
            bar.y - px(SPACE)
        } else {
            bar.y + bar.h + 4
        };
        let toggle = Area {
            x,
            y,
            w: width,
            h: height,
        };
        let hovered = e.hover_tool == Some(Action::SkipHistory);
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
        let hint = Area {
            x: x.min((self.screen.w - w - 6).max(0)),
            y: if above >= 4 { above } else { below },
            w,
            h,
        };
        [Some(toggle), (hint.y + h <= self.screen.h).then_some(hint)]
    }
}

pub(super) fn paint(c: &Canvas, dc: HDC) {
    let [Some(toggle), hint] = c.history_bounds() else {
        return;
    };
    let e = &c.editor;
    let hovered = e.hover_tool == Some(Action::SkipHistory);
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
            SetTextColor(dc, colorref(check.ink));
            DrawTextW(
                dc,
                wide("✓").as_mut_ptr(),
                -1,
                &mut tick,
                DT_NOPREFIX | DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
        }
        area.left = mark.right + px(4);
        area.right -= px(6);
        SetTextColor(dc, colorref(state.ink));
        DrawTextW(
            dc,
            wide(tr("本次不存历史")).as_mut_ptr(),
            -1,
            &mut area,
            DT_NOPREFIX | DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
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
            SetTextColor(dc, colorref(t.ink));
            DrawTextW(
                dc,
                wide(tr(label)).as_mut_ptr(),
                -1,
                &mut bounds,
                DT_NOPREFIX | DT_WORDBREAK | DT_END_ELLIPSIS,
            );
        }
    }
}
