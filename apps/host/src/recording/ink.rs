//! On-demand drawing over the monitor or the exact capture crop. WGC captures
//! the visible ink. Only the input catcher and HUD are excluded from capture.
use super::*;
use std::cell::RefCell;
use windows_sys::{
    Win32::{
        Foundation::{LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CLASS: *const u16 = w!("Highlighter.Native.RecordingInk");
const KEY: u32 = 0x00010203;
const COLORS: [u32; 7] = [
    0xff3b30, 0xff9500, 0xffcc00, 0x34c759, 0x1687ff, 0x111111, 0xffffff,
];
const WEIGHTS: [i32; 3] = [2, 4, 8];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tool {
    #[default]
    Pen,
    Rect,
    Oval,
    Arrow,
}

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub tool: Tool,
    pub color: usize,
    pub weight: usize,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            tool: Tool::Pen,
            color: 0,
            weight: 1,
        }
    }
}
impl Style {
    pub fn rgb(self) -> u32 {
        COLORS[self.color]
    }
    pub fn next_color(&mut self) {
        self.color = (self.color + 1) % COLORS.len();
    }
    pub fn next_weight(&mut self) {
        self.weight = (self.weight + 1) % WEIGHTS.len();
    }
    pub fn weight_label(self) -> &'static str {
        ["2", "4", "8"][self.weight]
    }
}

struct Stroke {
    style: Style,
    points: Vec<POINT>,
}

// WGC can observe the canvas between GDI calls. Compose the damaged area
// off screen, then publish the transparent background and ink in one blit.
struct BackBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl BackBuffer {
    fn new([x, y, right, bottom]: [i32; 4]) -> Option<Self> {
        unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, right - x, bottom - y);
            ReleaseDC(null_mut(), screen);
            let previous = if dc.is_null() || bitmap.is_null() {
                null_mut()
            } else {
                SelectObject(dc, bitmap)
            };
            if previous.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self { dc, bitmap, previous })
        }
    }

    fn paint(&self, target: HDC, r: RECT, marks: &[Stroke]) {
        let (x, y) = (r.left, r.top);
        if r.right <= x || r.bottom <= y {
            return;
        }
        unsafe {
            IntersectClipRect(self.dc, x, y, r.right, r.bottom);
            SetDCBrushColor(self.dc, KEY);
            FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
            for stroke in marks {
                draw(self.dc, stroke);
            }
            SelectClipRgn(self.dc, null_mut());
            BitBlt(target, x, y, r.right - x, r.bottom - y, self.dc, x, y, SRCCOPY);
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct Layer {
    canvas: HWND,
    input: HWND,
    buffer: BackBuffer,
    style: Style,
    drawing: bool,
    marks: Vec<Stroke>,
}

thread_local! { static LAYER: RefCell<Option<Layer>> = const { RefCell::new(None) }; }

fn create(bounds: [i32; 4], input: bool) -> Option<HWND> {
    let [x, y, right, bottom] = bounds;
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | if input { 0 } else { WS_EX_TRANSPARENT };
        let window = CreateWindowExW(
            style,
            CLASS,
            w!(""),
            WS_POPUP,
            x,
            y,
            right - x,
            bottom - y,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        if window.is_null() {
            return None;
        }
        // A zero-alpha layered window cannot take mouse input. Keep input
        // separate so pointer mode can pass through even painted pixels.
        let ok = if input {
            SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA) != 0
                && SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) != 0
        } else {
            SetLayeredWindowAttributes(window, KEY, 255, LWA_COLORKEY) != 0
        };
        if !ok {
            DestroyWindow(window);
            return None;
        }
        Some(window)
    }
}

