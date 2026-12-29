//! The control strip shares the same fixed physical targets at every image
//! zoom level. Paint behind each row once and keep the button inset inside it.
use super::*;

const CENTER: DRAW_TEXT_FORMAT = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;

impl View {
    pub(super) fn paint_tools(&self, dc: HDC, screen: Area) {
        if !self.hovered && self.plain.is_null() {
            return;
        }
        let t = self.theme.tones;
        let mut buttons = self.controls(screen).peekable();
        while let Some((_, _, mut row)) = buttons.next() {
            while let Some((_, _, r)) = buttons.next_if(|(_, _, r)| r.top == row.top) {
                row.right = r.right;
            }
            if unsafe { RectVisible(dc, &row) } != 0 {
                crate::chrome::round(
                    dc,
                    row,
                    colorref(t.surface),
                    colorref(t.divider),
                    self.theme.radius.min(8) * 2,
                );
            }
        }
        let text = UiText::new(dc, 13);
        let english = platform_win::locale::current() == platform_win::locale::Language::English;
        for (action, label, mut r) in self.controls(screen) {
            if unsafe { RectVisible(dc, &r) } == 0 {
                continue;
            }
            let inset = ((r.right - r.left - 1) / 2).clamp(0, 3);
            r.left += inset;
            r.right -= inset;
            if r.bottom - r.top > 22 {
                r.top += 3;
                r.bottom -= 3;
            }
            let selected = self.selected(action);
            let hot = self.hot == Some(action);
            let button = self.theme.button(false, selected, hot, false, false);
            if selected || hot {
                crate::chrome::round(
                    dc,
                    r,
                    colorref(button.fill),
                    colorref(button.edge),
                    self.theme.button_radius.min(6) * 2,
                );
            }
            let caption = match label {
                "退出" => pick("退出", "Exit", "退出"),
                "对照" if english => "Pair",
                "原位" if english => "Inline",
                "原图" if english => "Image",
                "复制原文" if english => "Copy source",
                "复制译文" if english => "Copy target",
                "文字标注" if english => "Annotate",
                "翻译" if english && r.right - r.left < 60 => "Trans.",
                "原文" if english && r.right - r.left < 40 => "Src",
                _ => tr(label),
            };
            text.draw(r, &wide(caption), button.ink, CENTER);
        }
    }
}
