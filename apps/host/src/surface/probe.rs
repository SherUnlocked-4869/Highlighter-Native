//! Temporary inspections of the frozen DIB. Display decorations belong to
//! the toolbar. The editor's object list, source image and crop stay intact.
use super::*;

type Pixel = (Pt, u32); // physical bitmap position, Win32 COLORREF

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Single,
    Contrast,
    Distance,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    pub mode: Mode,
    pub first: Option<Pixel>,
    pub current: Option<Pixel>,
    pub locked: bool,
    pub flip: bool,
    last_mouse: Option<Pt>,
}

impl State {
    pub(super) fn guide(self, editor: &Editor) -> &'static str {
        match self.mode {
            Mode::Distance => pick(
                "量间距    方向键 1 px    空格定点    Tab 换边    F7 隐藏工具    Esc 退出",
                "Measure    Arrows 1 px    Space set point    Tab move    F7 hide tools    Esc exit",
                "量間距    方向鍵 1 px    空格定點    Tab 換邊    F7 隱藏工具    Esc 退出",
            ),
            Mode::Contrast => pick(
                "点两处固定    Ctrl+Enter 复制两色与比值    Enter 复制 HEX    C 单点    Tab 换边    Esc 退出",
                "Pick two points    Ctrl+Enter copy pair    Enter copy HEX    C single    Tab move    Esc exit",
                "點兩處固定    Ctrl+Enter 複製兩色與比值    Enter 複製 HEX    C 單點    Tab 換邊    Esc 退出",
            ),
            Mode::Single if editor.can_compare() => pick(
                "Enter 复制 HEX    C 比较两点    Tab 换边    F7 隐藏工具    Esc 退出",
                "Enter copy HEX    C compare    Tab move    F7 hide tools    Esc exit",
                "Enter 複製 HEX    C 比較兩點    Tab 換邊    F7 隱藏工具    Esc 退出",
            ),
            Mode::Single => pick(
                "原图取色    Enter 复制 HEX    Tab 换边    Esc 退出",
                "Original pixels    Enter copy HEX    Tab move    Esc exit",
                "原圖取色    Enter 複製 HEX    Tab 換邊    Esc 退出",
            ),
        }
    }

    fn point(&mut self, next: Option<Pixel>, accept: bool) {
        if self.mode == Mode::Single {
            self.current = next;
            return;
        }
        if self.locked && !accept {
            return;
        }
        let Some(pixel) = next else {
            if !self.locked {
                self.current = None;
            }
            return;
        };
        self.current = next;
        if accept {
            if self.first.is_none() || self.locked {
                self.first = Some(pixel);
                self.locked = false;
            } else {
                self.locked = true;
            }
        }
    }

    // Keep the cursor at A for keyboard refinement, but don't advertise
    // a second point until the pointer moves or the user confirms it.
    pub(super) fn preview_point(self) -> Option<Pixel> {
        self.current
            .filter(|p| self.locked || self.first.is_none_or(|a| a.0 != p.0))
    }

    pub fn colors(self) -> Option<(u32, u32)> {
        if self.mode != Mode::Contrast {
            return None;
        }
        Some((self.first?.1, self.preview_point()?.1))
    }

    pub(super) fn compact_label(self, editor: &Editor, color: u32) -> String {
        if self.mode == Mode::Distance {
            return self.distance_label();
        }
        if let Some((a, b)) = self.colors() {
            let value = ratio(a, b);
            return format!(
                "{} {}  {}  {}  Ctrl+Enter",
                editor::hex(a),
                editor::hex(b),
                ratio_text(value),
                threshold(value)
            );
        }
        if self.mode == Mode::Contrast {
            let hint = if self.first.is_some() {
                pick("点击第二点", "Pick the second pixel", "點擊第二點")
            } else {
                pick("点击第一点", "Pick the first pixel", "點擊第一點")
            };
            return format!("{}   {hint}", editor::hex(color));
        }
        if editor.can_compare() {
            return format!(
                "{}   Enter {}   C {}",
                editor::hex(color),
                tr("复制"),
                tr("比较两点")
            );
        }
        format!(
            "{}   RGB({}, {}, {})   Enter {}",
            editor::hex(color),
            color & 255,
            (color >> 8) & 255,
            (color >> 16) & 255,
            tr("复制")
        )
    }

    pub(super) fn distance_label(self) -> String {
        let (Some((a, _)), Some((b, _))) = (self.first, self.preview_point()) else {
            if self.first.is_some() {
                return pick("点击第二点", "Pick the second pixel", "點擊第二點").to_owned();
            }
            return pick(
                "原图坐标差 · 点选两个位置",
                "Source pixels · Pick two points",
                "原圖座標差 · 點選兩個位置",
            )
            .into();
        };
        let (dx, dy, length) = distance(a, b);
        platform_win::tr_format!(
            "水平 {dx} px    垂直 {dy} px    直线 {length:.2} px",
            "X {dx} px    Y {dy} px    Distance {length:.2} px",
            "水平 {dx} px    垂直 {dy} px    直線 {length:.2} px"
        )
    }

    fn nudge(&mut self, key: u16, screen: Area, crop: Area) {
        if self.mode != Mode::Distance || screen.w <= 0 || screen.h <= 0 {
            return;
        }
        let (x, y) = self
            .current
            .or(self.first)
            .map(|s| s.0)
            .unwrap_or((crop.x + crop.w / 2, crop.y + crop.h / 2));
        let (dx, dy) = match key {
            VK_LEFT => (-1, 0),
            VK_RIGHT => (1, 0),
            VK_UP => (0, -1),
            VK_DOWN => (0, 1),
            _ => return,
        };
        self.current = Some((
            (
                (x + dx).clamp(0, screen.w - 1),
                (y + dy).clamp(0, screen.h - 1),
            ),
            0,
        ));
    }

    pub fn summary(self) -> Option<String> {
        if !self.locked {
            return None;
        }
        let (a, b) = self.colors()?;
        Some(format!(
            "{}  {}  {}",
            editor::hex(a),
            editor::hex(b),
            ratio_text(ratio(a, b))
        ))
    }
}

