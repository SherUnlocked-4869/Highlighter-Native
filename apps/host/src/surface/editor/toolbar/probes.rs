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

fn ruler_line(state: probe::State) -> Option<(Pt, Pt, RECT)> {
    if state.mode != probe::Mode::Distance || !state.locked {
        return None;
    }
    let a = state.first?.0;
    let b = state.preview_point()?.0;
    let bounds = RECT {
        left: a.0.min(b.0) - 1,
        top: a.1.min(b.1) - 1,
        right: a.0.max(b.0) + 2,
        bottom: a.1.max(b.1) + 2,
    };
    Some((a, b, bounds))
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
        if w < px(200, dpi) {
            return None;
        }
        let bar = self.strip().outer;
        let history = self.history_bounds()[0];
        let left = inset;
        let right = self.screen.w - w - inset;
        let top = inset;
        // On small high-DPI displays the strip itself may wrap over three
        // rows. Compress vertical padding before dropping clickable controls.
        let heights: &[i32] = match state.mode {
            probe::Mode::Single => &[74],
            probe::Mode::Contrast => &[104, 88],
            probe::Mode::Distance => &[104, 68],
        };
        for &height in heights {
            let h = px(height, dpi);
            let bottom = self.screen.h - h - inset;
            if bottom < top {
                continue;
            }
            let mut choices = [(left, top), (right, bottom), (right, top), (left, bottom)]
                .map(|(x, y)| Area { x, y, w, h });
            // Prefer a corner outside the crop. Tab lets the user reach
            // pixels behind the panel without moving the selection.
            choices.sort_by_key(|a| overlaps(*a, self.selection));
            if state.flip {
                choices.reverse();
            }
            if let Some(area) = choices
                .into_iter()
                .find(|a| !overlaps(*a, bar) && !history.is_some_and(|r| overlaps(*a, r)))
            {
                return Some(Panel { area, state, dpi });
            }
        }
        None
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
        if let Some((_, _, bounds)) = ruler_line(state) {
            dirty(bounds);
        }
        if state.mode == probe::Mode::Distance
            && let Some((p, _)) = state.current
            && let Some(lens) = self.measurement_lens(p)
        {
            dirty(lens);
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
        if let Some((a, b, _)) = ruler_line(state) {
            unsafe {
                let pen = CreatePen(PS_DOT, 1, 0xffffff);
                if !pen.is_null() {
                    let old = SelectObject(dc, pen);
                    let bg = SetBkColor(dc, 0);
                    let mode = SetBkMode(dc, OPAQUE as _);
                    MoveToEx(dc, a.0, a.1, null_mut());
                    LineTo(dc, b.0, b.1);
                    SetBkMode(dc, mode);
                    SetBkColor(dc, bg);
                    SelectObject(dc, old);
                    DeleteObject(pen);
                }
            }
        }
        if state.mode == probe::Mode::Distance
            && let Some((p, _)) = state.current
            && let Some(lens) = self.measurement_lens(p)
        {
            self.paint_lens(dc, p, lens, &format!("{}, {}", p.0, p.1));
        }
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
        if self.state.mode == probe::Mode::Distance {
            return [None, None];
        }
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
        let tight = self.state.mode != probe::Mode::Single && self.area.h < s(104);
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
            let top = if tight { 6 } else { 10 };
            let edge = RECT {
                left: frame.left + s(x),
                top: frame.top + s(top),
                right: frame.left + s(x + 16),
                bottom: frame.top + s(top + 16),
            };
            round(dc, edge, color, colorref(t.outline), s(6));
        };
        if self.state.mode == probe::Mode::Distance {
            let points = match (self.state.first, self.state.preview_point()) {
                (Some(((x1, y1), _)), Some(((x2, y2), _))) => {
                    format!("A ({x1}, {y1})  →  B ({x2}, {y2})")
                }
                (Some(((x, y), _)), _) => format!("A ({x}, {y})"),
                (_, Some(((x, y), _))) => format!("({x}, {y})"),
                _ => tr("量间距").to_owned(),
            };
            let kind = if self.state.locked {
                pick("点击重选", "Click to restart", "點擊重選")
            } else if e.marked() {
                pick("标注时不放大", "Zoom off for marks", "標註時不放大")
            } else {
                pick("原图坐标差", "Pixel offsets", "原圖座標差")
            };
            line(12, 9, 8, &format!("{points}  ·  {kind}"), t.secondary);
            line(12, 39, 8, &self.state.distance_label(), t.ink);
            if tight {
                return;
            }
            line(
                12,
                70,
                8,
                pick(
                    "方向键 1 px · 空格定点 · Tab 换边 · Esc 退出",
                    "Arrows 1 px · Space set · Tab move · Esc exit",
                    "方向鍵 1 px · 空格定點 · Tab 換邊 · Esc 退出",
                ),
                t.secondary,
            );
            return;
        }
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
            let top = if tight { 3 } else { 7 };
            let status = if let Some((a, b)) = self.state.colors() {
                let ratio = probe::ratio(a, b);
                chip(12, a);
                chip(110, b);
                line(35, top, 8, &hex(a), t.ink);
                line(134, top, 8, &hex(b), t.ink);
                line(221, top, 8, &probe::ratio_text(ratio), t.ink);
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
                    line(36, top, 8, &hex(color), t.ink);
                }
                let prompt = if self.state.first.is_none() {
                    pick("点击第一点", "Pick the first pixel", "點擊第一點")
                } else {
                    pick("点击第二点", "Pick the second pixel", "點擊第二點")
                };
                line(140, top, 8, prompt, t.ink);
                pick(
                    "Enter 复制 HEX · Tab 换边 · Esc 退出",
                    "Enter copy HEX · Tab move · Esc exit",
                    "Enter 複製 HEX · Tab 換邊 · Esc 退出",
                )
                .to_owned()
            };
            line(12, if tight { 27 } else { 36 }, 8, &status, t.secondary);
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
fn wrapped_strip_keeps_output_controls_visible_at_double_scale() {
    let screen = Area {
        x: 0,
        y: 0,
        w: 1280,
        h: 720,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(235)).unwrap();
    c.editing = true;
    c.editor.strip_dpi = 192;
    c.editor.tool = Tool::Box;
    c.editor.simple_toolbar = false;
    c.editor.show_picker = true;
    c.selection = Area {
        x: 0,
        y: 0,
        w: 1200,
        h: 190,
    };
    for action in [Action::Measure, Action::Compare] {
        c.switch_probe(action);
        let state = c.editor.sampling.as_mut().unwrap();
        state.first = Some(((30, 140), 0));
        state.current = Some(((30, 460), 0xffffff));
        state.locked = true;
        let layout = c.strip();
        let output = layout.items.iter().find(|i| i.0 == Action::Copy).unwrap().2;
        let center = (
            (output.left + output.right) / 2,
            (output.top + output.bottom) / 2,
        );
        let panel = c
            .probe_panel()
            .expect("keep the two-point controls on screen");
        assert!(!overlaps(panel.area, layout.outer));
        assert!(c.button(center) == Some(Action::Copy));
        if action == Action::Compare {
            let copy = panel.buttons()[1].unwrap().1;
            assert!(c.button((copy.x + 1, copy.y + 1)) == Some(Action::CopyContrast));
        }
        // Even when forced to use a one-line tip, avoid the strip.
        let r = c.sample_bounds((30, 460));
        assert!(r.bottom <= layout.outer.y || r.top >= layout.outer.y + layout.outer.h);
        assert!(c.editor.escape());
    }
}

