//! Keyboard monitor selection belongs to the ordinary, unselected mask.
//! Browsing uses geometry only. Drop the old DIB before grabbing one screen.
use super::*;
use pin::compare::identity::{self, Display};

pub(super) struct Choice {
    screens: Vec<Display>,
    current: usize,
    pending: Option<usize>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Pass,
    Consume,
    Preview,
    Cancel,
    Confirm(Area),
}

fn ordered(mut screens: Vec<Display>) -> Vec<Display> {
    screens.sort_by_key(|m| (m.screen.x, m.screen.y));
    screens
}

fn eligible(c: &Canvas) -> bool {
    !c.editing
        && !c.pinned
        && c.anchor.is_none()
        && c.selection == Area::default()
        && c.editor.auto_action.is_none()
        && c.editor.fast_save.is_none()
        && !c.editor.whiteboard
        && c.editor.reedit.is_none()
        && !c.editor.busy()
        && !c.editor.marked()
        && !c.editor.composing
        && !c.editor.hide_tools
}

pub(super) fn visible(c: &Canvas) -> Option<&Choice> {
    let choice = c.smart.as_ref()?.monitors.as_ref()?;
    eligible(c).then_some(choice)
}

impl Choice {
    pub(super) fn load(c: &Canvas) -> Option<Self> {
        if !eligible(c) || unsafe { GetSystemMetrics(SM_CMONITORS) } < 2 {
            return None;
        }
        Self::new(identity::layout()?, c.screen)
    }

    fn new(screens: Vec<Display>, screen: Area) -> Option<Self> {
        let screens = ordered(screens);
        if screens.len() < 2
            || screens
                .windows(2)
                .any(|pair| pair[0].screen == pair[1].screen)
        {
            return None;
        }
        let current = screens.iter().position(|d| d.screen == screen)?;
        Some(Self {
            screens,
            current,
            pending: None,
        })
    }

    fn step(&mut self, key: u16, shift: bool) -> Step {
        let count = self.screens.len();
        let at = self.pending.unwrap_or(self.current);
        let n = match key {
            VK_TAB => (at + if shift { count - 1 } else { 1 }) % count,
            VK_1..=VK_9 if !shift => (key - VK_1) as usize,
            VK_NUMPAD1..=VK_NUMPAD9 if !shift => (key - VK_NUMPAD1) as usize,
            VK_ESCAPE if self.pending.take().is_some() => return Step::Cancel,
            VK_RETURN if !shift && self.pending.is_some() => {
                self.pending = None;
                if at == self.current {
                    return Step::Cancel;
                }
                return Step::Confirm(self.screens[at].screen);
            }
            _ if self.pending.is_some() => return Step::Consume,
            _ => return Step::Pass,
        };
        if n >= count {
            return Step::Consume;
        }
        self.pending = Some(n);
        Step::Preview
    }

    pub(super) fn label(&self) -> String {
        let i = self.pending.unwrap_or(self.current);
        let d = self.screens[i].screen;
        let name = pick("屏幕", "Display", "螢幕");
        format!(
            "{name} {}/{}    {} × {}",
            i + 1,
            self.screens.len(),
            d.w,
            d.h
        )
    }

