//! Native input and DIB checks in the negative-Y strip of a secondary display.
//! Never send system input, touch the clipboard, or persist a captured pixel.
use super::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

const W: i32 = 480;
const H: i32 = 144;
const CHART: *const u16 = w!("Highlighter.Native.EdgeChart");
const COLORS: [u32; 4] = [0x183450, 0x507418, 0x802862, 0x105c30];
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmFlush() -> i32;
}

fn rgb(colorref: u32) -> u32 {
    0xff000000 | (colorref & 255) << 16 | colorref & 0xff00 | (colorref >> 16) & 255
}
fn expected(x: i32, y: i32) -> u32 {
    rgb(COLORS[usize::from(x >= W / 2) + 2 * usize::from(y >= H / 2)])
}

unsafe extern "system" fn paint(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        for i in 0..4 {
            let x = i % 2 * W / 2;
            let y = i / 2 * H / 2;
            SetDCBrushColor(dc, COLORS[i as usize]);
            FillRect(
                dc,
                &RECT {
                    left: x,
                    top: y,
                    right: x + W / 2,
                    bottom: y + H / 2,
                },
                GetStockObject(DC_BRUSH),
            );
        }
        EndPaint(hwnd, &ps);
        0
    }
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn chart(rect: Area) -> Window {
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let class = WNDCLASSW {
            lpfnWndProc: Some(paint),
            lpszClassName: CHART,
            hInstance: instance,
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let h = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CHART,
            CHART,
            WS_POPUP,
            rect.x,
            rect.y,
            W,
            H,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        assert!(!h.is_null());
        let win = Window(h);
        check_rect(h, rect);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        InvalidateRect(h, null_mut(), 0);
        UpdateWindow(h);
        assert_eq!(DwmFlush(), 0);
        win
    }
}
fn check_rect(hwnd: HWND, a: Area) {
    let s = secondary().expect("secondary disconnected");
    let mut r = RECT::default();
    let mut pid = 0;
    unsafe {
        assert_ne!(GetWindowThreadProcessId(hwnd, &mut pid), 0);
        assert_eq!(pid, std::process::id());
        assert_ne!(GetWindowRect(hwnd, &mut r), 0);
    }
    assert!(
        r.left >= s.left
            && r.top >= s.top
            && r.right <= s.right
            && r.bottom <= s.bottom
            && r.bottom <= 0
    );
    assert_eq!(
        (r.left, r.top, r.right - r.left, r.bottom - r.top),
        (a.x, a.y, a.w, a.h)
    );
}

// Physical pixels stay authoritative. Round only on returning to physical space.
#[derive(Clone, Copy)]
struct Scale {
    origin: Pt,
    dpi: u32,
}
impl Scale {
    fn logical(self, point: Pt) -> (f64, f64) {
        let factor = 96. / f64::from(self.dpi);
        (
            f64::from(point.0 - self.origin.0) * factor,
            f64::from(point.1 - self.origin.1) * factor,
        )
    }
    fn desktop(self, point: (f64, f64)) -> Pt {
        let factor = f64::from(self.dpi) / 96.;
        (
            (point.0 * factor).round() as i32 + self.origin.0,
            (point.1 * factor).round() as i32 + self.origin.1,
        )
    }
}
fn verify_scale(s: Scale) {
    for p in [(1, 1), (479, 143), (71, 95), (0, 0), (479, 0), (0, 143)] {
        let pt = (s.origin.0 + p.0, s.origin.1 + p.1);
        assert_eq!(s.desktop(s.logical(pt)), pt);
    }
}
#[test]
fn scale_round_trip() {
    for origin in [(-1920, -300), (3840, -170), (0, 0)] {
        for dpi in [96, 120, 144, 192] {
            let s = Scale { origin, dpi };
            verify_scale(s);
            assert_eq!(
                s.desktop((96., 48.)),
                (origin.0 + dpi as i32, origin.1 + dpi as i32 / 2)
            );
        }
    }
}

