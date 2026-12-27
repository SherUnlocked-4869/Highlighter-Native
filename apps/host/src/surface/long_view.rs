//! Scroll a long pin without altering its original DIB or selection. Coordinates
//! in image are relative to the client and shared with the recognition overlay.
use super::*;
use platform_win::appearance::{Tones, colorref};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
mod marker;

#[derive(Clone, Copy)]
struct Drag {
    horizontal: bool,
    origin: i32,
    offset: i32,
}
#[derive(Clone, Copy)]
pub(super) struct View {
    image: Area,
    horizontal: bool,
    original: bool,
    drag: Option<Drag>,
    remainder: [i32; 2],
    dpi: i32,
    sizing: bool,
    top_down: bool,
    marker: Option<marker::Mark>,
}
impl Canvas {
    pub(super) fn pin_view(&self) -> Area {
        self.editor.pin.long.as_ref().map_or(
            Area {
                x: 0,
                y: 0,
                ..self.screen
            },
            |view| view.image,
        )
    }
}
pub(super) fn active(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.pin.long.is_some()))
}

fn ratio(value: i32, numerator: i32, denominator: i32) -> i32 {
    ((i64::from(value) * i64::from(numerator) + i64::from(denominator / 2))
        / i64::from(denominator.max(1))) as i32
}
fn axis(horizontal: bool, p: Pt) -> i32 {
    if horizontal { p.0 } else { p.1 }
}
fn length(horizontal: bool, a: Area) -> i32 {
    axis(horizontal, (a.w, a.h))
}
fn offset(horizontal: bool, a: Area) -> i32 {
    -axis(horizontal, (a.x, a.y))
}

impl View {
    // The same viewport can present an ordinary bottom-up pin in the reader.
    // Never change the bitmap orientation used by save/copy.
    pub(super) fn reader(image: Area, window: Area, existing: Option<&Self>, dpi: i32) -> Self {
        Self {
            image,
            horizontal: match (image.w > window.w, image.h > window.h) {
                (true, false) => true,
                (false, true) => false,
                _ => existing.map_or(image.w > image.h, |v| v.horizontal),
            },
            original: false,
            drag: None,
            remainder: [0, 0],
            dpi,
            sizing: false,
            top_down: existing.is_some_and(|v| v.top_down),
            marker: None,
        }
    }
    pub(super) fn reveal(&mut self, window: Area, source: Area, target: Area) {
        self.marker = None;
        for horizontal in [false, true] {
            let full = length(horizontal, source).max(1);
            let scaled = length(horizontal, self.image);
            let start = ratio(axis(horizontal, (target.x, target.y)), scaled, full);
            let extent = ratio(length(horizontal, target), scaled, full);
            let page = length(horizontal, window);
            let pos = start - offset(horizontal, self.image);
            if pos < 0 || pos + extent > page {
                let pad = ((page - extent) / 3).clamp(0, page / 4);
                self.scroll_to(window, horizontal, start - pad);
            }
        }
    }

