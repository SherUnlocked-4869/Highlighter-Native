//! One click-through outline per scrolling capture. Coordinates, including
//! pointer deltas, stay in physical desktop pixels throughout an adjustment.
use super::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

const MINIMUM: i32 = 80;
const PASS: u32 = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;

#[derive(Clone, Copy)]
struct Drag {
    origin: Pt,
    start: Area,
    handle: Pt,
}

#[derive(Clone, Copy)]
struct Outline {
    controller: HWND,
    display: RECT,
    selection: Area,
    dpi: i32,
    editing: bool,
    running: bool,
    horizontal: bool,
    locked: bool,
    drag: Option<Drag>,
}

thread_local! {
    static OUTLINES: RefCell<HashMap<HWND, Outline>> = RefCell::new(HashMap::new());
}

fn get(hwnd: HWND) -> Option<Outline> {
    OUTLINES.with_borrow(|all| all.get(&hwnd).copied())
}

fn store(hwnd: HWND, state: Outline) {
    OUTLINES.with_borrow_mut(|all| all.insert(hwnd, state));
}

pub(super) fn area(hwnd: HWND) -> Option<Area> {
    get(hwnd).map(|o| o.selection)
}

fn cursor() -> Option<Pt> {
    let mut p = POINT::default();
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

impl Outline {
    fn px(&self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    fn handle_center(&self, (dx, dy): Pt) -> Pt {
        let a = self.selection;
        let mid = |v: i32, len: i32, direction| match direction {
            -1 => v - self.px(1),
            1 => v + len + self.px(1),
            _ => v + len / 2,
        };
        (mid(a.x, a.w, dx), mid(a.y, a.h, dy))
    }

    fn hit(&self, p: Pt) -> Pt {
        if !self.locked {
            for handle in HANDLE_DIRECTIONS {
                let (x, y) = self.handle_center(handle);
                if (x - p.0).abs() <= self.px(5) && (y - p.1).abs() <= self.px(5) {
                    return handle;
                }
            }
        }
        (0, 0)
    }

    fn dragged(&self, drag: Drag, (x, y): Pt) -> Area {
        let a = drag.start;
        let screen = self.display;
        let (dx, dy) = (x - drag.origin.0, y - drag.origin.1);
        if drag.handle == (0, 0) {
            let x = a.x
                + if self.locked && !self.horizontal {
                    0
                } else {
                    dx
                };
            let y = a.y
                + if self.locked && self.horizontal {
                    0
                } else {
                    dy
                };
            return Area {
                x: x.clamp(screen.left, screen.right - a.w),
                y: y.clamp(screen.top, screen.bottom - a.h),
                ..a
            };
        }
        let edge =
            |lo: i32, hi: i32, direction: i32, delta: i32, min: i32, max: i32| match direction {
                -1 => ((lo + delta).clamp(min, hi - MINIMUM), hi),
                1 => (lo, (hi + delta).clamp(lo + MINIMUM, max)),
                _ => (lo, hi),
            };
        let (x, right) = edge(a.x, a.x + a.w, drag.handle.0, dx, screen.left, screen.right);
        let (y, bottom) = edge(a.y, a.y + a.h, drag.handle.1, dy, screen.top, screen.bottom);
        Area {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    fn label(&self) -> &'static str {
        tr(match (self.editing, self.locked) {
            (false, _) => "长截图",
            (true, true) => "沿拼接方向移动",
            (true, false) => "调整长截图选区",
        })
    }

    fn bounds(&self) -> Area {
        let a = self.selection;
        let s = self.display;
        let x = (a.x - self.px(7)).max(s.left);
        let y = (a.y - self.px(25)).max(s.top);
        let right = (a.x + a.w + self.px(7))
            .max(a.x + self.title_width())
            .min(s.right);
        let bottom = (a.y + a.h + self.px(7)).min(s.bottom);
        Area {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    fn title_width(&self) -> i32 {
        self.px(self.label().chars().count() as i32 * pick(12, 8, 12) + 16)
    }

    fn update(&self, hwnd: HWND, old: Option<Self>) -> bool {
        let b = self.bounds();
        // Moving does not need a new DIB unless the display clips an edge.
        if let Some(old) = old {
            let before = old.bounds();
            if (before.w, before.h, old.selection.w, old.selection.h)
                == (b.w, b.h, self.selection.w, self.selection.h)
                && before.x - old.selection.x == b.x - self.selection.x
                && before.y - old.selection.y == b.y - self.selection.y
            {
                return unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        b.x,
                        b.y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    ) != 0
                };
            }
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: b.w,
                biHeight: -b.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return false;
            }
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let previous = if bmp.is_null() {
                null_mut()
            } else {
                SelectObject(dc, bmp)
            };
            let mut drawn = false;
            if !previous.is_null() && !bits.is_null() {
                let len = b.w as usize * b.h as usize;
                self.paint(dc, b, bits.cast::<u32>(), len);
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                drawn = UpdateLayeredWindow(
                    hwnd,
                    null_mut(),
                    &POINT { x: b.x, y: b.y },
                    &SIZE { cx: b.w, cy: b.h },
                    dc,
                    &POINT::default(),
                    0,
                    &blend,
                    ULW_ALPHA,
                ) != 0;
            }
            if !previous.is_null() {
                SelectObject(dc, previous);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(dc);
            drawn
        }
    }

    unsafe fn paint(&self, dc: HDC, b: Area, bits: *mut u32, len: usize) {
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits, len) };
        let a = self.selection;
        let px = |v| self.px(v);
        let color = if self.running { 0xff178654 } else { 0xff1674cf };
        pixels.fill(0);
        let mut fill = |left: i32, top: i32, right: i32, bottom: i32, ink| {
            let x = (left - b.x).clamp(0, b.w) as usize;
            let end = (right - b.x).clamp(0, b.w) as usize;
            for y in (top - b.y).max(0)..(bottom - b.y).min(b.h) {
                let row = y as usize * b.w as usize;
                pixels[row + x..row + end].fill(ink);
            }
        };
        let (r, d) = (a.x + a.w, a.y + a.h);
        // Alpha zero passes through a layered window even with HTCLIENT.
        // One alpha unit makes the whole selection draggable while editing.
        if self.editing {
            fill(a.x, a.y, r, d, 0x01000000);
        }
        for (pad, inner, ink) in [(px(3), px(2), 0x73000000), (px(2), 0, color)] {
            fill(a.x - pad, a.y - pad, r + pad, a.y - inner, ink);
            fill(a.x - pad, d + inner, r + pad, d + pad, ink);
            fill(a.x - pad, a.y - inner, a.x - inner, d + inner, ink);
            fill(r + inner, a.y - inner, r + pad, d + inner, ink);
        }
        if self.editing && !self.locked {
            for handle in HANDLE_DIRECTIONS {
                let (x, y) = self.handle_center(handle);
                for (radius, ink) in [(px(5), color), (px(4), 0xffffffff)] {
                    fill(x - radius, y - radius, x + radius, y + radius, ink);
                }
            }
        }
        let left = a.x - px(2);
        let top = a.y - px(25);
        let mut title = RECT {
            left: left - b.x,
            top: top - b.y,
            right: left + self.title_width() - b.x,
            bottom: top + px(22) - b.y,
        };
        if title.bottom <= 0 {
            return;
        }
        fill(left, top, b.x + title.right, b.y + title.bottom, color);
        unsafe {
            let font = CreateFontW(
                -px(12),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                0,
                w!("Microsoft YaHei UI"),
            );
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            DrawTextW(
                dc,
                wide(self.label()).as_ptr(),
                -1,
                &mut title,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteObject(font);
            GdiFlush();
        }
        // GDI text clears alpha on the glyphs. Borrow the pixels again
        // after the memory DC has finished writing to the DIB.
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits, len) };
        for y in title.top.max(0)..title.bottom.min(b.h) {
            let row = y as usize * b.w as usize;
            for pixel in
                &mut pixels[row + title.left.max(0) as usize..row + title.right.min(b.w) as usize]
            {
                *pixel |= 0xff000000;
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let Some(mut state) = get(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_NCHITTEST if !state.editing => return HTTRANSPARENT as LRESULT,
            WM_ACTIVATE if state.editing && wp as u16 != WA_INACTIVE as u16 => {
                SetWindowPos(
                    state.controller,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_SETCURSOR if state.editing => {
                let handle = state
                    .drag
                    .map(|d| d.handle)
                    .or_else(|| cursor().map(|p| state.hit(p)))
                    .unwrap_or_default();
                let id = match handle {
                    (0, 0) => IDC_SIZEALL,
                    (0, _) => IDC_SIZENS,
                    (_, 0) => IDC_SIZEWE,
                    (x, y) if x == y => IDC_SIZENWSE,
                    _ => IDC_SIZENESW,
                };
                SetCursor(LoadCursorW(null_mut(), id));
                return 1;
            }
            WM_LBUTTONDOWN if state.editing => {
                if let Some(origin) = cursor() {
                    SetCapture(hwnd);
                    if GetCapture() == hwnd {
                        state.drag = Some(Drag {
                            origin,
                            start: state.selection,
                            handle: state.hit(origin),
                        });
                        store(hwnd, state);
                    }
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if state.drag.is_some() => {
                if let (Some(drag), Some(point)) = (state.drag, cursor()) {
                    let next = Outline {
                        selection: state.dragged(drag, point),
                        ..state
                    };
                    if next.selection != state.selection && next.update(hwnd, Some(state)) {
                        store(hwnd, next);
                    }
                }
                if msg == WM_LBUTTONUP && GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                state.drag = None;
                store(hwnd, state);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            WM_KEYDOWN
                if state.editing
                    && lp & (1 << 30) == 0
                    && matches!(wp as u16, VK_ESCAPE | VK_RETURN) =>
            {
                PostMessageW(state.controller, ADJUST_DONE, 0, 0);
            }
            WM_CLOSE => {
                PostMessageW(state.controller, WM_CLOSE, 0, 0);
            }
            WM_NCDESTROY => {
                OUTLINES.with_borrow_mut(|all| all.remove(&hwnd));
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

pub(super) fn create(controller: HWND, selection: Area) -> Option<HWND> {
    if selection.w < MINIMUM || selection.h < MINIMUM || !placement::on_display(selection) {
        return None;
    }
    let display = placement::monitor(Some(POINT {
        x: selection.x,
        y: selection.y,
    }))?;
    unsafe {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null_mut()),
            lpszClassName: w!("Highlighter.Native.LongCaptureOverlay"),
            lpfnWndProc: Some(procedure),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | PASS,
            class.lpszClassName,
            wide(tr("长截图选区")).as_ptr(),
            WS_POPUP,
            selection.x,
            selection.y,
            selection.w,
            selection.h,
            null_mut(),
            null_mut(),
            class.hInstance,
            null_mut(),
        );
        if hwnd.is_null() {
            return None;
        }
        let state = Outline {
            controller,
            display,
            selection,
            dpi: (GetDpiForWindow(hwnd) as i32).max(96),
            editing: false,
            running: false,
            horizontal: false,
            locked: false,
            drag: None,
        };
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 || !state.update(hwnd, None)
        {
            DestroyWindow(hwnd);
            return None;
        }
        store(hwnd, state);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Some(hwnd)
    }
}

pub(super) fn refresh_language(hwnd: HWND) {
    if let Some(state) = get(hwnd) {
        // Layered windows need a fresh bitmap when the label changes.
        state.update(hwnd, None);
    }
}

pub(super) fn configure(
    hwnd: HWND,
    editing: bool,
    running: bool,
    horizontal: bool,
    has_content: bool,
) {
    let Some(mut state) = get(hwnd) else {
        return;
    };
    let changed = state.editing != editing;
    let locked = editing && has_content;
    if !changed && (state.running, state.horizontal, state.locked) == (running, horizontal, locked)
    {
        return;
    }
    state = Outline {
        editing,
        running,
        horizontal,
        locked,
        drag: None,
        ..state
    };
    store(hwnd, state);
    unsafe {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            (if editing { style & !PASS } else { style | PASS }) as i32,
        );
        if !state.update(hwnd, None) {
            PostMessageW(state.controller, WM_CLOSE, 0, 0);
            return;
        }
        if changed {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            SetForegroundWindow(if editing { hwnd } else { state.controller });
        }
        SetWindowPos(
            state.controller,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}

#[test]
fn scrolling_grips_track_dpi_and_lock_without_a_window() {
    for dpi in [96, 120, 192] {
        let mut outline = Outline {
            controller: std::ptr::null_mut(),
            display: RECT { left: -800, top: 0, right: 0, bottom: 600 },
            selection: Area { x: -300, y: 50, w: 150, h: 200 },
            dpi,
            editing: true,
            running: false,
            horizontal: false,
            locked: false,
            drag: None,
        };
        for direction in HANDLE_DIRECTIONS {
            let center = outline.handle_center(direction);
            assert_eq!(outline.hit(center), direction);
            let edge = center.0 + outline.px(5);
            assert_eq!(outline.hit((edge, center.1)), direction);
            assert_eq!(outline.hit((edge + 1, center.1)), (0, 0));
        }
        outline.locked = true;
        assert_eq!(outline.hit(outline.handle_center((-1, -1))), (0, 0));
    }
}