fn distance(a: Pt, b: Pt) -> (u32, u32, f64) {
    let (dx, dy) = (a.0.abs_diff(b.0), a.1.abs_diff(b.1));
    (dx, dy, f64::from(dx).hypot(f64::from(dy)))
}

fn luminance(color: u32) -> f64 {
    let linear = |channel: u32| {
        let v = f64::from(channel & 255) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color) + 0.7152 * linear(color >> 8) + 0.0722 * linear(color >> 16)
}

pub(super) fn ratio(a: u32, b: u32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub(super) fn ratio_text(value: f64) -> String {
    for limit in [3., 4.5] {
        if value < limit && limit - value <= 0.005 {
            // A rounded number on its own is ambiguous when pasted into
            // another app. Keep even extremely close misses below the line.
            return if limit - value <= 0.000_000_5 {
                format!("<{limit}:1")
            } else {
                format!("{value:.6}:1")
            };
        }
    }
    format!("{value:.2}:1")
}

// Classify before formatting. These are reference thresholds for the two
// sampled sRGB pixels. Nothing here can assess a whole document's contrast.
pub(super) fn threshold(value: f64) -> &'static str {
    if value >= 4.5 {
        "≥ 4.5:1"
    } else if value >= 3. {
        "≥ 3:1  ·  < 4.5:1"
    } else {
        "< 3:1"
    }
}

impl Editor {
    pub(super) fn can_compare(&self) -> bool {
        self.show_picker && !self.whiteboard && self.reedit.is_none() && !self.marked()
    }

    fn probe_copy(&self, pair: bool, shift: bool) -> Option<(String, bool)> {
        let state = self.sampling?;
        let text = if pair {
            if !self.can_compare() {
                return None;
            }
            state.summary()?
        } else {
            if state.mode == Mode::Distance {
                return None;
            }
            editor::hex(state.current?.1)
        };
        Some((text, self.skip_history || shift))
    }
}

impl Canvas {
    pub(super) fn switch_probe(&mut self, action: Action) {
        let previous = self.editor.sampling;
        let mode = match action {
            Action::Sample if previous.is_some_and(|s| s.mode != Mode::Distance) => {
                self.editor.sampling = None;
                return;
            }
            Action::Sample if self.editor.show_picker => Mode::Single,
            Action::Measure
                if !self.pinned
                    && self.editing
                    && !self.editor.whiteboard
                    && self.editor.reedit.is_none() =>
            {
                if previous.is_some_and(|s| s.mode == Mode::Distance) {
                    self.editor.sampling = None;
                    return;
                }
                Mode::Distance
            }
            Action::Compare if self.editor.can_compare() => {
                if previous.is_some_and(|s| s.mode == Mode::Contrast) {
                    Mode::Single
                } else {
                    Mode::Contrast
                }
            }
            _ => return,
        };
        self.editor.sampling = Some(State {
            mode,
            flip: previous.is_some_and(|s| s.flip),
            ..State::default()
        });
    }