    /// A live window must repaint when this erased a visible seam, even
    /// without a drag. The expiry timer can no longer see the old mark.
    pub(super) fn interrupt(&mut self) -> bool {
        self.drag = None;
        self.remainder = [0, 0];
        self.marker.take().is_some()
    }
    // Preserve the capture's short axis. Never scale the whole document down
    // just so its last row or column would fit on the display.
    fn layout(&mut self, src: Area, anchor: Area, work: RECT, reset: bool) -> Area {
        let width = (work.right - work.left).max(1);
        let height = (work.bottom - work.top).max(1);
        let max_w = ratio(width, 55, 100).max(1);
        let max_h = ratio(height, 55, 100).max(1);
        let cross = length(!self.horizontal, src);
        let shown = if self.original {
            cross
        } else {
            cross.min(if self.horizontal { max_h } else { max_w })
        };
        let previous = self.image;
        self.image = Area {
            x: 0,
            y: 0,
            w: ratio(src.w, shown, cross).max(1),
            h: ratio(src.h, shown, cross).max(1),
        };
        let w = self.image.w.min(if self.original && !self.horizontal {
            width
        } else {
            max_w
        });
        let h = self.image.h.min(if self.original && self.horizontal {
            height
        } else {
            max_h
        });
        let window = Area {
            x: anchor.x.clamp(work.left, work.right - w),
            y: anchor.y.clamp(work.top, work.bottom - h),
            w,
            h,
        };
        if !reset {
            for direction in [false, true] {
                self.scroll_to(
                    window,
                    direction,
                    ratio(
                        offset(direction, previous),
                        length(direction, self.image),
                        length(direction, previous),
                    ),
                );
            }
        }
        self.interrupt();
        window
    }
    fn scroll_to(&mut self, window: Area, horizontal: bool, value: i32) -> bool {
        let upper = (length(horizontal, self.image) - length(horizontal, window)).max(0);
        let position = if horizontal {
            &mut self.image.x
        } else {
            &mut self.image.y
        };
        let next = -value.clamp(0, upper);
        let changed = *position != next;
        *position = next;
        changed
    }
    fn scroll(&mut self, window: Area, horizontal: bool, distance: i32) -> bool {
        self.scroll_to(
            window,
            horizontal,
            offset(horizontal, self.image).saturating_add(distance),
        )
    }
    fn bar(&self, window: Area, horizontal: bool) -> Option<Bar> {
        let total = length(horizontal, self.image);
        let page = length(horizontal, window);
        if total <= page {
            return None;
        }
        let thickness = ratio(8, self.dpi, 96).max(6);
        let other = length(!horizontal, self.image) > length(!horizontal, window);
        let track = page - 4 - if other { thickness } else { 0 };
        if track < 4 {
            return None;
        }
        let size = ratio(track, page, total).clamp((thickness * 3).min(track - 1), track - 1);
        let travel = track - size;
        let limit = total - page;
        Some(Bar {
            horizontal,
            start: 2 + ratio(offset(horizontal, self.image), travel, limit),
            size,
            edge: length(!horizontal, window),
            thickness,
            travel,
            limit,
        })
    }
    fn hit(&self, window: Area, p: Pt) -> Option<Bar> {
        [self.horizontal, !self.horizontal]
            .into_iter()
            .filter_map(|h| self.bar(window, h))
            .find(|bar| (bar.edge - bar.thickness..bar.edge).contains(&axis(!bar.horizontal, p)))
    }
}

struct Bar {
    horizontal: bool,
    start: i32,
    size: i32,
    edge: i32,
    thickness: i32,
    travel: i32,
    limit: i32,
}
impl Bar {
    fn paint(&self, dc: HDC, pressed: bool, t: Tones) {
        let a = self.start;
        let b = self.edge - self.thickness + 1;
        let r = if self.horizontal {
            RECT {
                left: a,
                top: b,
                right: a + self.size,
                bottom: self.edge - 1,
            }
        } else {
            RECT {
                left: b,
                top: a,
                right: self.edge - 1,
                bottom: a + self.size,
            }
        };
        unsafe {
            let old = SaveDC(dc);
            if old == 0 {
                return;
            }
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, colorref(if pressed { t.on_primary } else { t.outline }));
            SetDCBrushColor(dc, colorref(if pressed { t.primary } else { t.raised }));
            RoundRect(
                dc,
                r.left,
                r.top,
                r.right,
                r.bottom,
                self.thickness,
                self.thickness,
            );
            RestoreDC(dc, old);
        }
    }
}

pub(super) fn place(c: &mut Canvas, anchor: Area, work: RECT, horizontal: bool, panel: HWND) {
    let mut view = View {
        image: c.selection,
        horizontal,
        original: false,
        drag: None,
        remainder: [0, 0],
        dpi: unsafe { GetDpiForWindow(panel) }.max(96) as i32,
        sizing: false,
        top_down: true,
        marker: None,
    };
    c.screen = view.layout(c.selection, anchor, work, true);
    c.editor.pin.long = Some(Box::new(view));
}

// The replacement DIB may gain or lose an outer frame. Keep the same source
// pixel under the top left of the viewport whenever that pixel still exists.
pub(super) fn after_edit(old: &Canvas, new: &mut Canvas, before: Area, after: Area) {
    let Some(mut view) = old.editor.pin.long.as_deref().copied() else {
        return;
    };
    let next = |horizontal: bool| {
        let scale = |n| {
            ratio(
                n,
                length(horizontal, view.image),
                length(horizontal, old.selection),
            )
        };
        let extent = scale(length(horizontal, new.selection)).max(1);
        let page = length(horizontal, old.screen).min(extent);
        let position = offset(horizontal, view.image) + scale(axis(horizontal, (after.x, after.y)))
            - scale(axis(horizontal, (before.x, before.y)));
        (extent, page, -position.clamp(0, extent - page))
    };
    let (w, width, x) = next(true);
    let (h, height, y) = next(false);
    view.image = Area { x, y, w, h };
    view.interrupt();
    view.top_down = false;
    new.screen = Area {
        w: width,
        h: height,
        ..old.screen
    };
    new.editor.pin.long = Some(Box::new(view));
    new.editor.toolbar_theme = old.editor.toolbar_theme;
}