fn cases() -> [(Pt, Pt, Area); 4] {
    [
        (
            (448, 136),
            (-17, 8),
            Area {
                x: 0,
                y: 8,
                w: 448,
                h: 128,
            },
        ),
        (
            (32, 136),
            (512, 8),
            Area {
                x: 32,
                y: 8,
                w: 448,
                h: 128,
            },
        ),
        (
            (464, 128),
            (16, -24),
            Area {
                x: 16,
                y: 0,
                w: 448,
                h: 128,
            },
        ),
        (
            (464, 16),
            (16, 192),
            Area {
                x: 16,
                y: 16,
                w: 448,
                h: 128,
            },
        ),
    ]
}
#[test]
fn clamp_each_edge() {
    let r = Area {
        x: 3840,
        y: -170,
        w: W,
        h: H,
    };
    for (a, b, crop) in cases() {
        assert_eq!(area(a, b, r), crop);
        assert_eq!(area(b, a, r), crop);
    }
}

fn send(h: HWND, msg: u32, (x, y): Pt) {
    let packed = (x as u16 as isize) | (isize::from(y as i16) << 16);
    unsafe {
        SendMessageW(h, msg, 0, packed);
    }
}

fn snapshot(h: HWND) -> Vec<u8> {
    CANVASES.with_borrow(|all| {
        let packed = dib::Packed::render(&all[&h]).expect("pack copy");
        packed.inspect(|bytes| bytes.to_vec()).expect("lock copy")
    })
}
fn pixel_dib(bytes: &[u8], a: Area, x: i32, y: i32) -> u32 {
    let i = 40 + ((a.h - 1 - y) * a.w + x) as usize * 4;
    u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap())
}
fn with_pixels(canvas: &Canvas, check: impl FnOnce(&[u32])) {
    unsafe {
        let mut section = DIBSECTION::default();
        assert_eq!(
            GetObjectW(
                canvas.bmp,
                size_of::<DIBSECTION>() as _,
                (&mut section as *mut DIBSECTION).cast()
            ),
            size_of::<DIBSECTION>() as i32
        );
        assert!(!section.dsBm.bmBits.is_null());
        assert_ne!(GdiFlush(), 0);
        let n = (canvas.screen.w * canvas.screen.h) as usize;
        check(std::slice::from_raw_parts(section.dsBm.bmBits.cast(), n));
    }
}

fn verify_pin(h: HWND, a: Area, bytes: &[u8]) -> usize {
    assert_eq!(bytes.len(), 40 + (a.w * a.h * 4) as usize);
    let header = unsafe { bytes.as_ptr().cast::<BITMAPINFOHEADER>().read_unaligned() };
    assert_eq!(
        (
            header.biSize,
            header.biWidth,
            header.biHeight,
            header.biBitCount,
            header.biPlanes,
            header.biCompression
        ),
        (40, a.w, a.h, 32, 1, BI_RGB)
    );
    assert_eq!(header.biSizeImage, (a.w * a.h * 4) as u32);
    let window = unsafe {
        let dc = GetDC(h);
        assert!(!dc.is_null());
        let bitmap = Canvas::allocate(Area { x: 0, y: 0, ..a }, Some(dc));
        ReleaseDC(h, dc);
        bitmap.unwrap()
    };
    let mut glyphs = [0u16; 2];
    unsafe {
        let saved = SaveDC(window.dc);
        assert_ne!(saved, 0);
        dib::select_caption_font(window.dc);
        assert_eq!(
            GetGlyphIndicesW(
                window.dc,
                w!("中文"),
                2,
                glyphs.as_mut_ptr(),
                GGI_MARK_NONEXISTING_GLYPHS
            ),
            2
        );
        RestoreDC(window.dc, saved);
    }
    assert!(
        glyphs.iter().all(|&id| id != 0 && id != u16::MAX) && glyphs[0] != glyphs[1],
        "missing CJK glyphs"
    );
    let mut ink = [0usize; 2];
    with_pixels(&window, |pixels| {
        for y in 0..a.h {
            for x in 0..a.w {
                let value = pixel_dib(bytes, a, x, y);
                assert_eq!(value >> 24, 255);
                assert_eq!(
                    value,
                    pixels[(y * a.w + x) as usize],
                    "copy differs at {x},{y}"
                );
                if (6..54).contains(&x) && (6..36).contains(&y) {
                    if value & 0xffffff == 0xffffff {
                        ink[usize::from(x >= 24)] += 1;
                    }
                } else if !(68..=76).contains(&y) {
                    assert_eq!(
                        value,
                        expected(x + a.x, y + a.y),
                        "unexpected overlay at {x},{y}"
                    );
                }
            }
        }
    });
    assert!(ink.iter().all(|&v| v > 6), "missing visible caption");
    assert_eq!(pixel_dib(bytes, a, 135, 72), rgb(0x1644cd));
    ink.iter().sum()
}

