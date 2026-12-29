use super::*;
use icons::Glyph;
use platform_win::appearance::ToolbarTheme;

const LEFT: DRAW_TEXT_FORMAT = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    }
}

struct CommandStyle {
    ink: u32,
    icon: u32,
    suffix: u32,
    selected: bool,
    badge: bool,
    explain: bool,
}

fn disabled_reason(key: Key) -> &'static str {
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
}
impl Panel {
    fn dividers(&self, dc: HDC, theme: &ToolbarTheme) {
        let p = |v| self.source.scale(v);
        let t = theme.tones;
        if let Some(footer) = self.cell(Key::Slot(0)) {
            let y = footer.y - p(6);
            let x = self.area.x + p(8);
            let right = self.area.x + self.area.w - p(8);
            let line = colorref(t.divider);
            round(
                dc,
                RECT {
                    left: x,
                    top: y,
                    right,
                    bottom: y + 1,
                },
                line,
                line,
                0,
            );
            for cell in self.cells.iter().filter(|c| c.key == Key::Heading).skip(1) {
                let x = cell.rect.x - p(2);
                let top = cell.rect.y + p(7);
                round(
                    dc,
                    RECT {
                        left: x,
                        top,
                        right: x + 1,
                        bottom: y - p(5),
                    },
                    line,
                    line,
                    0,
                );
            }
            if let Some(first) = self.cell(Key::Tab(0)) {
                let top = first.y - p(2);
                let track = RECT {
                    left: x,
                    top,
                    right,
                    bottom: first.y + first.h + p(2),
                };
                let fill = colorref(t.raised);
                round(dc, track, fill, fill, p(theme.button_radius * 2));
            }
        }
    }