pub(super) fn paint(c: &Canvas, dc: HDC) -> bool {
    let Some(view) = c.editor.pin.long.as_ref() else {
        return c.paint_window(dc);
    };
    let image = view.image;
    let window = c.screen;
    let source = c.selection;
    let ok = unsafe {
        if c.premultiplied {
            let x = ratio(-image.x, source.w, image.w);
            let y = ratio(-image.y, source.h, image.h);
            let w = ratio(window.w - image.x, source.w, image.w) - x;
            let h = ratio(window.h - image.y, source.h, image.h) - y;
            let bounds = RECT {
                left: 0,
                top: 0,
                right: window.w,
                bottom: window.h,
            };
            FillRect(dc, &bounds, GetStockObject(WHITE_BRUSH)) != 0
                && AlphaBlend(
                    dc,
                    0,
                    0,
                    window.w,
                    window.h,
                    c.dc,
                    x,
                    y,
                    w,
                    h,
                    BLENDFUNCTION {
                        BlendOp: 0,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: 1,
                    },
                ) != 0
        } else if image.w == source.w && image.h == source.h {
            BitBlt(
                dc, 0, 0, window.w, window.h, c.dc, -image.x, -image.y, SRCCOPY,
            ) != 0
        } else {
            // Map just the visible rows/columns. Window size never depends on
            // the full document's long edge, even at the pin pixel limit.
            let x = ratio(-image.x, source.w, image.w);
            let y = ratio(-image.y, source.h, image.h);
            let w = ratio(window.w - image.x, source.w, image.w) - x;
            let h = ratio(window.h - image.y, source.h, image.h) - y;
            SetStretchBltMode(dc, HALFTONE) != 0
                && SetBrushOrgEx(dc, 0, 0, null_mut()) != 0
                && StretchBlt(dc, 0, 0, window.w, window.h, c.dc, x, y, w, h, SRCCOPY) != 0
        }
    };
    if ok && c.pass.interactive() {
        let tones = c.editor.toolbar_theme.tones;
        marker::paint(view, window, dc, tones);
        for horizontal in [false, true] {
            if let Some(bar) = view.bar(window, horizontal) {
                bar.paint(
                    dc,
                    view.drag.is_some_and(|d| d.horizontal == horizontal),
                    tones,
                );
            }
        }
    }
    ok
}

// Long pins own an opaque, top-down, immutable 32-bit DIB. Copy rows into
// the clipboard allocation directly, avoiding another full-size snapshot.
pub(super) fn pack(c: &Canvas) -> Option<dib::Packed> {
    if !c.editor.pin.long.as_ref().is_some_and(|view| view.top_down) {
        return dib::Packed::render(c);
    }
    let Area { w, h, .. } = c.selection;
    let mut section = DIBSECTION::default();
    let size = size_of::<DIBSECTION>() as i32;
    unsafe {
        if GetObjectW(c.bmp, size, (&raw mut section).cast()) != size
            || GdiFlush() == 0
            || section.dsBm.bmBits.is_null()
            || section.dsBm.bmWidth != w
            || section.dsBm.bmHeight.unsigned_abs() != h as u32
            || section.dsBm.bmBitsPixel != 32
            || section.dsBm.bmWidthBytes != w * 4
        {
            return None;
        }
        let pixels =
            std::slice::from_raw_parts(section.dsBm.bmBits.cast::<u8>(), (w * h * 4) as usize);
        dib::Packed::from_top_down(w as usize, h as usize, pixels)
    }
}

fn current(hwnd: HWND) -> Option<(u64, Area, View)> {
    CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = c.editor.pin.long.as_deref()?;
        (c.pinned
            && c.pass.interactive()
            && !view.sizing
            && !c.editor.busy()
            && !c.editor.composing)
            .then_some((c.editor.pin.id, c.screen, *view))
    })
}

#[test]
fn reader_uses_the_only_scrollable_axis_after_resizing() {
    let window = Area {
        x: 0,
        y: 0,
        w: 620,
        h: 760,
    };
    let wide = View::reader(Area { w: 700, ..window }, window, None, 96);
    assert!(wide.horizontal);
    let mut tall = View::reader(Area { h: 850, ..window }, window, Some(&wide), 96);
    assert!(!tall.horizontal);
    assert_eq!(key(&mut tall, window, VK_END, false), Some(true));
    assert_eq!(tall.image.y, -90);
}

