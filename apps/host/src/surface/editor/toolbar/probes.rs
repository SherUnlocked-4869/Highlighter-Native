//! Ephemeral controls for the frozen image. Use the same bounds for paint,
//! cursor feedback and button hit testing, including in toolbar gaps.
use super::*;

pub(super) struct Panel {
    pub area: Area,
    state: probe::State,
    dpi: i32,
}

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    }
}

fn marker((x, y): Pt) -> RECT {
    RECT {
        left: x - 5,
        top: y - 5,
        right: x + 6,
        bottom: y + 6,
    }
}

fn overlaps(a: Area, b: Area) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

impl Canvas {
    pub(super) fn probe_panel(&self) -> Option<Panel> {
        let state = self.editor.sampling?;
        if !self.editing
            || self.pinned
            || self.editor.hide_tools
            || self.editor.reedit.is_some()
            || self.editor.whiteboard
        {
            return None;
        }
        let dpi = self.toolbar_dpi();
        let inset = px(8, dpi);
        let w = px(396, dpi).min(self.screen.w - 2 * inset);
        let h = px(
            if state.mode == probe::Mode::Single {
                74
            } else {
                104
            },
            dpi,
        );
        if w < px(200, dpi) || h + 2 * inset > self.screen.h {
            return None;
        }
        let bar = self.strip().outer;
        let history = self.history_bounds()[0];
        let left = inset;
        let right = self.screen.w - w - inset;
        let top = inset;
        let bottom = self.screen.h - h - inset;
        let mut choices = [(left, top), (right, bottom), (right, top), (left, bottom)]
            .map(|(x, y)| Area { x, y, w, h });
        // Prefer a corner outside the crop. Tab lets the user reach pixels
        // behind the panel without moving the selection.
        choices.sort_by_key(|a| overlaps(*a, self.selection));
        if state.flip {
            choices.reverse();
        }
        let area = choices
            .into_iter()
            .find(|a| !overlaps(*a, bar) && !history.is_some_and(|r| overlaps(*a, r)))?;
        Some(Panel { area, state, dpi })
    }

    pub(in crate::surface) fn invalidate_probe(&self, hwnd: HWND) {
        let Some(state) = self.editor.sampling else {
            return;
        };
        let dirty = |r: RECT| unsafe {
            InvalidateRect(hwnd, &r, 0);
        };
        if let Some(panel) = self.probe_panel() {
            dirty(rect(panel.area));
        } else if let Some((p, _)) = state.current {
            dirty(self.sample_bounds(p));
        }
        if state.mode != probe::Mode::Single {
            for (p, _) in [state.first, state.current].into_iter().flatten() {
                dirty(marker(p));
            }
        }
    }

    pub(super) fn paint_probe_marks(&self, dc: HDC) {
        let Some(state) = self
            .editor
            .sampling
            .filter(|s| s.mode != probe::Mode::Single)
        else {
            return;
        };
        for (p, _) in [state.first, state.current].into_iter().flatten() {
            let mut r = marker(p);
            unsafe {
                FrameRect(dc, &r, GetStockObject(BLACK_BRUSH));
                InflateRect(&mut r, -1, -1);
                FrameRect(dc, &r, GetStockObject(WHITE_BRUSH));
            }
        }
    }
}

