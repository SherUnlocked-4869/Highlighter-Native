//! Pin zoom is a view transform. The cropped DIB stays at source resolution.
use super::*;
use std::cell::RefCell;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

const MIN_ZOOM: f64 = 0.2;
const MAX_ZOOM: f64 = 3.;
pub(super) const BADGE_TIMER: usize = 107;
const BADGE_HOLD: u32 = 550;
const BADGE_FONT_DIP: i32 = 12;

#[derive(Clone, Copy)]
pub(super) struct Zoom {
    scale: f64,
    initial_fit: f64,
    wheel_factor: f64,
    remainder: i32,
    anchor: Option<(Pt, Area)>,
    badge: Option<u32>,
    sizing: bool,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.,
            initial_fit: 1.,
            wheel_factor: 1.1,
            remainder: 0,
            anchor: None,
            badge: None,
            sizing: false,
        }
    }
}

impl Zoom {
    // Snapshot once when showing a new pin, after any initial image fitting.
    // Temporary capture canvases never need to read this preference.
    pub(super) fn configure(&mut self, source: Area, view: Area, step_percent: u32) {
        self.wheel_factor = 1. + f64::from(step_percent) / 100.;
        self.badge = None;
        // Gallery pins inherit the fitted editor viewport without passing
        // through fit_image. Keep any more precise fit we already computed.
        let pixels = |n| (f64::from(n) * self.scale).round() as i32;
        if source.w > 0
            && source.h > 0
            && view.w > 0
            && view.h > 0
            && (pixels(source.w), pixels(source.h)) != (view.w, view.h)
        {
            self.scale = if source.w >= source.h {
                f64::from(view.w) / f64::from(source.w)
            } else {
                f64::from(view.h) / f64::from(source.h)
            };
            self.initial_fit = self.initial_fit.min(self.scale);
            self.interrupt();
        }
    }

    pub(super) fn fit_image(&mut self, source: Area, work: RECT) -> Area {
        let width = work.right.saturating_sub(work.left).max(1);
        let height = work.bottom.saturating_sub(work.top).max(1);
        let factor = (width as f64 / source.w as f64)
            .min(height as f64 / source.h as f64)
            .min(1.);
        self.initial_fit = factor;
        self.scale = factor;
        self.badge = None;
        self.interrupt();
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
        pointer: Option<POINT>,
        delta: Option<i16>,
        work: RECT,
        live: bool,
    ) -> Option<Area> {
        // Only live pins follow the pointer on a wheel step. If growth has
        // pushed a static pin away from an edge, shrink in place from its
        // current corner instead of bouncing back toward the edge.
        let point = if delta.is_some() && !live {
            self.anchor = None;
            (view.x, view.y)
        } else if let Some(p) = pointer {
            (p.x, p.y)
        } else {
            (
                view.x.saturating_add(view.w / 2),
                view.y.saturating_add(view.h / 2),
            )
        };
        let width = work.right.checked_sub(work.left)?;
        let height = work.bottom.checked_sub(work.top)?;
        if width <= 0 || height <= 0 || view.w <= 0 || view.h <= 0 || source.w < 8 || source.h < 8 {
            return None;
        }
        let factor = if let Some(delta) = delta {
            let total = self.remainder + i32::from(delta);
            self.remainder = total % WHEEL_DELTA as i32;
            let steps = total / WHEEL_DELTA as i32;
            if steps == 0 {
                return None;
            }
            let high = MAX_ZOOM
                .min(f64::from(width) / f64::from(source.w))
                .min(f64::from(height) / f64::from(source.h));
            // Very large imported images can start below 20%. Keep that fit
            // reachable instead of jumping to the normal minimum on a notch.
            let low = MIN_ZOOM
                .max(8. / f64::from(source.w.min(source.h)))
                .min(self.initial_fit)
                .min(high);
            let requested = self.scale * self.wheel_factor.powi(steps);
            // A pin may already exceed this monitor after a drag. Cap any
            // further growth but let it shrink one step at a time.
            if steps > 0 {
                requested.min(high).max(self.scale)
            } else {
                requested.max(low).min(self.scale)
            }
        } else {
            self.end_wheel();
            1.
        };
        if factor == self.scale {
            return None;
        }
        self.scale = factor;
        let size = |length: i32| ((f64::from(length) * factor).round() as i32).max(1);
        let (w, h) = (size(source.w), size(source.h));
        // A 5% step may be less than one pixel. Retain the fractional scale
        // for the next notch without asking User32 to resize an identical view.
        if (w, h) == (view.w, view.h) {
            return None;
        }
        let base = self
            .anchor
            .filter(|&(p, _)| p == point)
            .map_or(view, |(_, a)| a);
        let axis = |at: i32, start: i32, old: i32, new: i32, near: i32, far: i32| {
            let offset = (i64::from(at) - i64::from(start)).clamp(0, i64::from(old - 1));
            let scaled = (offset * i64::from(new) + i64::from(old / 2)) / i64::from(old);
            // Keep the existing overhang of a pin straddling a monitor seam
            // or the taskbar. Only shift by the extra space needed to grow,
            // and leave a draggable strip if it shrinks offscreen.
            let grip = (new / 2).clamp(1, 24).min(far.saturating_sub(near));
            let low = near
                .min(start)
                .max(near.saturating_add(grip).saturating_sub(new));
            let high = far
                .max(start.saturating_add(old))
                .saturating_sub(new)
                .min(far.saturating_sub(grip))
                .max(low);
            at.saturating_sub((scaled as i32).min(new - 1))
                .clamp(low, high)
        };
        self.anchor = Some((point, base));
        self.badge = Some(percent(factor));
        Some(Area {
            x: axis(point.0, base.x, base.w, w, work.left, work.right),
            y: axis(point.1, base.y, base.h, h, work.top, work.bottom),
            w,
            h,
        })
    }
}