    fn read_pixel(&self, p: Pt) -> Option<Pixel> {
        let at = self.source_point(p);
        let color = unsafe { GetPixel(self.dc, at.0, at.1) };
        (color != CLR_INVALID).then_some((p, color))
    }

    pub(super) fn sample_point(&mut self, hwnd: HWND, p: Option<Pt>, accept: bool) {
        let Some(mut state) = self.editor.sampling else {
            return;
        };
        if state.locked && !accept {
            return;
        }
        if state.mode == Mode::Distance {
            // Windows may replay the same mouse move after a repaint. Keep
            // keyboard refinements until the pointer really changes.
            if !accept && state.last_mouse == p {
                return;
            }
            state.last_mouse = p;
            let point = p.map(|p| self.source_point(p)).filter(|&(x, y)| {
                (0..self.screen.w).contains(&x) && (0..self.screen.h).contains(&y)
            });
            // Geometry alone is sufficient. Do not read the color channel.
            state.point(point.map(|q| (q, 0)), accept);
        } else {
            state.point(p.and_then(|p| self.read_pixel(p)), accept);
        }
        self.update_probe(hwnd, state);
    }

    fn update_probe(&mut self, hwnd: HWND, state: State) {
        if self.editor.sampling != Some(state) {
            self.invalidate_probe(hwnd);
            self.editor.sampling = Some(state);
            self.invalidate_probe(hwnd);
        }
    }
}

pub(super) fn copy_color(hwnd: HWND, prior: Option<(u32, HWND)>, pair: bool, shift: bool) {
    let Some((image, (text, private))) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        Some((c.bmp, c.editor.probe_copy(pair, shift)?))
    }) else {
        return;
    };
    let prior =
        prior.unwrap_or_else(|| unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) });
    let result = dib::Packed::text_if_current(hwnd, &text, prior, private, || {
        session::foreground(hwnd)
            && CANVASES.with_borrow(|all| {
                all.get(&hwnd).is_some_and(|c| {
                    c.bmp == image
                        && c.editor
                            .probe_copy(pair, shift)
                            .is_some_and(|(still, skip)| still == text && skip == private)
                })
            })
    });
    feedback(
        hwnd,
        result,
        if pair {
            "已复制两色与比值"
        } else {
            "已复制颜色值"
        },
    );
}

fn feedback(hwnd: HWND, result: Result<(), &'static str>, success: &'static str) {
    update(hwnd, |c| {
        c.editor.status = Some(result.err().unwrap_or(success));
        unsafe {
            SetTimer(hwnd, FEEDBACK, 1500, None);
            InvalidateRect(hwnd, null_mut(), 0);
        }
    });
}

