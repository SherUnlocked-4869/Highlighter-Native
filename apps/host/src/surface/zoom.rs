//! Pin zoom is a view transform. No second bitmap, changes to the source
//! selection, or timer-driven redraws.
use super::*;

const LEVELS: [i32; 15] = [
    25, 33, 50, 67, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400,
];
const NORMAL: usize = 6;

#[derive(Clone, Copy)]
pub(super) struct Zoom {
    level: usize,
    remainder: i32,
    anchor: Option<(Pt, Area)>,
    sizing: bool,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            level: NORMAL,
            remainder: 0,
            anchor: None,
            sizing: false,
        }
    }
}

impl Zoom {
    pub(super) fn fit_image(&mut self, source: Area, work: RECT) -> Area {
        let width = (work.right - work.left).max(1);
        let height = (work.bottom - work.top).max(1);
        let available = (width as f64 / source.w as f64)
            .min(height as f64 / source.h as f64)
            .min(1.);
        self.level = LEVELS[..=NORMAL]
            .iter()
            .rposition(|v| *v as f64 <= 100. * available)
            .unwrap_or(0);
        let factor = available.min(LEVELS[self.level] as f64 / 100.);
        let w = ((source.w as f64 * factor).round() as i32).clamp(1, width);
        let h = ((source.h as f64 * factor).round() as i32).clamp(1, height);
        Area {
            x: work.left + (width - w) / 2,
            y: work.top + (height - h) / 2,
            w,
            h,
        }
    }

    pub(super) fn end_wheel(&mut self) {
        self.remainder = 0;
    }

    pub(super) fn interrupt(&mut self) {
        self.end_wheel();
        self.anchor = None;
    }

    // Recompute both dimensions from the DIB and both offsets from the first
    // view at this pointer. Rounding each previous view would accumulate drift.
    fn next(
        &mut self,
        source: Area,
        view: Area,
        point: Pt,
        delta: Option<i16>,
        work: RECT,
    ) -> Option<Area> {
        let width = work.right.checked_sub(work.left)?;
        let height = work.bottom.checked_sub(work.top)?;
        if width <= 0 || height <= 0 || view.w <= 0 || view.h <= 0 || source.w < 8 || source.h < 8 {
            return None;
        }
        let size = |level: usize| {
            let scale =
                |length: i32| ((i64::from(length) * i64::from(LEVELS[level]) + 50) / 100) as i32;
            (scale(source.w), scale(source.h))
        };
        let level = if let Some(delta) = delta {
            let total = self.remainder + i32::from(delta);
            self.remainder = total % WHEEL_DELTA as i32;
            let steps = total / WHEEL_DELTA as i32;
            if steps == 0 {
                return None;
            }
            let low = (0..NORMAL)
                .find(|&i| {
                    let (w, h) = size(i);
                    w >= 8 && h >= 8
                })
                .unwrap_or(NORMAL);
            let high = (low..LEVELS.len())
                .rfind(|&i| {
                    let (w, h) = size(i);
                    w <= width && h <= height
                })
                .unwrap_or(low);
            // A pin may already exceed this monitor after a drag. An upward
            // notch must never make it smaller, even under the new cap.
            let requested = self.level.saturating_add_signed(steps as isize);
            if steps > 0 {
                requested.min(high).max(self.level)
            } else {
                requested.clamp(low, high)
            }
        } else {
            self.end_wheel();
            NORMAL
        };
        if level == self.level {
            return None;
        }
        let (w, h) = size(level);
        let base = self
            .anchor
            .filter(|&(p, _)| p == point)
            .map_or(view, |(_, a)| a);
        let axis = |at: i32, start: i32, old: i32, new: i32, near: i32, far: i32| {
            let offset = (i64::from(at) - i64::from(start)).clamp(0, i64::from(old - 1));
            let scaled = (offset * i64::from(new) + i64::from(old / 2)) / i64::from(old);
            // Keep even the last pixel under the pointer. At 1:1 on a smaller
            // display the leading edge remains reachable without cropping data.
            at.saturating_sub((scaled as i32).min(new - 1))
                .clamp(near, far.saturating_sub(new).max(near))
        };
        self.level = level;
        self.anchor = Some((point, base));
        Some(Area {
            x: axis(point.0, base.x, base.w, w, work.left, work.right),
            y: axis(point.1, base.y, base.h, h, work.top, work.bottom),
            w,
            h,
        })
    }
}

impl Canvas {
    pub(super) fn paint_window(&self, dc: HDC) -> bool {
        if let Some(session) = &self.editor.reedit {
            return session.paint(self, dc);
        }
        let src = self.selection;
        let dst = self.screen;
        if self.premultiplied {
            let area = RECT {
                left: 0,
                top: 0,
                right: dst.w,
                bottom: dst.h,
            };
            return unsafe {
                FillRect(dc, &area, GetStockObject(WHITE_BRUSH)) != 0
                    && AlphaBlend(
                        dc,
                        0,
                        0,
                        dst.w,
                        dst.h,
                        self.dc,
                        0,
                        0,
                        src.w,
                        src.h,
                        BLENDFUNCTION {
                            BlendOp: 0,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255,
                            AlphaFormat: 1,
                        },
                    ) != 0
            };
        }
        if !self.pinned || (src.w, src.h) == (dst.w, dst.h) {
            return self.draw(dc, self.pinned);
        }
        // The pin DIB already contains the redactions and annotations.
        // Downsample text smoothly, but use exact pixel blocks for enlargement.
        let mode = if dst.w < src.w {
            HALFTONE
        } else {
            COLORONCOLOR
        };
        unsafe {
            SetStretchBltMode(dc, mode) != 0
                && (mode != HALFTONE || SetBrushOrgEx(dc, 0, 0, null_mut()) != 0)
                && StretchBlt(
                    dc, 0, 0, dst.w, dst.h, self.dc, src.x, src.y, src.w, src.h, SRCCOPY,
                ) != 0
        }
    }
}

