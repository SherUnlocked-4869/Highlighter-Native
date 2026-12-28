use super::*;

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    }
}

impl Panel {
    pub(in crate::surface) fn paint(&self, dc: HDC, editor: &Editor) {
        let dpi = self.source.dpi;
        let p = |v| px(v, dpi);
        let bounds = rect(self.area);
        if unsafe { RectVisible(dc, &bounds) } == 0 {
            return;
        }
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        select_toolbar_font(dc, dpi);
        let text = Text::new(dc, p(13));
        let theme = &editor.toolbar_theme;
        let t = theme.tones;
        let radius = p(theme.button_radius * 2);
        round(
            dc,
            bounds,
            colorref(t.surface),
            colorref(t.outline),
            p(theme.radius * 2),
        );
        let left = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
        for cell in &self.cells {
            let mut r = rect(cell.rect);
            if unsafe { RectVisible(dc, &r) } == 0 {
                continue;
            }
            let key = cell.key;
            let disabled = match key {
                Key::Run(a) => editor.disabled(a),
                Key::Reset => self.source.slots == Slots::default(),
                Key::Next => self.offset == self.limit,
                Key::Previous => self.offset == 0,
                _ => false,
            };
            let selected = match key {
                Key::Run(a) => editor.active(a),
                Key::Assign(extra) => {
                    matches!(self.page,Page::Pins(i) if self.source.slots.get(i)==extra)
                }
                Key::Tab(i) => self.tab == i,
                _ => false,
            };
            let focused = self.focus == Some(key);
            let hovered = self.hover == Some(key);
            let state = theme.button(
                false,
                selected,
                hovered,
                self.pressed == Some(key),
                disabled,
            );
            let boxed = matches!(key, Key::Slot(_) | Key::Help | Key::Search);
            let fill = if key == Key::Search {
                if self.select_all && !self.query.is_empty() {
                    t.selected
                } else {
                    t.canvas
                }
            } else {
                state.fill
            };
            let border = if focused {
                t.primary
            } else if boxed && state.edge == t.surface {
                t.divider
            } else {
                state.edge
            };
            if fill != t.surface || border != t.surface {
                round(dc, r, colorref(fill), colorref(border), radius);
            }
            let ink = if key == Key::Label && self.page != Page::Help {
                t.secondary
            } else {
                state.ink
            };
            if key == Key::Search {
                r.left += p(10);
                r.right -= p(9);
                let mut value = self.query.as_str();
                // Keep the editing end in view during incremental searches.
                while !value.is_empty()
                    && text
                        .measure(&wide(value))
                        .is_some_and(|s| s.cx > r.right - r.left - p(3))
                {
                    value = &value[value.chars().next().unwrap().len_utf8()..];
                }
                let label = wide(if self.query.is_empty() {
                    &cell.text
                } else {
                    value
                });
                let ink = if self.query.is_empty() {
                    t.secondary
                } else if self.select_all {
                    t.selected_ink
                } else {
                    ink
                };
                text.draw(r, &label, ink, left);
                if focused && !self.select_all {
                    let x = if self.query.is_empty() {
                        r.left - p(2)
                    } else {
                        r.left + text.measure(&label).map_or(0, |s| s.cx) + p(1)
                    };
                    let mark = RECT {
                        left: x,
                        right: x + p(1),
                        top: r.top + p(8),
                        bottom: r.bottom - p(8),
                    };
                    unsafe {
                        SetDCBrushColor(dc, colorref(t.primary));
                        FillRect(dc, &mark, GetStockObject(DC_BRUSH));
                    }
                }
                continue;
            }
            if matches!(key, Key::Run(_) | Key::Assign(_)) {
                let action = match key {
                    Key::Run(a) => Some(a),
                    Key::Assign(tool) => tool.map(pins::action),
                    _ => None,
                };
                let icon = RECT {
                    left: r.left + p(3),
                    right: r.left + p(29),
                    ..r
                };
                if let Some(a) = action {
                    icons::paint(dc, icon, a, colorref(ink), editor.annotation_color(), dpi);
                }
                r.left += p(34);
                r.right -= p(7);
                let suffix = match key {
                    Key::Run(Action::ConvertMenu | Action::Arrange) => "›",
                    Key::Run(Action::Pick(Tool::Pen)) => "F2",
                    Key::Run(Action::Pick(Tool::Box)) => "F3",
                    Key::Run(Action::Pick(Tool::Arrow)) => "F4",
                    Key::Run(Action::Pick(Tool::Mask)) => "F5",
                    Key::Run(Action::Pick(Tool::Text)) => "F8",
                    _ if selected => "✓",
                    _ => "",
                };
                if !suffix.is_empty() {
                    let mut right = r;
                    right.left = right.right - p(23);
                    text.draw(
                        right,
                        &wide(suffix),
                        if selected { ink } else { t.secondary },
                        CENTER,
                    );
                    r.right = right.left;
                }
                let value = if disabled && (focused || hovered) {
                    match key {
                        Key::Run(Action::Arrange | Action::Delete) => {
                            pick("请先选择标注", "Select a mark first", "請先選取標註")
                        }
                        Key::Run(Action::Undo | Action::Redo) => {
                            pick("暂无可用记录", "No edits available", "暫無可用記錄")
                        }
                        Key::Run(Action::Collect | Action::Recognize) => {
                            pick("正在处理上一张", "Previous job pending", "正在處理上一張")
                        }
                        Key::Run(Action::Palette) => pick(
                            "当前工具不使用颜色",
                            "No color for this tool",
                            "目前工具不使用顏色",
                        ),
                        _ => pick(
                            "请先完成当前操作",
                            "Finish the current action",
                            "請先完成目前操作",
                        ),
                    }
                } else {
                    &cell.text
                };
                text.draw(r, &wide(value), ink, left);
            } else if key == Key::Label {
                r.left += p(8);
                text.draw(r, &wide(&cell.text), ink, left);
            } else {
                r.left += p(3);
                r.right -= p(3);
                text.draw(
                    r,
                    &wide(&cell.text),
                    ink,
                    CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
        unsafe {
            RestoreDC(dc, saved);
        }
    }
}