#[test]
fn reader_reveals_text_without_rescrolling_visible_paragraphs() {
    let src = Area {
        x: 0,
        y: 0,
        w: 920,
        h: 3000,
    };
    let window = Area {
        x: -1000,
        y: 48,
        w: 460,
        h: 480,
    };
    let mut view = View::reader(
        Area {
            x: 0,
            y: 0,
            w: 460,
            h: 1500,
        },
        window,
        None,
        144,
    );
    assert!(!view.top_down);
    let last = Area {
        x: 75,
        y: 2850,
        w: 600,
        h: 145,
    };
    view.reveal(window, src, last);
    assert_eq!(view.image.y, -1020);
    view.reveal(window, src, Area { y: 2400, ..last });
    assert_eq!(view.image.y, -1020);
    view.reveal(window, src, Area { y: 0, ..last });
    assert_eq!(view.image.y, 0);
    view.reveal(
        window,
        src,
        Area {
            y: 1200,
            h: 1300,
            ..last
        },
    );
    assert_eq!(view.image.y, -600);
}

pub(super) fn cursor(hwnd: HWND) -> bool {
    let Some((_, window, view)) = current(hwnd) else {
        return false;
    };
    let mut p = POINT::default();
    unsafe {
        if GetCursorPos(&mut p) == 0 || ScreenToClient(hwnd, &mut p) == 0 {
            return false;
        }
        let pointer = if view.drag.is_some() || view.hit(window, (p.x, p.y)).is_some() {
            IDC_ARROW
        } else {
            IDC_HAND
        };
        SetCursor(LoadCursorW(null_mut(), pointer));
    }
    true
}

fn wheel(view: &mut View, window: Area, msg: u32, wp: usize) -> bool {
    let sideways = msg == WM_MOUSEHWHEEL;
    let horizontal = sideways || (view.horizontal ^ (wp & SHIFT_HELD != 0));
    let delta = (wp >> 16) as i16 as i32;
    let mut lines = 3u32;
    unsafe {
        SystemParametersInfoW(
            if sideways {
                SPI_GETWHEELSCROLLCHARS
            } else {
                SPI_GETWHEELSCROLLLINES
            },
            0,
            (&raw mut lines).cast(),
            0,
        );
    }
    let step = if lines == u32::MAX {
        length(horizontal, window) * 7 / 8
    } else {
        ratio(33 * lines.min(100) as i32, view.dpi, 96)
    };
    // Keep fractional wheel motion, including precision touchpad input.
    let value = if sideways { delta } else { -delta };
    let total = i64::from(view.remainder[horizontal as usize]) + i64::from(value) * i64::from(step);
    view.remainder[horizontal as usize] = (total % i64::from(WHEEL_DELTA)) as i32;
    view.scroll(window, horizontal, (total / i64::from(WHEEL_DELTA)) as i32)
}

