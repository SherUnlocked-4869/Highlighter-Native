//! Use the same action set for the main strip, hit testing and overflow.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Capture,
    Board,
    Pin,
    History,
}

const PIN_OUTPUT: Group = &[
    (Action::Save, "保存"),
    (Action::Pdf, "导出 PDF"),
    (Action::OutputStyle, "成品样式"),
    (Action::Copy, "更新贴图"),
    (Action::PinCopy, "更新并复制"),
    (Action::Close, "关闭"),
];

impl Mode {
    pub(super) fn from_editor(editor: &Editor) -> Self {
        match &editor.reedit {
            Some(session) if session.edits_pin() => Self::Pin,
            Some(_) => Self::History,
            None if editor.whiteboard => Self::Board,
            None => Self::Capture,
        }
    }

    pub(super) fn edits_image(self) -> bool {
        matches!(self, Self::Pin | Self::History)
    }

    pub(super) fn available(self, action: Action) -> bool {
        match action {
            Action::ReviewCopy | Action::RecordRegion | Action::LivePin | Action::Measure => {
                self == Self::Capture
            }
            Action::Long => !self.edits_image(),
            Action::Pin => self != Self::Pin,
            _ => true,
        }
    }

    pub(super) fn row_break(self) -> Action {
        if self.edits_image() {
            Action::Qr
        } else {
            Action::Long
        }
    }

    pub(super) fn output(self) -> Group {
        match self {
            Self::Pin => PIN_OUTPUT,
            Self::History => &[
                (Action::Pin, "贴图"),
                (Action::Save, "保存修订"),
                (Action::Pdf, "导出 PDF"),
                (Action::OutputStyle, "成品样式"),
                (Action::Copy, "复制"),
                (Action::Close, "关闭"),
            ],
            Self::Board => &[
                (Action::Pin, "贴图"),
                (Action::Save, "保存"),
                (Action::Pdf, "导出 PDF"),
                (Action::OutputStyle, "成品样式"),
                (Action::Copy, "复制"),
                (Action::Close, "关闭"),
            ],
            Self::Capture => OUTPUT,
        }
    }

    pub(super) fn simple_output(self) -> &'static [Action] {
        if self == Self::Pin {
            &[Action::Save, Action::Copy, Action::PinCopy, Action::Close]
        } else {
            &SIMPLE_OUTPUT
        }
    }

    pub(super) fn glyph(self, action: Action) -> Action {
        match (self, action) {
            (Self::Pin, Action::Copy) => Action::Pin,
            (Self::Pin, Action::PinCopy) => Action::Copy,
            _ => action,
        }
    }
}