impl Panel {
    fn buttons(&self) -> [Option<(Action, Area, &'static str)>; 2] {
        let space = |v| px(v, self.dpi);
        let x = self.area.x + space(8);
        let y = self.area.y + self.area.h - space(35);
        let w = (self.area.w - space(22)) / 2;
        let area = Area {
            x,
            y,
            w,
            h: space(27),
        };
        let single = self.state.mode == probe::Mode::Single;
        let compare = if single {
            "比较两点"
        } else {
            "单点取色"
        };
        [
            Some((Action::Compare, area, compare)),
            (!single).then_some((
                Action::CopyContrast,
                Area {
                    x: x + w + space(6),
                    ..area
                },
                "复制两色与比值",
            )),
        ]
    }

    pub(super) fn hit(&self, (x, y): Pt) -> Option<Action> {
        self.buttons()
            .into_iter()
            .flatten()
            .find_map(|(key, a, _)| {
                ((a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y)).then_some(key)
            })
    }

    pub(super) fn paint(&self, c: &Canvas, dc: HDC, text: &Text) {
        let frame = rect(self.area);
        if unsafe { RectVisible(dc, &frame) } == 0 {
            return;
        }
        let e = &c.editor;
        let theme = &e.toolbar_theme;
        let t = theme.tones;
        let s = |v| px(v, self.dpi);
        round(
            dc,
            frame,
            colorref(t.surface),
            colorref(t.divider),
            s(theme.radius * 2),
        );
        let line = |x, y, right, label: &str, ink| {
            let r = RECT {
                left: frame.left + s(x),
                top: frame.top + s(y),
                right: frame.right - s(right),
                bottom: frame.top + s(y + 22),
            };
            text.draw(
                r,
                &wide(label),
                ink,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        };
        let single = self.state.mode == probe::Mode::Single;
        let chip = |x, color| {
            let edge = RECT {
                left: frame.left + s(x),
                top: frame.top + s(10),
                right: frame.left + s(x + 16),
                bottom: frame.top + s(26),
            };
            round(dc, edge, color, colorref(t.outline), s(6));
        };
        if single {
            if let Some((_, color)) = self.state.current {
                chip(12, color);
                let at = format!(
                    "{}   RGB({}, {}, {})   Enter {}",
                    hex(color),
                    color & 255,
                    (color >> 8) & 255,
                    (color >> 16) & 255,
                    tr("复制")
                );
                line(36, 7, 8, &at, t.ink);
            } else {
                line(
                    12,
                    7,
                    8,
                    pick(
                        "移动鼠标取色，Enter 复制 HEX",
                        "Move to sample, Enter to copy HEX",
                        "移動滑鼠取色，Enter 複製 HEX",
                    ),
                    t.ink,
                );
            }
            let hint = if e.can_compare() {
                pick(
                    "Tab 换边 · Esc 退出",
                    "Tab move · Esc exit",
                    "Tab 換邊 · Esc 退出",
                )
            } else {
                tr("请先撤销标注再比较两点")
            };
            line((self.area.w * 48 / self.dpi) + 6, 41, 6, hint, t.secondary);
        } else {
            let status = if let Some((a, b)) = self.state.colors() {
                let ratio = probe::ratio(a, b);
                chip(12, a);
                chip(110, b);
                line(35, 7, 8, &hex(a), t.ink);
                line(134, 7, 8, &hex(b), t.ink);
                line(221, 7, 8, &probe::ratio_text(ratio), t.ink);
                let step = if self.state.locked {
                    pick(
                        "已固定，点击重选",
                        "Locked, click to reset",
                        "已固定，點擊重選",
                    )
                } else {
                    pick("点击固定", "Click to lock", "點擊固定")
                };
                let reference = pick("截图像素估算", "Pixel estimate", "截圖像素估算");
                format!("{reference} · {} · {step}", probe::threshold(ratio))
            } else {
                if let Some((_, color)) = self.state.first.or(self.state.current) {
                    chip(12, color);
                    line(36, 7, 8, &hex(color), t.ink);
                }
                let prompt = if self.state.first.is_none() {
                    pick("点击第一点", "Pick the first pixel", "點擊第一點")
                } else {
                    pick("点击第二点", "Pick the second pixel", "點擊第二點")
                };
                line(140, 7, 8, prompt, t.ink);
                pick(
                    "Enter 复制 HEX · Tab 换边 · Esc 退出",
                    "Enter copy HEX · Tab move · Esc exit",
                    "Enter 複製 HEX · Tab 換邊 · Esc 退出",
                )
                .to_owned()
            };
            line(12, 36, 8, &status, t.secondary);
        }
        for (action, b, label) in self.buttons().into_iter().flatten() {
            let button = theme.button(
                action == Action::CopyContrast,
                false,
                e.hover_tool == Some(action),
                e.pressed == Some(action),
                e.disabled(action),
            );
            let r = rect(b);
            round(
                dc,
                r,
                colorref(button.fill),
                colorref(button.edge),
                s(theme.button_radius * 2),
            );
            text.draw(r, &wide(tr(label)), button.ink, CENTER | DT_END_ELLIPSIS);
        }
    }
}

#[test]
fn comparison_owns_panel_mouse_and_never_changes_what_is_copied() {
    let screen = Area {
        x: -1366,
        y: 0,
        w: 1366,
        h: 768,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(235)).unwrap();
    let dest = Canvas::allocate_dib(screen, BitmapSource::Fill(0)).unwrap();
    c.editing = true;
    c.editor.tool = Tool::Box;
    c.editor.show_picker = true;
    c.selection = Area {
        x: 160,
        y: 40,
        w: 1020,
        h: 360,
    };
    let snapshot = |c: &Canvas| {
        dib::Packed::render(c)
            .unwrap()
            .inspect(|p| p.to_vec())
            .unwrap()
    };
    let before = snapshot(&c);
    let center = |r: Area| (r.x + r.w / 2, r.y + r.h / 2);
    for dpi in [96, 144, 192] {
        c.editor.strip_dpi = dpi;
        c.switch_probe(Action::Sample);
        let single = c.probe_panel().unwrap();
        let button = single.buttons()[0].unwrap().1;
        assert!(c.button(center(button)) == Some(Action::Compare));
        assert!(c.control_cursor(center(button)) == Some(IDC_HAND));
        c.switch_probe(Action::Compare);
        let panel = c.probe_panel().unwrap();
        let copy = center(panel.buttons()[1].unwrap().1);
        assert!(c.control_cursor(copy) == Some(IDC_ARROW));
        assert!(c.control_cursor((panel.area.x + 1, panel.area.y + 1)) == Some(IDC_ARROW));
        assert!(!overlaps(panel.area, c.strip().outer));
        let state = c.editor.sampling.as_mut().unwrap();
        state.first = Some(((200, 180), 0));
        state.current = Some(((220, 300), 0xffffff));
        state.locked = true;
        assert!(c.button(copy) == Some(Action::CopyContrast));
        assert!(c.control_cursor(copy) == Some(IDC_HAND));
        assert!(!c.adjustable());
        c.toolbar(dest.dc);
        assert!(snapshot(&c) == before);
        assert!(c.editor.escape() && c.adjustable());
    }
}
