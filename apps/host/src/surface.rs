// Stage A: keep desktop pixels in a single thread-owned DIB. No files or clipboard writes on launch.
use platform_win::{secondary, wide};
use std::{cell::RefCell, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
type Pt = (i32, i32);
fn area(a: Pt, b: Pt, bounds: Area) -> Area {
    let x = a.0.min(b.0).clamp(0, bounds.w);
    let y = a.1.min(b.1).clamp(0, bounds.h);
    Area {
        x,
        y,
        w: a.0.max(b.0).clamp(x, bounds.w) - x,
        h: a.1.max(b.1).clamp(y, bounds.h) - y,
    }
}

struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    screen: Area,
    selection: Area,
    anchor: Option<Pt>,
    pen: Option<Pt>,
    editing: bool,
    pinned: bool,
    pass: bool,
    caption: Vec<u16>,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
thread_local! {static CANVAS:RefCell<Option<Canvas>>=const{RefCell::new(None)};}

impl Canvas {
    fn capture(screen: Area) -> Option<Self> {
        let Area { x, y, w, h } = screen;
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 33_554_432 {
            return None;
        }
        unsafe {
            let desktop = GetDC(null_mut());
            if desktop.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(desktop);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(desktop, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let ok =
                !old.is_null() && BitBlt(dc, 0, 0, w, h, desktop, x, y, SRCCOPY | CAPTUREBLT) != 0;
            ReleaseDC(null_mut(), desktop);
            let result = Self {
                dc,
                bmp,
                old,
                screen,
                selection: Area::default(),
                anchor: None,
                pen: None,
                editing: false,
                pinned: false,
                pass: false,
                caption: vec![],
            };
            if !ok {
                return None;
            }
            GdiFlush();
            for pixel in std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize) {
                *pixel |= 0xff000000;
            }
            Some(result)
        }
    }
    fn draw(&self, dc: HDC, crop: bool) {
        let a = self.selection;
        let src = if crop {
            a
        } else {
            Area {
                x: 0,
                y: 0,
                ..self.screen
            }
        };
        unsafe {
            BitBlt(dc, 0, 0, src.w, src.h, self.dc, src.x, src.y, SRCCOPY);
            let saved = SaveDC(dc);
            if !crop {
                let label = wide(
                    "拖动框选  ·  画笔拖动  ·  直接输入文字  ·  回车贴图  ·  Ctrl+C 复制  ·  Esc 退出",
                );
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                TextOutW(dc, 18, 18, label.as_ptr(), label.len() as i32 - 1);
                SelectObject(dc, GetStockObject(DC_PEN));
                SetDCPenColor(dc, 0x00ad64);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                Rectangle(dc, a.x, a.y, a.x + a.w, a.y + a.h);
            }
            if !self.caption.is_empty() {
                let x = a.x - src.x;
                let y = a.y - src.y;
                IntersectClipRect(dc, x, y, x + a.w, y + a.h);
                SetBkColor(dc, 0x1644cd);
                SetTextColor(dc, 0xffffff);
                TextOutW(
                    dc,
                    x + 6,
                    y + 6,
                    self.caption.as_ptr(),
                    self.caption.len() as _,
                );
            }
            RestoreDC(dc, saved);
        }
    }
    fn copy(&self, hwnd: HWND) {
        unsafe {
            let a = self.selection;
            let dc = CreateCompatibleDC(self.dc);
            let bmp = CreateCompatibleBitmap(self.dc, a.w, a.h);
            let old = SelectObject(dc, bmp);
            if !old.is_null() {
                self.draw(dc, true);
                SelectObject(dc, old);
            }
            DeleteDC(dc);
            if !old.is_null() && OpenClipboard(hwnd) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(2, bmp).is_null();
                CloseClipboard();
                if ok {
                    return;
                }
            }
            DeleteObject(bmp);
        }
    }
    fn stroke(&mut self, to: Pt) {
        if let Some(from) = self.pen.replace(to) {
            unsafe {
                let a = self.selection;
                let saved = SaveDC(self.dc);
                IntersectClipRect(self.dc, a.x, a.y, a.x + a.w, a.y + a.h);
                let pen = CreatePen(PS_SOLID, 4, 0x1644cd);
                SelectObject(self.dc, pen);
                MoveToEx(self.dc, from.0, from.1, null_mut());
                LineTo(self.dc, to.0, to.1);
                RestoreDC(self.dc, saved);
                DeleteObject(pen);
            }
        }
    }
}
const CLASS: *const u16 = w!("Highlighter.Native.A.Surface");
fn update(f: impl FnOnce(&mut Canvas)) {
    CANVAS.with_borrow_mut(|v| {
        if let Some(c) = v.as_mut() {
            f(c)
        }
    })
}
unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let p = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                update(|c| c.draw(dc, c.pinned));
                EndPaint(hwnd, &ps);
            }
            WM_LBUTTONDOWN => {
                let mut drag = false;
                update(|c| {
                    if c.pinned {
                        drag = true
                    } else if c.editing {
                        c.pen = Some(p)
                    } else {
                        c.anchor = Some(p)
                    }
                });
                if drag {
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                } else if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0 {
                    SetCapture(hwnd);
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let mut redraw = false;
                update(|c| {
                    if let Some(start) = c.anchor {
                        c.selection = area(start, p, c.screen);
                        redraw = true;
                        if msg == WM_LBUTTONUP {
                            c.anchor = None;
                            c.editing = c.selection.w >= 8 && c.selection.h >= 8
                        }
                    } else if c.pen.is_some() {
                        c.stroke(p);
                        redraw = true;
                        if msg == WM_LBUTTONUP {
                            c.pen = None
                        }
                    }
                });
                if msg == WM_LBUTTONUP {
                    ReleaseCapture();
                }
                if redraw {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_CAPTURECHANGED => update(|c| {
                c.anchor = None;
                c.pen = None
            }),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
            }
            WM_KEYDOWN if wp == VK_RETURN as usize => {
                let mut target = None;
                update(|c| {
                    if c.editing && !c.pinned {
                        c.pinned = true;
                        let a = c.selection;
                        target = Some((c.screen.x + a.x, c.screen.y + a.y, a.w, a.h))
                    }
                });
                if let Some((x, y, w, h)) = target {
                    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_CHAR
                if wp == 3
                    && GetKeyState(VK_CONTROL.into()) < 0
                    && GetForegroundWindow() == hwnd =>
            {
                update(|c| {
                    if c.editing {
                        c.copy(hwnd)
                    }
                })
            }
            WM_CHAR => {
                update(|c| {
                    if c.editing && !c.pinned {
                        if wp == 8 {
                            if c.caption
                                .pop()
                                .is_some_and(|u| (0xdc00..=0xdfff).contains(&u))
                            {
                                c.caption.pop();
                            }
                        } else if wp >= 32 && c.caption.len() < 256 {
                            c.caption.push(wp as u16)
                        }
                    }
                });
                InvalidateRect(hwnd, null_mut(), 0);
            }
            WM_RBUTTONUP | WM_HOTKEY => {
                let mut style = None;
                update(|c| {
                    if c.pinned {
                        if c.pass {
                            UnregisterHotKey(hwnd, 3);
                            c.pass = false
                        } else if RegisterHotKey(
                            hwnd,
                            3,
                            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                            VK_F10.into(),
                        ) != 0
                        {
                            c.pass = true
                        }
                        style = Some(c.pass);
                    }
                });
                if let Some(pass) = style {
                    let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                    let mask = WS_EX_TRANSPARENT | WS_EX_LAYERED;
                    SetWindowLongW(
                        hwnd,
                        GWL_EXSTYLE,
                        if pass { flags | mask } else { flags & !mask } as _,
                    );
                    if pass {
                        SetLayeredWindowAttributes(hwnd, 0, 205, LWA_ALPHA);
                    }
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_DISPLAYCHANGE => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            WM_DESTROY => {
                UnregisterHotKey(hwnd, 3);
                CANVAS.set(None);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
pub fn open(owner: HWND, quiet: bool) {
    if CANVAS.with_borrow(Option::is_some) {
        return;
    }
    let Some(s) = secondary() else { return };
    let a = Area {
        x: s.left,
        y: s.top,
        w: s.right - s.left,
        h: s.bottom - s.top,
    };
    let Some(c) = Canvas::capture(a) else { return };
    CANVAS.set(Some(c));
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpfnWndProc: Some(callback),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if quiet { WS_EX_NOACTIVATE } else { 0 },
            CLASS,
            CLASS,
            WS_POPUP,
            a.x,
            a.y,
            a.w,
            a.h,
            owner,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            CANVAS.set(None);
            return;
        }
        ShowWindow(hwnd, if quiet { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(hwnd);
    }
}
pub fn smoke(index: usize) {
    use windows_sys::Win32::System::Threading::*;
    let start = std::time::Instant::now();
    open(null_mut(), true);
    unsafe {
        let h = FindWindowW(CLASS, null_mut());
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            std::process::exit(6)
        }
        let elapsed = start.elapsed();
        for (msg, w, l) in [
            (WM_LBUTTONDOWN, 0, 0x00640064),
            (WM_LBUTTONUP, 0, 0x015e0258),
            (WM_LBUTTONDOWN, 0, 0x00c800c8),
            (WM_LBUTTONUP, 0, 0x00c801f4),
            (WM_CHAR, '中' as usize, 0),
            (WM_KEYDOWN, VK_RETURN as _, 0),
        ] {
            SendMessageW(h, msg, w, l);
        }
        UpdateWindow(h);
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let mut ok = false;
        update(|c| {
            ok = c.pinned
                && r.left == c.screen.x + 100
                && r.top == c.screen.y + 100
                && r.right - r.left == 500
                && r.bottom - r.top == 250
                && c.caption == ['中' as u16]
                && GetPixel(c.dc, 300, 200) == 0x1644cd;
        });
        DestroyWindow(h);
        if !ok || CANVAS.with_borrow(Option::is_some) {
            std::process::exit(7)
        }
        println!(
            "{index},{},{},{}",
            elapsed.as_micros(),
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS)
        );
    }
}

#[test]
fn reverse_drag() {
    let bounds = Area {
        x: -1200,
        y: -50,
        w: 1200,
        h: 800,
    };
    assert_eq!(
        area((800, 850), (-10, 50), bounds),
        Area {
            x: 0,
            y: 50,
            w: 800,
            h: 750
        }
    );
}