pub fn edges() {
    let s = secondary().expect("secondary required");
    assert!(
        s.right - s.left >= W + 16 && s.bottom - s.top >= H + 16 && s.top + H + 8 <= 0,
        "requires negative-Y secondary strip"
    );
    let r = Area {
        x: s.left + 8,
        y: s.top + 8,
        w: W,
        h: H,
    };
    let before = unsafe { GetForegroundWindow() };
    let chart = chart(r);
    let dpi = unsafe { GetDpiForWindow(chart.0) };
    assert_ne!(dpi, 0);
    let scale = Scale {
        origin: (s.left, s.top),
        dpi,
    };
    verify_scale(scale);
    for (i, (from, to, a)) in cases().into_iter().enumerate() {
        check_rect(chart.0, r);
        assert_eq!(unsafe { DwmFlush() }, 0);
        for (x, y) in [
            (0, 0),
            (W - 1, 0),
            (0, H - 1),
            (W - 1, H - 1),
            (W / 2, H / 2),
        ] {
            assert_eq!(
                unsafe {
                    WindowFromPoint(POINT {
                        x: r.x + x,
                        y: r.y + y,
                    })
                },
                chart.0
            );
        }
        let c = Canvas::allocate(r, None).expect("chart capture");
        with_pixels(&c, |pixels| {
            assert!(
                pixels
                    .iter()
                    .enumerate()
                    .all(|(n, p)| *p == expected(n as i32 % W, n as i32 / W)),
                "chart occluded or color transformed"
            );
        });
        show(null_mut(), true, c);
        let h = CANVASES.with_borrow(|all| *all.keys().next().expect("editor"));
        let editor = Window(h);
        check_rect(h, r);
        assert_eq!(unsafe { GetDpiForWindow(h) }, dpi);
        send(h, WM_LBUTTONDOWN, from);
        send(h, WM_LBUTTONUP, to);
        CANVASES.with_borrow(|all| assert_eq!(all[&h].selection, a));
        send(h, WM_LBUTTONDOWN, (a.x + 51, a.y + 72));
        // Ink is an undoable overlay until pinning. Inspect the same composite
        // that is copied, before mouse-up and without a mouse-move event.
        assert_eq!(pixel_dib(&snapshot(h), a, 51, 72), rgb(0x1644cd));
        send(h, WM_LBUTTONUP, (a.x + 196, a.y + 72));
        for unit in "中文".encode_utf16() {
            unsafe {
                SendMessageW(h, WM_CHAR, unit.into(), 0);
            }
        }
        let packed = snapshot(h);
        unsafe {
            SendMessageW(h, WM_KEYDOWN, VK_RETURN as _, 0);
            UpdateWindow(h);
            assert_eq!(DwmFlush(), 0);
        }
        let screen = Area {
            x: r.x + a.x,
            y: r.y + a.y,
            ..a
        };
        check_rect(h, screen);
        let mut point = POINT { x: 51, y: 72 };
        assert_ne!(unsafe { ClientToScreen(h, &mut point) }, 0);
        let origin = scale.logical((screen.x, screen.y));
        let from_logical = scale.desktop((
            origin.0 + 51. * 96. / f64::from(dpi),
            origin.1 + 72. * 96. / f64::from(dpi),
        ));
        assert_eq!(from_logical, (point.x, point.y));
        assert!(snapshot(h) == packed, "DIB changed on pin");
        let ink = verify_pin(h, a, &packed);
        drop(editor);
        assert_eq!(unsafe { GetForegroundWindow() }, before);
        println!(
            "edge={i} origin={},{} size={}x{} dpi={dpi} opaque_pixels={} white_caption_pixels={ink} first_mark=ok packed_equal=ok",
            screen.x,
            screen.y,
            a.w,
            a.h,
            a.w * a.h
        );
    }
}