    fn search(&self, dc: HDC, text: &Text, cell: &Cell, theme: &ToolbarTheme) {
        let mut r = rect(cell.rect);
        let t = theme.tones;
        let dpi = self.source.dpi;
        let p = |v| self.source.scale(v);
        let focused = self.focus == Some(Key::Search);
        let all = self.select_all && !self.query.is_empty();
        let icon = RECT {
            right: r.left + p(SEARCH_INSET),
            ..r
        };
        icons::glyph(
            dc,
            icon,
            Glyph::Search,
            if all {
                t.selected_ink
            } else if focused {
                t.link
            } else {
                t.secondary
            },
            dpi,
        );
        r.left += p(SEARCH_INSET);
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
        } else if all {
            t.selected_ink
        } else {
            t.ink
        };
        text.draw(r, &label, ink, LEFT);
        if focused && !all {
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
                SetDCBrushColor(dc, colorref(t.link));
                FillRect(dc, &mark, GetStockObject(DC_BRUSH));
            }
        }
    }

    fn command(&self, dc: HDC, text: &Text, cell: &Cell, editor: &Editor, style: CommandStyle) {
        let mut r = rect(cell.rect);
        let key = cell.key;
        let theme = &editor.toolbar_theme;
        let t = theme.tones;
        let dpi = self.source.dpi;
        let p = |v| self.source.scale(v);
        let radius = p(theme.button_radius * 2);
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
            icons::paint(
                dc,
                icon,
                a,
                colorref(style.icon),
                editor.annotation_color(),
                dpi,
            );
        }
        r.left += p(34);
        r.right -= p(7);
        let suffix = match key {
            Key::Run(Action::Pick(Tool::Pen)) => "F2",
            Key::Run(Action::Pick(Tool::Box)) => "F3",
            Key::Run(Action::Pick(Tool::Arrow)) => "F4",
            Key::Run(Action::Pick(Tool::Mask)) => "F5",
            Key::Run(Action::Pick(Tool::Text)) => "F8",
            _ => "",
        };
        if !suffix.is_empty() {
            let (x, y) = (r.right - p(27), r.top + (cell.rect.h - p(20)) / 2);
            let badge = RECT {
                left: x,
                top: y,
                right: r.right,
                bottom: y + p(20),
            };
            if style.badge {
                let fill = colorref(t.raised);
                round(dc, badge, fill, fill, radius.min(p(8)));
            }
            text.draw(badge, &wide(suffix), style.suffix, CENTER);
            r.right = x - p(4);
        } else if style.selected || matches!(key, Key::Run(Action::ConvertMenu | Action::Arrange)) {
            let suffix = RECT {
                left: r.right - p(18),
                ..r
            };
            let symbol = if style.selected {
                Glyph::Check
            } else {
                Glyph::Forward
            };
            icons::glyph(dc, suffix, symbol, style.suffix, dpi);
            r.right = suffix.left;
        }
        let (value, ink) = if style.explain {
            (disabled_reason(key), t.secondary)
        } else {
            (cell.text.as_str(), style.ink)
        };
        text.draw(r, &wide(value), ink, LEFT);
    }
    pub(in crate::surface) fn paint(&self, dc: HDC, editor: &Editor) {
        let dpi = self.source.dpi;
        let p = |v| px(v, dpi);
        let bounds = rect(self.area);
        if unsafe { RectVisible(dc, &rect(self.damage())) } == 0 {
            return;
        }
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        select_toolbar_font(dc, dpi);
        let text = Text::new(dc, p(13));
        let heading = Text::new(dc, p(13)).heading();
        let theme = &editor.toolbar_theme;
        let t = theme.tones;
        let radius = p(theme.button_radius * 2);
        if !t.high_contrast() {
            self.shadow(dc, p(theme.radius));
        }
        round(
            dc,
            bounds,
            colorref(t.surface),
            colorref(t.divider),
            p(theme.radius * 2),
        );
        self.dividers(dc, theme);
        for cell in &self.cells {
            let mut r = rect(cell.rect);
            if unsafe { RectVisible(dc, &r) } == 0 {
                continue;
            }
            let key = cell.key;
            let disabled = self.disabled(key, editor);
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
            let idle = !selected && !hovered && self.pressed != Some(key);
            let danger = key == Key::Run(Action::Delete) && !disabled;
            let fill = match key {
                Key::Search if self.select_all && !self.query.is_empty() => t.selected,
                Key::Search => t.raised,
                Key::Slot(_) | Key::Tab(_) if idle => t.raised,
                _ if danger && hovered && !t.high_contrast() => t.danger_soft,
                _ => state.fill,
            };
            let border = match key {
                _ if focused => t.link,
                Key::Search | Key::Help if idle => t.divider,
                Key::Slot(_) if idle && t.high_contrast() => t.divider,
                _ if state.edge == state.fill => fill,
                _ => state.edge,
            };
            if fill != t.surface || border != t.surface {
                round(dc, r, colorref(fill), colorref(border), radius);
            }
            let ink = match key {
                _ if danger && !t.high_contrast() => t.danger,
                Key::Label if self.page != Page::Help => t.secondary,
                Key::Tab(_) | Key::Close | Key::Back if idle => t.secondary,
                Key::Slot(slot) if idle && self.source.slots.get(slot).is_none() => t.secondary,
                _ => state.ink,
            };
            let glyph = match key {
                Key::Close => Some(Glyph::Command(Action::Close)),
                Key::Back => Some(Glyph::Back),
                Key::Previous => Some(Glyph::Up),
                Key::Next => Some(Glyph::Down),
                Key::Reset if cell.rect.w < p(48) => Some(Glyph::Command(Action::Undo)),
                _ => None,
            };
            if let Some(symbol) = glyph
                && icons::glyph(dc, r, symbol, ink, dpi)
            {
                continue;
            }
            if key == Key::Search {
                self.search(dc, &text, cell, theme);
            } else if matches!(key, Key::Run(_) | Key::Assign(_)) {
                self.command(
                    dc,
                    &text,
                    cell,
                    editor,
                    CommandStyle {
                        ink,
                        icon: if idle && !disabled && !danger {
                            t.secondary
                        } else {
                            ink
                        },
                        suffix: if selected || disabled || hovered {
                            ink
                        } else {
                            t.secondary
                        },
                        selected,
                        badge: idle,
                        explain: disabled && (focused || hovered),
                    },
                );
            } else if key == Key::Heading {
                r.left += p(8);
                heading.draw(r, &wide(&cell.text), t.ink, LEFT);
            } else if key == Key::Label {
                if self.page == Page::More {
                    text.draw(
                        r,
                        &wide(&cell.text),
                        ink,
                        CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                } else {
                    r.left += p(8);
                    text.draw(r, &wide(&cell.text), ink, LEFT);
                }
            } else if matches!(key, Key::Slot(_)) {
                if cell.rect.w >= p(104) {
                    let icon = RECT {
                        right: r.left + p(32),
                        ..r
                    };
                    icons::glyph(dc, icon, Glyph::Command(Action::Pin), ink, dpi);
                    r.left = icon.right;
                } else {
                    r.left += p(5);
                }
                let arrow = RECT {
                    left: r.right - p(24),
                    ..r
                };
                icons::glyph(dc, arrow, Glyph::Forward, ink, dpi);
                r.right = arrow.left;
                text.draw(r, &wide(&cell.text), ink, LEFT);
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