#[test]
fn ruler_reachable_without_picker_unaffected_by_dpi_and_excluded_from_export() {
    let screen = Area {
        x: -1280,
        y: -720,
        w: 1280,
        h: 720,
    };
    let crop = Area {
        x: 0,
        y: 0,
        w: 550,
        h: 300,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(251)).unwrap();
    let dest = Canvas::allocate_dib(screen, BitmapSource::Fill(0)).unwrap();
    c.editing = true;
    c.selection = crop;
    c.editor.show_picker = false;
    let snapshot = |c: &Canvas| {
        dib::Packed::render(c)
            .unwrap()
            .inspect(|p| p.to_vec())
            .unwrap()
    };
    let before = snapshot(&c);
    for dpi in [96, 120, 144, 192] {
        c.editor.strip_dpi = dpi;
        for simple in [false, true] {
            c.editor.simple_toolbar = simple;
            let bar = c.strip();
            assert!(!bar.items.iter().any(|i| i.0 == Action::Sample));
            assert!(!bar.overflow.iter().any(|i| i.0 == Action::Sample));
            assert_eq!(
                bar.overflow
                    .iter()
                    .filter(|i| i.0 == Action::Measure)
                    .count(),
                1
            );
            c.switch_probe(Action::Measure);
            let state = c.editor.sampling.as_mut().unwrap();
            state.first = Some(((8, 15), 0));
            state.current = Some(((11, 19), 0));
            state.locked = true;
            let panel = c.probe_panel().unwrap();
            assert!(panel.state.distance_label().contains("5.00 px"));
            assert!(panel.buttons().iter().all(Option::is_none));
            assert!(c.control_cursor((panel.area.x + 4, panel.area.y + 4)) == Some(IDC_ARROW));
            for p in [(0, 0), (1279, 719), (11, 19)] {
                let r = c.measurement_lens(p).unwrap();
                assert!(r.left >= 0 && r.top >= 0 && r.right <= screen.w && r.bottom <= screen.h);
            }
            c.toolbar(dest.dc);
            assert!(snapshot(&c) == before);
            assert!(c.editor.escape());
            assert_eq!(c.selection, crop);
            assert!(c.adjustable());
        }
    }
    c.editor.tool = Tool::Box;
    c.editor.begin((6, 6));
    assert!(c.measurement_lens((8, 8)).is_none());
    c.editor.cancel();
    c.editor.whiteboard = true;
    c.switch_probe(Action::Measure);
    assert!(c.editor.sampling.is_none());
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