pub(super) fn enable(bounds: [i32; 4], bar: HWND, style: Style) -> bool {
    if LAYER.with_borrow(|l| l.is_none()) {
        let Some(buffer) = BackBuffer::new(bounds) else {
            return false;
        };
        let Some(canvas) = create(bounds, false) else {
            return false;
        };
        let Some(input) = create(bounds, true) else {
            unsafe {
                DestroyWindow(canvas);
            }
            return false;
        };
        LAYER.replace(Some(Layer {
            canvas,
            input,
            buffer,
            style,
            drawing: false,
            marks: Vec::new(),
        }));
    }
    let Some((canvas, input)) = LAYER.with_borrow_mut(|slot| {
        slot.as_mut().map(|l| {
            l.style = style;
            (l.canvas, l.input)
        })
    }) else {
        return false;
    };
    // No RefCell borrow across window calls: show and capture dispatch messages.
    unsafe {
        // Changing tools, color or weight only affects the next stroke.
        if IsWindowVisible(input) != 0 {
            return true;
        }
        let flags = SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        if SetWindowPos(canvas, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0
            || SetWindowPos(input, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0
            || SetWindowPos(bar, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0
        {
            close();
            return false;
        }
        InvalidateRect(canvas, null_mut(), 0);
        UpdateWindow(canvas);
    }
    true
}

pub(super) fn pointer() {
    let info = LAYER.with_borrow_mut(|slot| {
        slot.as_mut().map(|l| {
            l.drawing = false;
            (l.input, l.marks.is_empty())
        })
    });
    if let Some((input, empty)) = info {
        unsafe {
            if GetCapture() == input {
                ReleaseCapture();
            }
            ShowWindow(input, SW_HIDE);
        }
        if empty {
            close();
        }
    }
}

pub(super) fn undo(clear: bool) {
    let canvas = LAYER.with_borrow_mut(|slot| {
        slot.as_mut().map(|l| {
            if clear {
                l.marks.clear();
            } else {
                l.marks.pop();
            }
            l.drawing = false;
            l.canvas
        })
    });
    if let Some(canvas) = canvas {
        unsafe {
            InvalidateRect(canvas, null_mut(), 0);
        }
    }
}

pub(super) fn close() {
    if let Some(l) = LAYER.take() {
        unsafe {
            if GetCapture() == l.input {
                ReleaseCapture();
            }
            DestroyWindow(l.input);
            DestroyWindow(l.canvas);
        }
    }
}

fn draw(dc: HDC, stroke: &Stroke) {
    let Some(&a) = stroke.points.first() else {
        return;
    };
    let b = *stroke.points.last().unwrap_or(&a);
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let (right, bottom) = (a.x.max(b.x), a.y.max(b.y));
    let color = stroke.style.rgb().swap_bytes() >> 8;
    let weight = WEIGHTS[stroke.style.weight];
    unsafe {
        let pen = CreatePen(PS_SOLID, weight, color);
        if pen.is_null() {
            return;
        }
        let old = SelectObject(dc, pen);
        let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        match stroke.style.tool {
            Tool::Pen if stroke.points.len() == 1 => {
                MoveToEx(dc, a.x, a.y, null_mut());
                LineTo(dc, a.x + 1, a.y);
            }
            Tool::Pen => {
                Polyline(dc, stroke.points.as_ptr(), stroke.points.len() as i32);
            }
            Tool::Rect => {
                Rectangle(dc, x, y, right, bottom);
            }
            Tool::Oval => {
                Ellipse(dc, x, y, right, bottom);
            }
            Tool::Arrow => {
                MoveToEx(dc, a.x, a.y, null_mut());
                LineTo(dc, b.x, b.y);
                let angle = ((b.y - a.y) as f64).atan2((b.x - a.x) as f64);
                let length = f64::from(12 + weight * 2);
                for delta in [-0.48, 0.48] {
                    MoveToEx(dc, b.x, b.y, null_mut());
                    LineTo(
                        dc,
                        b.x - ((angle + delta).cos() * length) as i32,
                        b.y - ((angle + delta).sin() * length) as i32,
                    );
                }
            }
        }
        SelectObject(dc, brush);
        SelectObject(dc, old);
        DeleteObject(pen);
    }
}

fn mark(hwnd: HWND, msg: u32, p: POINT) {
    let damage = LAYER.with_borrow_mut(|slot| {
        let l = slot.as_mut().filter(|l| l.input == hwnd)?;
        let mut first = p;
        let mut previous = p;
        if msg == WM_LBUTTONDOWN {
            if l.marks.len() >= 500
                || l.marks.iter().map(|s| s.points.len()).sum::<usize>() >= 100_000
            {
                return None;
            }
            l.drawing = true;
            l.marks.push(Stroke {
                style: l.style,
                points: vec![p],
            });
        } else if l.drawing {
            if msg == WM_LBUTTONUP {
                l.drawing = false;
            }
            let stroke = l.marks.last_mut()?;
            previous = *stroke.points.last()?;
            if stroke.points.len() >= 10_000 || (previous.x == p.x && previous.y == p.y) {
                return None;
            }
            // For shapes, cover both the old and new outlines. A pen only
            // extends its last segment, including the join at its previous tip.
            if stroke.style.tool != Tool::Pen {
                first = stroke.points[0];
                stroke.points.truncate(1);
            }
            stroke.points.push(p);
        } else {
            return None;
        }
        let style = l.marks.last()?.style;
        let weight = WEIGHTS[style.weight];
        let pad = weight + 2 + if style.tool == Tool::Arrow { 12 + weight * 2 } else { 0 };
        let r = RECT {
            left: p.x.min(previous.x).min(first.x) - pad,
            top: p.y.min(previous.y).min(first.y) - pad,
            right: p.x.max(previous.x).max(first.x) + pad + 1,
            bottom: p.y.max(previous.y).max(first.y) + pad + 1,
        };
        Some((l.canvas, r))
    });
    unsafe {
        if msg == WM_LBUTTONDOWN && damage.is_some() {
            SetCapture(hwnd);
        }
        if msg == WM_LBUTTONUP && GetCapture() == hwnd {
            ReleaseCapture();
        }
        if let Some((canvas, r)) = damage {
            InvalidateRect(canvas, &r, 0);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as _,
            WM_CLOSE | WM_RBUTTONDOWN => {
                controls::end_ink();
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_CAPTURECHANGED => {
                LAYER.with_borrow_mut(|s| {
                    if let Some(l) = s {
                        l.drawing = false;
                    }
                });
                return 0;
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                mark(
                    hwnd,
                    msg,
                    POINT {
                        x: lp as i16 as i32,
                        y: (lp >> 16) as i16 as i32,
                    },
                );
                return 0;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                LAYER.with_borrow(|s| {
                    let Some(l) = s else { return };
                    if hwnd == l.canvas {
                        l.buffer.paint(dc, ps.rcPaint, &l.marks);
                    } else {
                        FillRect(dc, &ps.rcPaint, GetStockObject(BLACK_BRUSH));
                    }
                });
                EndPaint(hwnd, &ps);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
