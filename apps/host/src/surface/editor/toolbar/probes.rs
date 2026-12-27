//! Sampling chrome. Only the fixed dock participates in hit testing.
//! A readout, its loupe and both endpoints are transparent to the pointer.
use super::*;
mod layout;
mod readout;
#[cfg(test)]
mod tests;

struct Readout {
    area: Area,
    state: probe::State,
    dpi: i32,
    zoom: bool,
}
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

fn ruler_line(state: probe::State) -> Option<(Pt, Pt)> {
    if state.mode != probe::Mode::Distance {
        return None;
    }
    Some((state.first?.0, state.preview_point()?.0))
}

// Avoid turning a diagonal into a full-display dirty region. Keep tiles
// between the first point, changing endpoint and the dock untouched.
fn line_damage(a: Pt, b: Pt, mut dirty: impl FnMut(RECT)) {
    let steps =
        a.0.abs_diff(b.0)
            .max(a.1.abs_diff(b.1))
            .div_ceil(128)
            .max(1);
    let mut prev = a;
    for step in 1..=steps {
        let at =
            |x: i32, y: i32| x + (i64::from(y - x) * i64::from(step) / i64::from(steps)) as i32;
        let next = (at(a.0, b.0), at(a.1, b.1));
        dirty(RECT {
            left: prev.0.min(next.0) - 2,
            top: prev.1.min(next.1) - 2,
            right: prev.0.max(next.0) + 3,
            bottom: prev.1.max(next.1) + 3,
        });
        prev = next;
    }
}

impl Canvas {
    pub(in crate::surface) fn invalidate_probe(&self, hwnd: HWND, dock_changed: bool) {
        let Some(state) = self.editor.sampling.filter(|_| !self.editor.hide_tools) else {
            return;
        };
        let dirty = |r: RECT| unsafe {
            InvalidateRect(hwnd, &r, 0);
        };
        let dock = self.probe_panel();
        if dock_changed && let Some(panel) = &dock {
            dirty(rect(panel.area));
        }
        if let Some(card) = self.readout(dock.as_ref()) {
            dirty(rect(card.area));
        }
        for (p, _) in [state.first, state.current].into_iter().flatten() {
            dirty(marker(p));
        }
        if let Some((a, b)) = ruler_line(state) {
            line_damage(a, b, dirty);
        }
    }

    pub(super) fn paint_probe(&self, dc: HDC, text: &Text, dock: Option<&Panel>) {
        let Some(state) = self.editor.sampling else {
            return;
        };
        if let Some((a, b)) = ruler_line(state) {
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
        if let Some(card) = self.readout(dock) {
            card.paint(self, dc, text);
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
        let x = self.area.x + space(2);
        let y = self.area.y + space(2);
        let w = space(pick(90, 114, 90)).min(self.area.w * 2 / 5);
        let area = Area {
            x,
            y,
            w,
            h: self.area.h - space(4),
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
                    x: x + w + space(4),
                    w: space(pick(122, 154, 122)).min(self.area.w - w - space(8)),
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
            s(theme.button_radius * 2),
        );
        let hint = match self.state.mode {
            probe::Mode::Distance if self.state.locked => pick(
                "已固定 · 点击重新测量 · 方向键微调 · Tab 换边 · Esc 退出",
                "Locked · Click to restart · Arrows 1 px · Tab move · Esc exit",
                "已固定 · 點擊重新測量 · 方向鍵微調 · Tab 換邊 · Esc 退出",
            ),
            probe::Mode::Distance => pick(
                "量间距    方向键微调 · 空格定点 · Tab 换边 · F7 隐藏 · Esc 退出",
                "Measure   Arrows 1 px · Space set · Tab move · F7 hide · Esc exit",
                "量間距    方向鍵微調 · 空格定點 · Tab 換邊 · F7 隱藏 · Esc 退出",
            ),
            probe::Mode::Contrast => pick(
                "C 切换 · Ctrl+Enter 复制",
                "C switch · Ctrl+Enter copy",
                "C 切換 · Ctrl+Enter 複製",
            ),
            probe::Mode::Single if !e.can_compare() => tr("请先撤销标注再比较两点"),
            probe::Mode::Single => pick(
                "C 切换 · Enter 复制 HEX · Tab 换边 · Esc 退出",
                "C switch · Enter copy HEX · Tab move · Esc exit",
                "C 切換 · Enter 複製 HEX · Tab 換邊 · Esc 退出",
            ),
        };
        let mut left = frame.left;
        for (action, b, label) in self.buttons().into_iter().flatten() {
            left = b.x + b.w;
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
            let ink =
                if action == Action::Compare && !e.disabled(action) && button.fill == t.surface {
                    t.link
                } else {
                    button.ink
                };
            text.draw(r, &wide(tr(label)), ink, CENTER | DT_END_ELLIPSIS);
        }
        if frame.right - left > s(64) {
            if left != frame.left {
                let divider = RECT {
                    left: left + s(2),
                    right: left + s(2) + 1,
                    top: frame.top + s(5),
                    bottom: frame.bottom - s(5),
                };
                unsafe {
                    SetDCBrushColor(dc, colorref(t.divider));
                    FillRect(dc, &divider, GetStockObject(DC_BRUSH));
                }
            }
            let r = RECT {
                left: left + s(4),
                right: frame.right - s(4),
                ..frame
            };
            text.draw(r, &wide(hint), t.secondary, CENTER | DT_END_ELLIPSIS);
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
        let r = c.readout(Some(&panel)).unwrap();
        assert!(!overlaps(r.area, layout.outer));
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
            assert!(!c.readout(Some(&panel)).unwrap().zoom);
            c.editor.sampling.as_mut().unwrap().locked = false;
            for p in [(0, 0), (1279, 719), (11, 19)] {
                c.editor.sampling.as_mut().unwrap().current = Some((p, 0));
                let card = c.readout(Some(&panel)).unwrap();
                let r = rect(card.area);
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
    c.switch_probe(Action::Measure);
    c.editor.sampling.as_mut().unwrap().current = Some(((8, 8), 0));
    assert!(!c.readout(None).unwrap().zoom);
    c.editor.sampling = None;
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
