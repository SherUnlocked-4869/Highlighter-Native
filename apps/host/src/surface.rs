// Only the editor keeps a full screen. Each pin owns its cropped DIB on the message thread.
mod dib;
mod edges;
mod placement;
pub use edges::edges;
use platform_win::{secondary, wide};
use std::{cell::RefCell, collections::HashMap, ptr::null_mut};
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
    paints: u64,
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
thread_local! {static CANVASES: RefCell<HashMap<HWND,Canvas>>=RefCell::new(HashMap::new());}

impl Canvas {
    fn allocate(screen: Area, source: Option<HDC>) -> Option<Self> {
        let Area { x, y, w, h } = screen;
        if w <= 0
            || h <= 0
            || i64::from(w) * i64::from(h) > 33_554_432
            || (source.is_none() && !placement::on_secondary(screen))
        {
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
            let ok = !old.is_null()
                && !bits.is_null()
                && BitBlt(
                    dc,
                    0,
                    0,
                    w,
                    h,
                    source.unwrap_or(desktop),
                    x,
                    y,
                    if source.is_some() {
                        SRCCOPY
                    } else {
                        SRCCOPY | CAPTUREBLT
                    },
                ) != 0;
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
                paints: 0,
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
    fn draw(&self, dc: HDC, crop: bool) -> bool {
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
            if BitBlt(dc, 0, 0, src.w, src.h, self.dc, src.x, src.y, SRCCOPY) == 0 {
                return false;
            }
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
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
            let mut ok = true;
            if !self.caption.is_empty() {
                let x = a.x - src.x;
                let y = a.y - src.y;
                IntersectClipRect(dc, x, y, x + a.w, y + a.h);
                SetBkColor(dc, 0x1644cd);
                SetTextColor(dc, 0xffffff);
                dib::select_caption_font(dc);
                ok = TextOutW(
                    dc,
                    x + 6,
                    y + 6,
                    self.caption.as_ptr(),
                    self.caption.len() as _,
                ) != 0;
            }
            RestoreDC(dc, saved);
            ok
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
fn update(hwnd: HWND, f: impl FnOnce(&mut Canvas)) {
    CANVASES.with_borrow_mut(|v| {
        if let Some(c) = v.get_mut(&hwnd) {
            f(c)
        }
    })
}
unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let p = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    unsafe {
        match msg {
            WM_NCHITTEST if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.pass)) => {
                return HTTRANSPARENT as isize;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                update(hwnd, |c| {
                    c.paints += 1;
                    c.draw(dc, c.pinned);
                });
                EndPaint(hwnd, &ps);
            }
            WM_LBUTTONDOWN => {
                let mut drag = false;
                update(hwnd, |c| {
                    if c.pinned {
                        drag = true
                    } else if c.editing {
                        // A click without WM_MOUSEMOVE must still leave the first mark.
                        c.pen = Some(p);
                        c.stroke((p.0 + 1, p.1));
                        c.pen = Some(p);
                        InvalidateRect(hwnd, null_mut(), 0);
                    } else {
                        c.anchor = Some(p)
                    }
                });
                if drag {
                    placement::drag(hwnd, p);
                } else if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0 {
                    SetCapture(hwnd);
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let mut redraw = false;
                update(hwnd, |c| {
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
                if msg == WM_LBUTTONUP && GetCapture() == hwnd {
                    ReleaseCapture();
                }
                if redraw {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_CAPTURECHANGED => update(hwnd, |c| {
                c.anchor = None;
                c.pen = None
            }),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
            }
            WM_KEYDOWN if wp == VK_RETURN as usize => {
                let mut target = None;
                update(hwnd, |c| {
                    if c.editing && !c.pinned {
                        let a = c.selection;
                        let Some(mut pin) = Canvas::allocate(a, Some(c.dc)) else {
                            return;
                        };
                        pin.selection = Area { x: 0, y: 0, ..a };
                        pin.screen = Area {
                            x: c.screen.x + a.x,
                            y: c.screen.y + a.y,
                            ..a
                        };
                        pin.caption = std::mem::take(&mut c.caption);
                        pin.editing = true;
                        pin.pinned = true;
                        target = Some((pin.screen.x, pin.screen.y, a.w, a.h));
                        *c = pin;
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
                    && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0
                    && GetForegroundWindow() == hwnd =>
            {
                let prior = (GetClipboardSequenceNumber(), GetClipboardOwner());
                let packed = CANVASES.with_borrow(|all| {
                    all.get(&hwnd)
                        .filter(|c| c.editing)
                        .and_then(dib::Packed::render)
                });
                // EmptyClipboard can dispatch more messages. Release the canvas borrow first.
                if let Some(dib) = packed {
                    dib.publish(hwnd, prior);
                }
            }
            WM_CHAR => {
                update(hwnd, |c| {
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
                update(hwnd, |c| {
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
            WM_GETDPISCALEDSIZE if lp != 0 => {
                let Some((a, true)) = placement::current(hwnd) else {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                };
                // Native borderless popup. The DIB already defines its pixel size.
                (lp as *mut SIZE).write(SIZE { cx: a.w, cy: a.h });
                return 1;
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                if let Some((a, pinned)) = placement::current(hwnd) {
                    let suggested = if msg == WM_DPICHANGED {
                        (lp as *const RECT).as_ref().copied()
                    } else {
                        None
                    };
                    placement::display_changed(hwnd, a, pinned, suggested);
                }
            }
            WM_WINDOWPOSCHANGING if lp != 0 => {
                let result = DefWindowProcW(hwnd, msg, wp, lp);
                if let Some((a, pinned)) = placement::current(hwnd) {
                    placement::constrain(hwnd, a, pinned, &mut *(lp as *mut WINDOWPOS));
                }
                return result;
            }
            WM_WINDOWPOSCHANGED if lp != 0 => {
                let position = &*(lp as *const WINDOWPOS);
                if position.flags & SWP_NOMOVE == 0 {
                    update(hwnd, |c| {
                        if c.pinned {
                            c.screen.x = position.x;
                            c.screen.y = position.y;
                        }
                    });
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_DESTROY => {
                UnregisterHotKey(hwnd, 3);
                CANVASES.with_borrow_mut(|m| m.remove(&hwnd));
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
pub fn open(owner: HWND, quiet: bool) {
    if CANVASES.with_borrow(|m| m.values().any(|c| !c.pinned)) {
        return;
    }
    let Some(s) = secondary() else { return };
    let a = Area {
        x: s.left,
        y: s.top,
        w: s.right - s.left,
        h: s.bottom - s.top,
    };
    let Some(c) = Canvas::allocate(a, None) else {
        return;
    };
    show(owner, quiet, c);
}
fn show(owner: HWND, quiet: bool, c: Canvas) {
    let a = c.screen;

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
            return;
        }
        // A monitor may disappear while copying the desktop or creating the HWND.
        if !placement::ready(hwnd, a) {
            DestroyWindow(hwnd);
            return;
        }
        CANVASES.with_borrow_mut(|m| m.insert(hwnd, c));
        ShowWindow(hwnd, if quiet { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(hwnd);
    }
}
fn exercise(index: usize, keep: bool) -> (HWND, u128, u128) {
    let start = std::time::Instant::now();
    open(null_mut(), true);
    unsafe {
        let h = CANVASES.with_borrow(|m| {
            m.iter()
                .find(|(_, c)| !c.pinned)
                .map(|(&h, _)| h)
                .unwrap_or(null_mut())
        });
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            std::process::exit(6)
        }
        let elapsed = start.elapsed();
        let screen = secondary().unwrap();
        for (msg, w, l) in [
            (WM_LBUTTONDOWN, 0, 0x00640064),
            (WM_LBUTTONUP, 0, 0x015e0258),
            (WM_LBUTTONDOWN, 0, 0x00c800c8),
            (WM_LBUTTONUP, 0, 0x00c801f4),
            (WM_CHAR, '中' as usize, 0),
        ] {
            SendMessageW(h, msg, w, l);
        }
        if keep {
            SendMessageW(h, WM_CHAR, (48 + index) as _, 0);
        }
        let pin_start = std::time::Instant::now();
        SendMessageW(h, WM_KEYDOWN, VK_RETURN as _, 0);
        UpdateWindow(h);
        let pin_time = pin_start.elapsed().as_micros();
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let mut ok = false;
        update(h, |c| {
            ok = c.pinned
                && r.left == screen.left + 100
                && r.top == screen.top + 100
                && r.right - r.left == 500
                && r.bottom - r.top == 250
                && c.caption.first() == Some(&('中' as u16))
                && GetPixel(c.dc, 200, 100) == 0x1644cd;
        });
        if !keep {
            DestroyWindow(h);
        }
        if !ok || CANVASES.with_borrow(|m| m.contains_key(&h) != keep) {
            std::process::exit(7)
        }
        (h, elapsed.as_micros(), pin_time)
    }
}
pub fn smoke(index: usize) {
    use windows_sys::Win32::System::Threading::*;
    let (_, elapsed, pin) = exercise(index, false);
    unsafe {
        println!(
            "{index},{elapsed},{pin},{},{}",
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

fn private_bytes() -> usize {
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
    unsafe {
        assert_ne!(
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut info as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                size_of_val(&info) as _
            ),
            0
        );
    }
    info.PrivateUsage
}

fn pump(ms: u32) {
    let start = std::time::Instant::now();
    let duration = std::time::Duration::from_millis(ms as u64);
    unsafe {
        let mut msg = MSG::default();
        while start.elapsed() < duration {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let left = duration.saturating_sub(start.elapsed());
            MsgWaitForMultipleObjects(
                0,
                std::ptr::null(),
                0,
                left.as_millis() as u32 + 1,
                QS_ALLINPUT,
            );
        }
    }
}

pub fn pin_lab() {
    let screen = secondary().expect("secondary required");
    assert!(
        screen.right - screen.left >= 1000 && screen.bottom - screen.top >= 1250,
        "secondary too small for ten non-overlapping pins"
    );
    let initial = private_bytes();
    let mut pins = vec![];
    for i in 0..10 {
        let (hwnd, _, _) = exercise(i, true);
        let x = screen.left + ((screen.right - screen.left - 500) * (i as i32 % 2)).max(0);
        let y = screen.top + (screen.bottom - screen.top - 250) * (i as i32 / 2) / 4;
        unsafe {
            assert_ne!(
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE),
                0
            );
        }
        pins.push(hwnd);
    }
    let counters = || {
        CANVASES.with_borrow(|all| {
            assert_eq!(all.len(), 10);
            assert!(
                all.values()
                    .all(|v| v.pinned && v.screen.w == 500 && v.screen.h == 250)
            );
            let labels: std::collections::HashSet<_> = all.values().map(|v| &v.caption).collect();
            assert_eq!(labels.len(), 10);
            all.values().map(|v| v.paints).sum::<u64>()
        })
    };
    pump(300);
    let before = counters();
    let live = private_bytes();
    pump(5000);
    let after = counters();
    hit_test(pins[0]);
    for hwnd in pins {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    assert!(CANVASES.with_borrow(|m| m.is_empty()));
    println!(
        "count=10 crop_bytes={} private_before={initial} private_live={live} private_after={} static_5s_paints={}",
        500 * 250 * 4 * 10,
        private_bytes(),
        after - before
    );
}

// No mouse movement, synthetic system input, or interaction with a foreign HWND.
fn hit_test(pin: HWND) {
    unsafe {
        let mut r = RECT::default();
        assert_ne!(GetWindowRect(pin, &mut r), 0);
        let point = POINT {
            x: r.left + 50,
            y: r.top + 50,
        };
        let under = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("BUTTON"),
            w!("受控命中目标"),
            WS_POPUP,
            r.left,
            r.top,
            200,
            100,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        assert!(!under.is_null());
        assert_ne!(
            SetWindowPos(
                under,
                pin,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW
            ),
            0
        );
        pump(50);
        assert_eq!(WindowFromPoint(point), pin);
        SendMessageW(pin, WM_RBUTTONUP, 0, 0);
        pump(50);
        let hit = WindowFromPoint(point);
        let through = hit == under;
        println!(
            "hotkey_and_pass={} hit_pin={}",
            CANVASES.with_borrow(|m| m.get(&pin).is_some_and(|c| c.pass)),
            hit == pin
        );
        if CANVASES.with_borrow(|m| m.get(&pin).is_some_and(|c| c.pass)) {
            SendMessageW(pin, WM_HOTKEY, 3, 0);
        }
        pump(50);
        let restored = WindowFromPoint(point) == pin;
        DestroyWindow(under);
        println!("hit_through={through} hit_restored={restored}");
        assert!(
            through && restored,
            "check pass-through style and recovery key availability"
        );
    }
}

pub fn recovery() {
    for i in 0..5 {
        exercise(i, false);
    }
    pump(1000);
    let before = private_bytes();
    println!("warmup=5 before_bytes={before}");
    println!("iteration,capture_to_update_us,pin_to_update_us,gdi_objects,user_objects");
    for i in 0..100 {
        smoke(i);
    }
    let at = std::time::Instant::now();
    for delay in [0, 30, 300, 600] {
        let duration = std::time::Duration::from_secs(delay);
        while at.elapsed() < duration {
            pump(duration.saturating_sub(at.elapsed()).as_millis() as u32 + 1);
        }
        let bytes = private_bytes();
        println!(
            "idle_ms={} private_bytes={} delta_bytes={}",
            at.elapsed().as_millis(),
            bytes,
            bytes as i64 - before as i64
        );
        if delay == 600 && bytes > before + 20 * 1024 * 1024 {
            std::process::exit(8)
        }
    }
}