    // Draw only into the window DC. The physical arrangement helps distinguish
    // two identically sized displays without collecting desktop thumbnails.
    pub(super) fn paint(
        &self,
        dc: HDC,
        screen: Area,
        dpi: i32,
        theme: &platform_win::appearance::ToolbarTheme,
    ) -> bool {
        use platform_win::appearance::colorref;
        let t = theme.tones;
        let Some(selected) = self.pending else {
            return false;
        };
        let dip = |n: i32| n * dpi.clamp(96, 240) / 96;
        let w = dip(410).min(screen.w);
        let h = dip(192).min(screen.h);
        let x = (screen.w - w) / 2;
        let y = (screen.h - h) / 2;
        let line = dip(36).min(h / 3);
        let text = UiText::new(dc, dip(13));
        let label = |bounds: RECT, value: &str, ink| {
            text.draw(
                bounds,
                &wide(value),
                ink,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        };
        unsafe {
            crate::chrome::round(
                dc,
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                colorref(t.surface),
                colorref(t.divider),
                dip(theme.radius * 2),
            );
            SetBkMode(dc, TRANSPARENT as i32);
            dib::select_caption_font(dc);
            label(
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + line,
                },
                &self.label(),
                t.ink,
            );
            let hint = pick(
                "Tab / 数字选屏    Enter 确认    Esc 取消",
                "Tab / 1–9 Select    Enter Confirm    Esc Cancel",
                "Tab / 數字選擇    Enter 確認    Esc 取消",
            );
            label(
                RECT {
                    left: x,
                    top: y + h - line,
                    right: x + w,
                    bottom: y + h,
                },
                hint,
                t.secondary,
            );
            let bounds = Area {
                x: x + dip(16),
                y: y + line,
                w: w - dip(32),
                h: h - line * 2,
            };
            for (i, r) in self.map(bounds).into_iter().enumerate() {
                let choice = theme.button(i == selected, false, false, false, false);
                let edge = if i == selected {
                    choice.edge
                } else {
                    t.outline
                };
                crate::chrome::round(
                    dc,
                    r,
                    colorref(choice.fill),
                    colorref(edge),
                    dip(theme.button_radius * 2),
                );
                if r.right - r.left >= 16 && r.bottom - r.top >= 16 {
                    label(r, &(i + 1).to_string(), choice.ink);
                }
            }
        }
        true
    }

    fn map(&self, bounds: Area) -> Vec<RECT> {
        let areas = || self.screens.iter().map(|d| d.screen);
        let left = areas().map(|a| a.x).min().unwrap_or_default();
        let top = areas().map(|a| a.y).min().unwrap_or_default();
        let right = areas()
            .map(|a| a.x.saturating_add(a.w))
            .max()
            .unwrap_or_default();
        let bottom = areas()
            .map(|a| a.y.saturating_add(a.h))
            .max()
            .unwrap_or_default();
        let width = f64::from(right) - f64::from(left);
        let height = f64::from(bottom) - f64::from(top);
        let scale = (bounds.w as f64 / width).min(bounds.h as f64 / height);
        if !scale.is_finite() || scale <= 0. {
            return Vec::new();
        }
        let x = bounds.x + (bounds.w - (width * scale).round() as i32) / 2;
        let y = bounds.y + (bounds.h - (height * scale).round() as i32) / 2;
        areas()
            .map(|a| {
                let px = x + ((f64::from(a.x) - f64::from(left)) * scale).round() as i32;
                let py = y + ((f64::from(a.y) - f64::from(top)) * scale).round() as i32;
                let w = (a.w as f64 * scale).round() as i32;
                let h = (a.h as f64 * scale).round() as i32;
                let gap = 2.min(w.min(h) / 4);
                RECT {
                    left: px + gap,
                    top: py + gap,
                    right: px + w.max(1) - gap,
                    bottom: py + h.max(1) - gap,
                }
            })
            .collect()
    }
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> bool {
    if !matches!(
        msg,
        WM_KEYDOWN
            | WM_CHAR
            | WM_KILLFOCUS
            | WM_CANCELMODE
            | WM_MOUSEWHEEL
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
    ) {
        return false;
    }
    let leaving = matches!(msg, WM_KILLFOCUS | WM_CANCELMODE);
    let step = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd).filter(|c| eligible(c))?;
        let smart = c.smart.as_mut()?;
        let choice = smart.monitors.as_mut()?;
        let active = choice.pending.is_some();
        let step = if leaving && active {
            choice.pending = None;
            Step::Cancel
        } else if msg == WM_KEYDOWN
            && first_press(lp)
            && session::foreground(hwnd)
            && unsafe {
                GetFocus() == hwnd
                    && GetKeyState(VK_CONTROL.into()) >= 0
                    && GetKeyState(VK_MENU.into()) >= 0
                    && GetKeyState(VK_LWIN.into()) >= 0
                    && GetKeyState(VK_RWIN.into()) >= 0
            }
        {
            choice.step(wp as u16, unsafe { GetKeyState(VK_SHIFT.into()) < 0 })
        } else if active {
            Step::Consume
        } else {
            Step::Pass
        };
        match step {
            Step::Preview if !active => smart.stop(hwnd),
            Step::Cancel | Step::Confirm(_) => smart.reset(hwnd),
            _ => {}
        }
        Some(step)
    });
    match step {
        Some(Step::Confirm(target)) => switch(hwnd, target),
        Some(Step::Preview | Step::Cancel) => unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        },
        Some(Step::Consume) => {}
        _ => return false,
    }
    !leaving
}