fn key(view: &mut View, window: Area, key: u16, shift: bool) -> Option<bool> {
    let primary = view.horizontal;
    let start = offset(primary, view.image);
    let page = length(primary, window) * 7 / 8;
    let line = ratio(40, view.dpi, 96);
    let moved = match key {
        VK_HOME => view.scroll_to(window, primary, 0),
        VK_END => view.scroll_to(window, primary, i32::MAX),
        VK_PRIOR => view.scroll(window, primary, -page),
        VK_SPACE if shift => view.scroll(window, primary, -page),
        VK_NEXT | VK_SPACE => view.scroll(window, primary, page),
        VK_LEFT => view.scroll(window, true, -line),
        VK_RIGHT => view.scroll(window, true, line),
        VK_UP => view.scroll(window, false, -line),
        VK_DOWN => view.scroll(window, false, line),
        _ => return None,
    };
    view.marker = if matches!(key, VK_SPACE | VK_PRIOR | VK_NEXT) {
        marker::Mark::page(
            primary,
            length(primary, window),
            start,
            offset(primary, view.image),
        )
    } else {
        None
    };
    Some(moved)
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: usize, p: Pt) -> bool {
    if msg == WM_TIMER && wp == marker::TIMER {
        marker::expire(hwnd);
        return true;
    }
    if !matches!(
        msg,
        WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_KEYDOWN
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_MOUSEMOVE
            | WM_LBUTTONUP
    ) {
        return false;
    }
    let Some((id, window, mut view)) = current(hwnd) else {
        return false;
    };
    let mut release = false;
    let before = view.image;
    let old_marker = view.marker;
    let dragged = view.drag.is_some();
    unsafe {
        match msg {
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                view.marker = None;
                // Ctrl+wheel belongs to the ordinary pin opacity handler.
                if wp & 0xffff & !SHIFT_HELD != 0 || GetKeyState(VK_MENU.into()) < 0 {
                    return false;
                }
                if WindowFromPoint(POINT { x: p.0, y: p.1 }) != hwnd || !GetCapture().is_null() {
                    return true;
                }
                wheel(&mut view, window, msg, wp);
            }
            WM_KEYDOWN => {
                if !pin::focused(hwnd)
                    || GetKeyState(VK_CONTROL.into()) < 0
                    || GetKeyState(VK_MENU.into()) < 0
                    || dragged
                {
                    return false;
                }
                if key(
                    &mut view,
                    window,
                    wp as u16,
                    GetKeyState(VK_SHIFT.into()) < 0,
                )
                .is_none()
                {
                    return false;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let Some(bar) = view.hit(window, p) else {
                    if old_marker.is_some() {
                        marker::clear(hwnd);
                    }
                    return false;
                };
                view.marker = None;
                if !pin::focused(hwnd) || !GetCapture().is_null() {
                    return true;
                }
                let at = axis(bar.horizontal, p);
                if (bar.start..bar.start + bar.size).contains(&at) {
                    SetCapture(hwnd);
                    if GetCapture() != hwnd || pin::interactive_id(hwnd) != Some(id) {
                        return true;
                    }
                    view.drag = Some(Drag {
                        horizontal: bar.horizontal,
                        origin: at,
                        offset: offset(bar.horizontal, view.image),
                    });
                } else {
                    let page = length(bar.horizontal, window) * 7 / 8;
                    let start = offset(bar.horizontal, view.image);
                    view.scroll(
                        window,
                        bar.horizontal,
                        if at < bar.start { -page } else { page },
                    );
                    view.marker = marker::Mark::page(
                        bar.horizontal,
                        length(bar.horizontal, window),
                        start,
                        offset(bar.horizontal, view.image),
                    );
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let Some(drag) = view.drag else {
                    return false;
                };
                if GetCapture() == hwnd
                    && let Some(bar) = view.bar(window, drag.horizontal)
                {
                    let delta = axis(drag.horizontal, p) - drag.origin;
                    let position = drag.offset
                        + delta.signum()
                            * ratio(delta.abs().min(bar.travel), bar.limit, bar.travel);
                    view.scroll_to(window, drag.horizontal, position);
                }
                if msg == WM_LBUTTONUP || GetCapture() != hwnd {
                    release = GetCapture() == hwnd;
                    view.drag = None;
                }
            }
            _ => return false,
        }
        update(hwnd, |c| {
            if c.editor.pin.id == id
                && let Some(v) = c.editor.pin.long.as_mut()
            {
                **v = view;
            }
        });
        if release {
            ReleaseCapture();
        }
        if old_marker != view.marker {
            marker::schedule(hwnd, view.marker);
        }
        if before != view.image || dragged != view.drag.is_some() || old_marker != view.marker {
            InvalidateRect(hwnd, null_mut(), 0);
            if before != view.image {
                ocr::scrolled(hwnd);
            }
        }
    }
    true
}

pub(super) fn reset(hwnd: HWND) {
    if !active(hwnd) {
        zoom::reset(hwnd);
        return;
    }
    if pin::focused(hwnd) && unsafe { GetCapture().is_null() } && current(hwnd).is_some() {
        session::changed(hwnd);
        if ocr::original_size(hwnd) {
            return;
        }
        arrange(hwnd, None, true);
    }
}

pub(super) fn arrange(hwnd: HWND, suggested: Option<RECT>, reset: bool) -> bool {
    if !active(hwnd) {
        return false;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let monitor = match suggested {
            Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST),
            None => MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let resizing = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        let v = c.editor.pin.long.as_deref_mut()?;
        if v.sizing {
            return None;
        }
        let old = (c.editor.pin.id, c.screen, *v);
        let anchor = suggested.map_or(c.screen, |r| Area {
            x: r.left,
            y: r.top,
            ..c.screen
        });
        v.dpi = dpi;
        v.original |= reset;
        v.sizing = true;
        c.screen = v.layout(c.selection, anchor, info.rcWork, reset);
        Some((old, c.screen))
    });
    let Some(((id, old, view), next)) = resizing else {
        return true;
    };
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            next.x,
            next.y,
            next.w,
            next.h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
        ) != 0
    };
    update(hwnd, |c| {
        if c.editor.pin.id == id
            && let Some(v) = c.editor.pin.long.as_deref_mut()
        {
            if !ok {
                c.screen = old;
                *v = view;
            }
            v.sizing = false;
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
    ok
}