impl Editor {
    pub(super) fn hint(&self, action: Action, label: &'static str) -> &'static str {
        match action {
            Action::Save if Mode::from_editor(self) == Mode::History => {
                "保存修订 · Ctrl+S，另存见「更多」"
            }
            Action::Undo if self.cursor == 0 => "撤销 · 没有可撤销的操作",
            Action::Redo if self.redo.is_empty() => "重做 · 没有可重做的操作",
            Action::Palette if self.direct_toolbar() && self.disabled(action) => pick(
                "当前工具不使用颜色",
                "This tool does not use color",
                "目前工具不使用顏色",
            ),
            Action::Pick(Tool::Box) if self.direct_toolbar() => {
                pick("矩形 · F3", "Rectangle · F3", "矩形 · F3")
            }
            Action::Pick(Tool::Pen) if self.direct_toolbar() => {
                pick("画笔 · F2", "Pen · F2", "畫筆 · F2")
            }
            Action::Pick(Tool::Arrow) if self.direct_toolbar() => {
                pick("箭头 · F4", "Arrow · F4", "箭頭 · F4")
            }
            Action::Pick(Tool::Mask) if self.direct_toolbar() => {
                pick("实心遮挡 · F5", "Solid mask · F5", "實心遮擋 · F5")
            }
            Action::Pick(Tool::Text) if self.direct_toolbar() => {
                pick("文字 · F8", "Text · F8", "文字 · F8")
            }
            Action::Pin if self.direct_toolbar() => pick(
                "贴图 · 长按或右键可贴图并复制、拆图",
                "Pin · Hold or right-click to copy or split",
                "貼圖 · 長按或右鍵可貼圖並複製、拆圖",
            ),
            Action::Copy if self.direct_toolbar() => pick(
                "复制 · Enter / Ctrl+C",
                "Copy · Enter / Ctrl+C",
                "複製 · Enter / Ctrl+C",
            ),
            Action::Save if self.direct_toolbar() => {
                pick("保存 · Ctrl+S", "Save · Ctrl+S", "儲存 · Ctrl+S")
            }
            Action::Undo if self.direct_toolbar() => {
                pick("撤销 · Ctrl+Z", "Undo · Ctrl+Z", "復原 · Ctrl+Z")
            }
            Action::Redo if self.direct_toolbar() => {
                pick("重做 · Ctrl+Y", "Redo · Ctrl+Y", "重做 · Ctrl+Y")
            }
            Action::More if self.direct_toolbar() => pick(
                "更多 · 搜索工具与快捷键",
                "More · Find tools and shortcuts",
                "更多 · 搜尋工具與快速鍵",
            ),
            Action::Copy if Mode::from_editor(self) == Mode::Pin => {
                "更新贴图 · Enter 或 Ctrl+C，不复制"
            }
            _ => label,
        }
    }
}

// Expand both captions together. Labels never change the row breaks or
// displace Close. On very small screens the two distinct glyphs have tips.
pub(super) fn label_updates(
    items: &mut [(Action, &'static str, RECT)],
    side: i32,
    available: i32,
    width: &mut i32,
) {
    let [
        ..,
        (Action::Copy, _, left),
        (Action::PinCopy, _, right),
        (Action::Close, _, close),
    ] = items
    else {
        return;
    };
    let (a, b) = platform_win::locale::pick((66, 82), (91, 120), (66, 82));
    if side <= 30 || left.top != close.top || close.right + a + b > available {
        return;
    }
    left.right += a;
    right.left += a;
    right.right += a + b;
    close.left += a + b;
    close.right += a + b;
    *width = (*width).max(close.right);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reedit_bars_prune_permanent_actions_from_both_surfaces() {
        for width in [216, 360, 760, 990, 1560, 2560] {
            for side in [30, 36, 42] {
                for simple in [true, false] {
                    for mode in [Mode::Capture, Mode::Pin, Mode::History, Mode::Board] {
                        let screen = Area {
                            x: 0,
                            y: 0,
                            w: width,
                            h: 360,
                        };
                        let layout = strip(screen, screen, true, Tool::Box, side, simple.then(pins::Layout::default), mode);
                        for (index, (action, _, r)) in layout.items.iter().enumerate() {
                            assert!(mode.available(*action));
                            assert!(r.left >= 0 && r.right <= width);
                            assert!(!layout.items[index + 1..].iter().any(|(_, _, other)| {
                                r.top < other.bottom
                                    && other.top < r.bottom
                                    && r.left < other.right
                                    && other.left < r.right
                            }));
                        }
                        let count = |a| {
                            layout
                                .items
                                .iter()
                                .map(|v| v.0)
                                .chain(layout.overflow.iter().map(|v| v.0))
                                .filter(|&v| v == a)
                                .count()
                        };
                        for a in [
                            Action::Long,
                            Action::LivePin,
                            Action::RecordRegion,
                            Action::ReviewCopy,
                            Action::Measure,
                            Action::Undo,
                            Action::Redo,
                            Action::Pin,
                            Action::Copy,
                            Action::Close,
                        ] {
                            assert_eq!(count(a), usize::from(mode.available(a)));
                        }
                        assert_eq!(count(Action::PinCopy), usize::from(mode == Mode::Pin));
                        assert_eq!(count(Action::Save), 1);
                        for action in [Action::SavePng, Action::SaveCopy] {
                            assert_eq!(count(action), usize::from(mode == Mode::History));
                        }
                        if mode == Mode::History {
                            assert!(layout.items.iter().any(|v| v.1 == "保存修订"));
                        }
                        if mode == Mode::Pin {
                            assert!(
                                layout.items.windows(2).any(
                                    |pair| pair[0].1 == "更新贴图" && pair[1].1 == "更新并复制"
                                )
                            );
                            assert!(mode.glyph(Action::Copy) != mode.glyph(Action::PinCopy));
                        }
                    }
                }
            }
        }
    }
}