pub(super) fn key(hwnd: HWND, key: u16, first: bool) {
    let Some(state) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (!c.editor.busy()).then_some(c.editor.sampling).flatten()
    }) else {
        return;
    };
    if !session::foreground(hwnd) {
        return;
    }
    if state.mode == Mode::Distance && matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
        update(hwnd, |c| {
            let mut next = state;
            next.nudge(key, c.screen, c.selection);
            c.update_probe(hwnd, next);
        });
        return;
    }
    if !first {
        return;
    }
    match key {
        VK_RETURN | VK_SPACE if state.mode == Mode::Distance => {
            if state.current.is_some() {
                update(hwnd, |c| {
                    let mut next = state;
                    next.point(state.current, true);
                    c.update_probe(hwnd, next);
                });
            }
        }
        VK_RETURN => {
            let shift = unsafe { GetKeyState(VK_SHIFT.into()) } < 0;
            if unsafe { GetKeyState(VK_CONTROL.into()) } < 0 {
                if state.mode == Mode::Contrast {
                    dispatch(hwnd, Action::CopyContrast, None, shift);
                }
            } else {
                copy_color(hwnd, None, false, shift);
            }
        }
        VK_TAB => update(hwnd, |c| {
            if let Some(state) = c.editor.sampling.as_mut() {
                state.flip = !state.flip;
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
        }),
        VK_F7 => update(hwnd, |c| {
            c.reframe(VK_F7, false);
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }),
        VK_F6 => {
            session::changed(hwnd);
            update(hwnd, |c| {
                c.reselect(hwnd);
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            });
        }
        VK_C if state.mode != Mode::Distance && unsafe { GetKeyState(VK_CONTROL.into()) } >= 0 => {
            execute(hwnd, Action::Compare);
        }
        VK_SPACE if state.mode != Mode::Single => {
            if let Some((point, _)) = state.current {
                update(hwnd, |c| c.sample_point(hwnd, Some(point), true));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_uses_colorref_order_and_unrounded_thresholds() {
        let white = 0xffffff;
        assert_eq!(ratio(0, white), 21.);
        assert_eq!(ratio(0x34ae92, 0x34ae92), 1.);
        let borderline = ratio(white, 0x801ee0);
        assert_eq!(ratio(0x801ee0, white), borderline);
        assert!((borderline - 4.499803).abs() < 0.000001, "{borderline}");
        assert_eq!(threshold(borderline), "≥ 3:1  ·  < 4.5:1");
        assert!(ratio_text(borderline).starts_with("4.499"));
        assert_eq!(ratio_text(ratio(white, 0xfa6559)), "<4.5:1");
        assert_eq!(ratio_text(ratio(white, 0x309a98)), "<3:1");
        assert_eq!(ratio_text(4.5), "4.50:1");
        assert_eq!(ratio_text(3.), "3.00:1");
        assert_eq!(threshold(4.5), "≥ 4.5:1");
        assert_eq!(threshold(3.), "≥ 3:1  ·  < 4.5:1");
        assert_eq!(threshold(2.99999999), "< 3:1");
    }

    #[test]
    fn click_twice_to_lock_never_copy_hover_and_restart_on_third_point() {
        let a = Some(((8, 10), 0));
        let b = Some(((11, 21), 0xffffff));
        let mut s = State {
            mode: Mode::Contrast,
            ..Default::default()
        };
        s.point(a, false);
        assert!(s.first.is_none());
        s.point(a, true);
        s.point(b, false);
        assert!(s.summary().is_none());
        s.point(None, false);
        assert!(s.colors().is_none());
        assert_eq!(s.first, a);
        s.point(b, true);
        s.point(None, false);
        s.point(a, false);
        assert_eq!(s.summary().as_deref(), Some("#000000  #FFFFFF  21.00:1"));
        s.point(b, true);
        assert_eq!(s.first, b);
        assert!(!s.locked && s.summary().is_none());
    }

    #[test]
    fn keyboard_and_button_copy_respect_privacy_without_conflating_modes() {
        let mut e = Editor::default();
        e.show_picker = true;
        let mut probe = State::default();
        let a = Some(((3, 9), 0xfa6559));
        let b = Some(((5, 9), 0xffffff));
        probe.point(a, false);
        e.sampling = Some(probe);
        assert_eq!(e.probe_copy(false, false), Some(("#5965FA".into(), false)));
        assert!(e.probe_copy(true, true).is_none());
        probe.mode = Mode::Contrast;
        probe.point(a, true);
        probe.point(b, false);
        e.sampling = Some(probe);
        assert!(e.probe_copy(true, false).is_none());
        probe.point(b, true);
        e.sampling = Some(probe);
        for skip in [true, false] {
            e.skip_history = skip;
            for shift in [true, false] {
                let private = skip || shift;
                assert_eq!(
                    e.probe_copy(false, shift),
                    Some(("#FFFFFF".into(), private))
                );
                assert_eq!(
                    e.probe_copy(true, shift),
                    Some(("#5965FA  #FFFFFF  <4.5:1".into(), private))
                );
            }
        }
        probe.mode = Mode::Distance;
        e.sampling = Some(probe);
        assert!(e.probe_copy(true, true).is_none() && e.probe_copy(false, true).is_none());
    }

    #[test]
    fn first_point_keeps_keyboard_origin_without_showing_a_fake_second_point() {
        let a = Some(((10, 20), 0));
        for mode in [Mode::Contrast, Mode::Distance] {
            let mut s = State {
                mode,
                ..Default::default()
            };
            s.point(a, true);
            s.point(a, false);
            assert!(s.preview_point().is_none() && s.colors().is_none());
            assert_eq!(s.current, a);
            assert!(!s.distance_label().contains("0.00"));
            s.point(a, true);
            assert_eq!(s.preview_point(), a);
            if mode == Mode::Distance {
                assert!(s.distance_label().contains("0.00"));
            } else {
                assert_eq!(s.summary().as_deref(), Some("#000000  #000000  1.00:1"));
            }
            s.point(a, true);
            assert!(s.preview_point().is_none());
        }
    }

    #[test]
    fn reselect_from_each_probe_returns_to_framing_with_controls_visible() {
        let screen = Area {
            x: -800,
            y: 0,
            w: 800,
            h: 600,
        };
        let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(0)).unwrap();
        for mode in [Mode::Single, Mode::Contrast, Mode::Distance] {
            c.editing = true;
            c.selection = Area {
                x: 30,
                y: 10,
                w: 70,
                h: 120,
            };
            c.editor.sampling = Some(State {
                mode,
                ..Default::default()
            });
            c.editor.hide_tools = true;
            c.reselect(null_mut());
            assert!(c.editor.sampling.is_none() && !c.editor.hide_tools);
            assert!(!c.editing && c.selection == Area::default());
        }
    }

    #[test]
    fn only_plain_capture_can_compare_and_changes_reset_temporary_state() {
        let mut e = Editor::default();
        e.show_picker = true;
        assert!(e.can_compare());
        e.whiteboard = true;
        assert!(!e.can_compare());
        e.whiteboard = false;
        e.show_picker = false;
        assert!(!e.can_compare());
        e.show_picker = true;
        e.sampling = Some(State::default());
        assert!(e.escape() && e.sampling.is_none());
        e.sampling = Some(State::default());
        e.pick(Tool::Select);
        assert!(e.sampling.is_none());
        e.sampling = Some(State::default());
        e.new_selection();
        assert!(e.sampling.is_none());
        e.tool = Tool::Box;
        e.begin((4, 4));
        assert!(!e.can_compare());
    }

    #[test]
    fn ruler_measures_coordinate_differences_and_never_copies_a_color() {
        let a = (8, 15);
        let b = (11, 19);
        assert_eq!(distance(a, b), (3, 4, 5.));
        assert_eq!(distance(a, b), distance(b, a));
        assert_eq!(distance(a, a), (0, 0, 0.));
        let screen = Area {
            x: -1536,
            y: -175,
            w: 12,
            h: 20,
        };
        let mut s = State {
            mode: Mode::Distance,
            ..Default::default()
        };
        s.point(Some((a, 0)), true);
        s.point(Some(((10, 18), 0)), false);
        s.nudge(VK_RIGHT, screen, screen);
        s.nudge(VK_DOWN, screen, screen);
        s.point(s.current, true);
        assert!(s.locked);
        assert_eq!(s.current, Some((b, 0)));
        s.nudge(VK_RIGHT, screen, screen);
        s.nudge(VK_DOWN, screen, screen);
        assert_eq!(s.current, Some((b, 0)));
        assert!(s.colors().is_none() && s.summary().is_none());
        assert!(s.distance_label().contains("5.00 px"));
        for _ in 0..22 {
            s.nudge(VK_LEFT, screen, screen);
            s.nudge(VK_UP, screen, screen);
        }
        assert_eq!(s.first, Some((a, 0)));
        assert_eq!(s.current, Some(((0, 0), 0)));
    }

    #[test]
    fn sampling_uses_the_immutable_negative_origin_bitmap_at_any_dpi() {
        let screen = Area {
            x: -1536,
            y: -200,
            w: 1280,
            h: 720,
        };
        let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(0)).unwrap();
        c.editing = true;
        c.editor.show_picker = true;
        c.selection = Area {
            x: 0,
            y: 0,
            w: 640,
            h: 480,
        };
        let pink = 0x801ee0;
        unsafe {
            SetPixel(c.dc, 8, 15, pink);
        }
        for dpi in [96, 144, 192] {
            c.editor.strip_dpi = dpi;
            assert_eq!(c.read_pixel((8, 15)), Some(((8, 15), pink)));
            assert_eq!(c.read_pixel((-1, 0)), None);
            assert_eq!(c.read_pixel((1280, 5)), None);
        }
        assert!(!allow_press(Action::CopyContrast, WM_LBUTTONDBLCLK, true));
        assert!(!allow_release(Action::CopyContrast, false, true));
        assert!(!allow_release(Action::CopyContrast, true, false));
    }
}
