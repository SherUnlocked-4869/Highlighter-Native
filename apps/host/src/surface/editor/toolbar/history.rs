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
        let (width, height) = (px(112), px(25));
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
    let color = if e.skip_history {
        0xcb7029
    } else if hovered {
        0x50433a
    } else {
        0x201d1c
    };
    let mut area = rect(toggle);
    round(dc, area, color, 0x5b514a, toggle.h);
    unsafe {
        SetTextColor(dc, 0xffffff);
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
            round(dc, bounds, 0x292421, 0x5b514a, 10);
            InflateRect(&mut bounds, -8, -5);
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