pub(super) fn sizing(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.zoom.sizing))
}

pub(super) fn wheel(hwnd: HWND, (x, y): Pt, delta: i16) {
    let p = POINT { x, y };
    // Windows may route the wheel to the focused window instead of the one
    // under the mouse. Never zoom a covered pin, or steal focus to do it.
    if delta != 0 && unsafe { WindowFromPoint(p) == hwnd } {
        apply(hwnd, Some(p), Some(delta));
    }
}

pub(super) fn reset(hwnd: HWND) {
    if !pin::focused(hwnd) {
        return;
    }
    let mut p = POINT::default();
    let over = unsafe { GetCursorPos(&mut p) != 0 && WindowFromPoint(p) == hwnd };
    apply(hwnd, over.then_some(p), None);
}

fn apply(hwnd: HWND, pointer: Option<POINT>, delta: Option<i16>) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if style == 0
            || style & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) != 0
            || IsWindowVisible(hwnd) == 0
            || !GetCapture().is_null()
        {
            return;
        }
        let monitor = match pointer {
            Some(p) => MonitorFromPoint(p, MONITOR_DEFAULTTONULL),
            None => MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
    }
    let Some((view, before, mode, next)) = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        if !c.pinned || !c.pass.interactive() || c.editor.composing || c.editor.busy() {
            return None;
        }
        let view = c.screen;
        let point = pointer.map_or_else(
            || {
                (
                    view.x.saturating_add(view.w / 2),
                    view.y.saturating_add(view.h / 2),
                )
            },
            |p| (p.x, p.y),
        );
        let before = c.zoom;
        let mut bounds = info.rcWork;
        if delta.is_none()
            && (c.selection.w > bounds.right.saturating_sub(bounds.left)
                || c.selection.h > bounds.bottom.saturating_sub(bounds.top))
        {
            bounds = info.rcMonitor;
        }
        let next = c.zoom.next(c.selection, view, point, delta, bounds)?;
        // WM_WINDOWPOSCHANGING locks to screen, including inside SetWindowPos.
        // Publish the requested dimensions first, without holding a borrow
        // across the reentrant User32 call.
        c.screen = next;
        c.zoom.sizing = true;
        let mode = std::mem::replace(&mut c.pass, pin::Mode::Changing);
        Some((view, before, mode, next))
    }) else {
        return;
    };
    session::changed(hwnd);
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            next.x,
            next.y,
            next.w,
            next.h,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
        ) != 0
    };
    update(hwnd, |c| {
        if c.zoom.sizing {
            c.pass = mode;
            c.zoom.sizing = false;
            if !ok {
                c.screen = view;
                c.zoom = before;
            }
        }
    });
    if ok {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

#[test]
fn trial_a_pin_zoom() {
    let work = RECT {
        left: -1920,
        top: -1080,
        right: 0,
        bottom: -40,
    };
    let view = Area {
        x: -1200,
        y: -600,
        w: 401,
        h: 201,
    };
    let source = Area { x: 0, y: 0, ..view };
    let p = (-1103, -518);
    let mut a = Zoom::default();
    let mut b = Zoom::default();
    assert_eq!(a.next(source, view, p, Some(60), work), None);
    assert_eq!(b.next(source, view, p, Some(60), work), None);
    let larger = a.next(source, view, p, Some(60), work).unwrap();
    assert_eq!(
        larger,
        Area {
            x: -1210,
            y: -608,
            w: 441,
            h: 221
        }
    );
    let mut pos = larger;
    for _ in 0..3 {
        pos = a.next(source, pos, p, Some(-120), work).unwrap();
    }
    assert_eq!(a.next(source, pos, p, None, work), Some(view));
    assert_eq!(b.next(source, view, p, Some(60), work), Some(larger));
    let big = a.next(source, view, p, Some(i16::MAX), work).unwrap();
    assert_eq!(
        big,
        Area {
            x: -1604,
            y: -846,
            w: 1604,
            h: 804
        }
    );
    assert!(a.next(source, big, p, Some(120), work).is_none());
    let small = a.next(source, big, p, Some(i16::MIN), work).unwrap();
    assert_eq!((small.w, small.h), (100, 50));
    assert!(a.next(source, small, p, Some(-120), work).is_none());
    assert_eq!(a.next(source, small, p, None, work), Some(view));

    let tiny = Area { w: 8, ..view };
    assert!(a.next(tiny, tiny, p, Some(-120), work).is_none());
    let narrow = RECT {
        left: -1240,
        right: -735,
        ..work
    };
    let fit = a.next(source, view, p, Some(1200), narrow).unwrap();
    assert_eq!(fit.w, 501);
    assert_eq!(fit.x + fit.w, narrow.right);
}