fn percent(scale: f64) -> u32 {
    (scale * 100.).round().clamp(0., 9999.) as u32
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

struct BadgeFont {
    dpi: u32,
    font: HFONT,
}
impl Drop for BadgeFont {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
        }
    }
}
thread_local! {
    static BADGE_FONTS: RefCell<Vec<BadgeFont>> = const { RefCell::new(Vec::new()) };
}
fn badge_font(dpi: u32) -> HFONT {
    BADGE_FONTS.with(|fonts| {
        if let Some(found) = fonts.borrow().iter().find(|f| f.dpi == dpi) {
            return found.font;
        }
        let height = -((BADGE_FONT_DIP * dpi as i32 + 48) / 96).max(1);
        let font = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                0,
                w!("Consolas"),
            )
        };
        let mut fonts = fonts.borrow_mut();
        if fonts.len() == 4 {
            fonts.remove(0);
        }
        fonts.push(BadgeFont { dpi, font });
        font
    })
}

fn coverage(px: i32, py: i32, w: i32, h: i32, r: f32) -> f32 {
    let (wf, hf) = (w as f32, h as f32);
    let mut hits = 0;
    for sy in 0..4 {
        let y = py as f32 + (sy as f32 + 0.5) * 0.25;
        for sx in 0..4 {
            let x = px as f32 + (sx as f32 + 0.5) * 0.25;
            let qx = (x - wf * 0.5).abs() - (wf * 0.5 - r);
            let qy = (y - hf * 0.5).abs() - (hf * 0.5 - r);
            if qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) <= r {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.
}

// Same placement and colors as the original pin #zoomBadge: top center,
// 12 DIP Consolas, white on rgba(20,20,22,.76). Display only; never exported.
pub(super) fn paint_badge(hwnd: HWND, dc: HDC, c: &Canvas) {
    let Some(value) = c.zoom.badge else { return };
    if !c.pinned || dc.is_null() {
        return;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.clamp(96, 480);
    draw_badge(dc, c.screen, dpi, value);
}

fn draw_badge(dc: HDC, area: Area, dpi: u32, value: u32) {
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let font = badge_font(dpi);
    if font.is_null() {
        return;
    }
    let label = wide(&format!("{value}%"));
    let count = label.len() as i32 - 1;
    let mem = unsafe { CreateCompatibleDC(dc) };
    if mem.is_null() {
        return;
    }
    let previous = unsafe { SelectObject(mem, font) };
    let mut size = SIZE::default();
    if previous.is_null()
        || unsafe { GetTextExtentPoint32W(mem, label.as_ptr(), count, &mut size) } == 0
        || size.cx <= 0
        || size.cy <= 0
    {
        unsafe {
            DeleteDC(mem);
        }
        return;
    }
    let dpi = dpi as i32;
    let pad_x = (8 * dpi + 48) / 96;
    let pad_y = (4 * dpi + 48) / 96;
    let width = size.cx + 2 * pad_x;
    let height = size.cy + 2 * pad_y;
    if width > area.w || height > area.h {
        unsafe {
            DeleteDC(mem);
        }
        return;
    }
    let radius = ((5 * dpi + 48) / 96).clamp(0, width.min(height) / 2) as f32;
    let top = ((10 * dpi + 48) / 96).min(area.h - height);
    let left = (area.w - width) / 2;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    let bmp = unsafe { CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    if bmp.is_null() || bits.is_null() {
        unsafe {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(mem);
        }
        return;
    }
    let old = unsafe { SelectObject(mem, bmp) };
    if old.is_null() {
        unsafe {
            DeleteObject(bmp);
            DeleteDC(mem);
        }
        return;
    }
    unsafe {
        let pixels = bits.cast::<u32>();
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        SetBkMode(mem, TRANSPARENT as i32);
        SetTextColor(mem, 0xffffff);
        DrawTextW(
            mem,
            label.as_ptr().cast_mut(),
            count,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        GdiFlush();
        for py in 0..height {
            for px in 0..width {
                let index = (py * width + px) as usize;
                let glyph = (*pixels.add(index) >> 16 & 0xff) as f32 / 255.;
                let shape = coverage(px, py, width, height, radius);
                let backdrop = 0.76 * shape;
                let alpha = glyph + backdrop * (1. - glyph);
                let mix = |channel: f32| {
                    (255. * glyph + channel * backdrop * (1. - glyph))
                        .round()
                        .clamp(0., 255.) as u32
                };
                *pixels.add(index) = ((alpha * 255.).round().clamp(0., 255.) as u32) << 24
                    | mix(20.) << 16
                    | mix(20.) << 8
                    | mix(22.);
            }
        }
        GdiFlush();
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        AlphaBlend(
            dc, left, top, width, height, mem, 0, 0, width, height, blend,
        );
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
    }
}

pub(super) fn expire(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, BADGE_TIMER);
    }
    let mut changed = false;
    update(hwnd, |c| {
        changed = c.zoom.badge.take().is_some();
    });
    if changed {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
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
        // Match the monitor containing most of the pin, even when the mouse
        // is over a sliver of the window on another display.
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
    }
    let live = live::pointer_zoom(hwnd);
    let Some((view, before, mode, next)) = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        if !c.pinned
            || c.zoom.sizing
            || !c.pass.interactive()
            || c.editor.composing
            || c.editor.busy()
        {
            return None;
        }
        let view = c.screen;
        let before = c.zoom;
        let mut bounds = info.rcWork;
        if view.x >= bounds.right
            || view.y >= bounds.bottom
            || view.x.saturating_add(view.w) <= bounds.left
            || view.y.saturating_add(view.h) <= bounds.top
            || (delta.is_none()
                && (c.selection.w > bounds.right.saturating_sub(bounds.left)
                    || c.selection.h > bounds.bottom.saturating_sub(bounds.top)))
        {
            bounds = info.rcMonitor;
        }
        let next = c
            .zoom
            .next(c.selection, view, pointer, delta, bounds, live)?;
        // WM_WINDOWPOSCHANGING locks to screen, including inside SetWindowPos.
        // Publish the requested dimensions first, without holding a borrow
        // across the reentrant User32 call.
        c.screen = next;
        c.zoom.sizing = true;
        if !live {
            c.prepare_zoom_frame(hwnd);
        }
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
            SWP_NOACTIVATE
                | SWP_NOZORDER
                | SWP_NOCOPYBITS
                | if (next.x, next.y) == (view.x, view.y) {
                    SWP_NOMOVE
                } else {
                    0
                },
        ) != 0
    };
    update(hwnd, |c| {
        if c.zoom.sizing {
            c.pass = mode;
            if !ok {
                c.release_zoom_frame();
                c.screen = view;
                c.zoom = before;
            }
        }
    });
    if ok {
        // WM_PAINT is low priority. Leaving it queued during a wheel burst
        // shows the previous pixels inside several different window sizes.
        unsafe {
            if RedrawWindow(
                hwnd,
                null_mut(),
                null_mut(),
                RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE | RDW_NOCHILDREN,
            ) == 0
            {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
        update(hwnd, |c| {
            if c.zoom.sizing {
                c.release_zoom_frame();
                c.zoom.sizing = false;
            }
        });
        if unsafe { SetTimer(hwnd, BADGE_TIMER, BADGE_HOLD, None) } == 0 {
            update(hwnd, |c| c.zoom.badge = None);
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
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
    let p = Some(POINT { x: -1103, y: -518 });
    let live_step = |zoom: &mut Zoom, view, delta| zoom.next(source, view, p, delta, work, true);
    let mut a = Zoom::default();
    let mut b = Zoom::default();
    assert_eq!(live_step(&mut a, view, Some(60)), None);
    assert_eq!(live_step(&mut b, view, Some(60)), None);
    let larger = live_step(&mut a, view, Some(60)).unwrap();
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
        pos = live_step(&mut a, pos, Some(-120)).unwrap();
    }
    assert_eq!(live_step(&mut a, pos, None), Some(view));
    assert_eq!(live_step(&mut b, view, Some(60)), Some(larger));
    // The original 401 x 201 image reaches 300% and 20% on this monitor.
    let big = live_step(&mut a, view, Some(i16::MAX)).unwrap();
    assert_eq!(
        big,
        Area {
            x: -1394,
            y: -764,
            w: 1203,
            h: 603
        }
    );
    assert!(live_step(&mut a, big, Some(120)).is_none());
    let small = live_step(&mut a, big, Some(i16::MIN)).unwrap();
    assert_eq!((small.w, small.h), (80, 40));
    assert!(live_step(&mut a, small, Some(-120)).is_none());
    assert_eq!(live_step(&mut a, small, None), Some(view));

    let tiny = Area { w: 8, ..view };
    assert!(a.next(tiny, tiny, p, Some(-120), work, true).is_none());
    let narrow = RECT {
        left: -1240,
        right: -735,
        ..work
    };
    let fit = a.next(source, view, p, Some(1200), narrow, true).unwrap();
    assert_eq!((fit.w, fit.h), (narrow.right - narrow.left, 253));
    assert_eq!(fit.x + fit.w, narrow.right);
}

#[test]
fn zoom_badge_tracks_visible_percent_and_clears_on_new_pin() {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1000,
        bottom: 600,
    };
    let source = Area {
        x: 0,
        y: 0,
        w: 400,
        h: 200,
    };
    let view = Area {
        x: 200,
        y: 100,
        ..source
    };
    let p = Some(POINT { x: 300, y: 200 });
    let mut zoom = Zoom::default();
    zoom.configure(source, view, 10);
    assert_eq!(zoom.badge, None);
    let larger = zoom.next(source, view, p, Some(120), work, false).unwrap();
    assert_eq!(zoom.badge, Some(110));
    let restored = zoom.next(source, larger, p, Some(-120), work, false).unwrap();
    assert_eq!(zoom.badge, Some(100));
    assert!(zoom.next(source, restored, p, Some(60), work, false).is_none());
    assert_eq!(zoom.badge, Some(100));
    let mut reset = Zoom::default();
    reset.configure(source, view, 25);
    let larger = reset.next(source, view, p, Some(120), work, false).unwrap();
    assert_eq!(reset.badge, Some(125));
    let restored = reset.next(source, larger, p, None, work, false).unwrap();
    assert_eq!((restored.w, restored.h), (source.w, source.h));
    assert_eq!(reset.badge, Some(100));
    zoom.configure(source, source, 10);
    assert_eq!(zoom.badge, None);
    zoom.next(source, view, p, Some(120), work, false);
    zoom.fit_image(source, work);
    assert_eq!(zoom.badge, None);
}

#[test]
fn zoom_badge_paints_centered_rounded_overlay() {
    let area = Area {
        x: 0,
        y: 0,
        w: 320,
        h: 160,
    };
    let c = Canvas::allocate_dib(area, BitmapSource::Fill(200)).unwrap();
    draw_badge(c.dc, area, 96, 110);
    unsafe {
        assert_eq!(GetPixel(c.dc, 0, 0), 200 * 0x010101);
        assert_eq!(GetPixel(c.dc, area.w - 1, area.h - 1), 200 * 0x010101);
        let mid = area.w / 2;
        let backdrop = GetPixel(c.dc, mid, 11) & 0xff;
        assert!((50..=90).contains(&backdrop), "backdrop {backdrop:#x}");
        let mut text = 0;
        for y in 11..44.min(area.h) {
            for x in (mid - 40).max(0)..(mid + 40).min(area.w) {
                text = text.max(GetPixel(c.dc, x, y) & 0xff);
            }
        }
        assert!(text > 220, "missing badge text: {text:#x}");
    }
    let tiny = Area {
        x: 0,
        y: 0,
        w: 24,
        h: 12,
    };
    let c = Canvas::allocate_dib(tiny, BitmapSource::Fill(200)).unwrap();
    draw_badge(c.dc, tiny, 96, 110);
    for y in 0..tiny.h {
        for x in 0..tiny.w {
            assert_eq!(unsafe { GetPixel(c.dc, x, y) }, 200 * 0x010101);
        }
    }
}

#[test]
fn pin_wheel_uses_configured_step_and_anchor() {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1000,
        bottom: 600,
    };
    let source = Area {
        x: 0,
        y: 0,
        w: 400,
        h: 200,
    };
    let view = Area {
        x: 200,
        y: 100,
        ..source
    };
    let p = Some(POINT { x: 300, y: 200 });
    for step in crate::settings::PIN_ZOOM_STEPS {
        for live in [false, true] {
            let mut zoom = Zoom::default();
            zoom.configure(source, view, step);
            let larger = zoom.next(source, view, p, Some(120), work, live).unwrap();
            // The cursor is 100 px from the top and left, so each percent moves
            // the live pin one pixel on each axis. Static pins stay put.
            let step = step as i32;
            let shift = if live { step } else { 0 };
            assert_eq!((larger.x, larger.y), (view.x - shift, view.y - shift));
            assert_eq!((larger.w, larger.h), (400 + 4 * step, 200 + 2 * step));
            assert_eq!(
                zoom.next(source, larger, p, Some(-120), work, live),
                Some(view)
            );

            // Growing against both edges pushes the pin inward. Only a
            // live pin should return to its original position on shrink.
            let edge = RECT {
                right: 600,
                bottom: 300,
                ..work
            };
            let pushed = zoom.next(source, view, p, Some(120), edge, live).unwrap();
            assert_eq!((pushed.x, pushed.y), (200 - 4 * step, 100 - 2 * step));
            let corner = if live { view } else { pushed };
            let restored = zoom
                .next(source, pushed, p, Some(-120), edge, live)
                .unwrap();
            assert_eq!(
                restored,
                Area {
                    x: corner.x,
                    y: corner.y,
                    ..source
                }
            );
        }
    }
}