fn switch(hwnd: HWND, target: Area) {
    let Some((bitmap, screens)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        Some((c.bmp, visible(c)?.screens.clone()))
    }) else {
        return;
    };
    let current = || identity::layout().map(ordered).as_ref() == Some(&screens);
    if !session::foreground(hwnd) || !current() {
        if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.bmp == bitmap)) {
            unsafe {
                DestroyWindow(hwnd);
            }
            crate::tools::surface_notice("显示器配置已变化，请重新截图");
        }
        return;
    }
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
    let Some((hidden, guard, skip, locked, picker, style)) = CANVASES.with_borrow_mut(|all| {
        let c = all
            .get_mut(&hwnd)
            .filter(|c| c.bmp == bitmap && eligible(c))?;
        let e = &mut c.editor;
        Some((
            e.hidden_home.take(),
            e.tray_click.take(),
            e.skip_history,
            e.skip_history_locked,
            e.show_picker,
            e.output,
        ))
    }) else {
        return;
    };
    // Use a new HWND and a fresh editor. Neither queued key releases nor the
    // previous screen's pointer, crop, undo or automatic actions travel along.
    if unsafe { DestroyWindow(hwnd) } == 0 {
        update(hwnd, |c| {
            if c.bmp == bitmap {
                c.editor.hidden_home = hidden;
                c.editor.tray_click = guard;
            }
        });
        return;
    }
    if !current() || CANVASES.with_borrow(|all| all.values().any(|c| !c.pinned)) {
        return crate::tools::surface_notice("显示器配置已变化，请重新截图");
    }
    let mut c = match Canvas::frozen(target, false, hidden) {
        Ok(c) => c,
        Err(message) => return crate::tools::surface_notice(message),
    };
    if !current() {
        return crate::tools::surface_notice("显示器配置已变化，请重新截图");
    }
    c.editor.skip_history = skip;
    c.editor.skip_history_locked = locked;
    c.editor.show_picker = picker;
    c.editor.output = style;
    c.editor.tray_click = guard;
    c.editor.delivery = drafts::Delivery::start(&c.editor);
    if show(owner, false, c).is_null() {
        crate::tools::surface_notice("无法完整显示截图遮罩，请重新截图");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_picker_paints_the_selected_display_in_the_active_theme() {
        use platform_win::appearance::{Tones, ToolbarTheme, colorref};
        let monitors = identity::sample_layout();
        let mut choice = Choice::new(monitors.clone(), monitors[0].screen).unwrap();
        assert_eq!(choice.step(VK_TAB, false), Step::Preview);
        for (dpi, dark) in [(96, false), (120, true), (144, false)] {
            let screen = Area {
                x: 0,
                y: 0,
                w: 490 * dpi / 96,
                h: 272 * dpi / 96,
            };
            let theme = ToolbarTheme::new(Tones::resolve(dark, 0x1455cf), 12, false);
            crate::surface::paint_sample(
                &format!("display-menu-{dpi}"),
                screen.w,
                screen.h,
                |dc| {
                    assert!(choice.paint(dc, screen, dpi, &theme));
                    let selected = choice.pending.unwrap();
                    let map = choice.map(Area {
                        x: (screen.w - 410 * dpi / 96) / 2 + 16 * dpi / 96,
                        y: (screen.h - 192 * dpi / 96) / 2 + 36 * dpi / 96,
                        w: (410 - 32) * dpi / 96,
                        h: (192 - 72) * dpi / 96,
                    });
                    let r = map[selected];
                    assert_eq!(
                        unsafe { GetPixel(dc, r.left + 6, (r.top + r.bottom) / 2) },
                        colorref(theme.tones.primary)
                    );
                },
            );
        }
    }

    #[test]
    fn preview_never_commits_a_target_until_enter() {
        let mut monitors = identity::sample_layout();
        monitors.reverse();
        let (main, left) = (monitors[0].screen, monitors[1].screen);
        let mut choice = Choice::new(monitors, main).unwrap();
        assert_eq!(choice.current, 1);
        assert_eq!(choice.step(VK_RETURN, false), Step::Pass);
        assert_eq!(choice.step(VK_ESCAPE, false), Step::Pass);
        assert_eq!(choice.step(VK_TAB, false), Step::Preview);
        assert_eq!(choice.pending, Some(0));
        assert_eq!(choice.step(VK_C, false), Step::Consume);
        assert_eq!(choice.step(VK_ESCAPE, false), Step::Cancel);
        assert_eq!(choice.step(VK_RETURN, false), Step::Pass);
        assert_eq!(choice.step(VK_NUMPAD2, false), Step::Preview);
        assert_eq!(choice.step(VK_RETURN, false), Step::Cancel);
        assert_eq!(choice.step(VK_1, false), Step::Preview);
        assert_eq!(choice.step(VK_RETURN, false), Step::Confirm(left));
        assert_eq!(choice.step(VK_RETURN, false), Step::Pass);
        assert!(choice.pending.is_none());
    }

    #[test]
    fn single_display_mirroring_and_missing_origin_skip_the_picker() {
        let mut monitors = identity::sample_layout();
        let screen = monitors[0].screen;
        assert!(Choice::new(monitors.clone(), Area::default()).is_none());
        monitors[1].screen = screen;
        assert!(Choice::new(monitors.clone(), screen).is_none());
        monitors.pop();
        assert!(Choice::new(monitors, screen).is_none());
    }

    #[test]
    fn mini_map_and_tab_order_follow_physical_layout_on_mixed_displays() {
        let mut monitors = identity::sample_layout();
        let mut above = monitors[1].clone();
        above.screen = Area {
            x: 0,
            y: -720,
            w: 1280,
            h: 720,
        };
        let left = monitors[0].screen;
        monitors.push(above);
        let mut choice = Choice::new(monitors.clone(), left).unwrap();
        assert_eq!(choice.step(VK_TAB, true), Step::Preview);
        assert_eq!(choice.pending, Some(2));
        let frames = choice.map(Area {
            x: 40,
            y: 20,
            w: 380,
            h: 140,
        });
        assert_eq!(frames.len(), 3);
        assert!(frames[0].right < frames[2].left);
        assert!(frames[1].bottom < frames[2].top);
        for frame in frames {
            assert!(frame.left >= 40 && frame.right <= 420);
            assert!(frame.top >= 20 && frame.bottom <= 160);
        }
        assert_eq!(ordered(monitors.clone()), choice.screens);
        monitors[1].screen.w -= 1;
        assert_ne!(ordered(monitors), choice.screens);
    }

    #[test]
    fn automatic_commands_drag_selection_editing_and_whiteboard_are_excluded() {
        let area = Area {
            x: 0,
            y: 0,
            w: 96,
            h: 64,
        };
        let mut c = Canvas::allocate_dib(area, BitmapSource::Fill(0)).unwrap();
        assert!(eligible(&c));
        for action in [
            Action::Pin,
            Action::Copy,
            Action::Save,
            Action::Ocr,
            Action::ImageTranslate,
            Action::Long,
        ] {
            c.editor.auto_action = Some(action);
            assert!(!eligible(&c));
        }
        c.editor.auto_action = None;
        c.anchor = Some((2, 1));
        assert!(!eligible(&c));
        c.anchor = None;
        c.selection = area;
        assert!(!eligible(&c));
        c.selection = Area::default();
        c.editing = true;
        assert!(!eligible(&c));
        c.editing = false;
        c.editor.whiteboard = true;
        assert!(!eligible(&c));
    }
}
