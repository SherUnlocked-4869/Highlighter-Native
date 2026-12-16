use platform_win::{secondary, wide};
use std::{cell::Cell, io, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, Storage::Xps::PrintWindow, System::LibraryLoader::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};
pub const WIDTH: i32 = 640;
pub const HEIGHT: i32 = 360;
pub const FPS: u32 = 15;
const CLASS: *const u16 = w!("Highlighter.Native.MediaChart");
thread_local! {static FRAME:Cell<u32>=const{Cell::new(0)};}

fn paint(dc: HDC) {
    let n = FRAME.get();
    let text = wide(&format!(
        "Highlighter    /    {n:05}     {:02}:{:02}",
        n / FPS / 60,
        n / FPS % 60
    ));
    unsafe {
        let old = SelectObject(dc, GetStockObject(DC_BRUSH));
        let mut r = RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        SetDCBrushColor(dc, 0x302216);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        SetTextColor(dc, 0xffffff);
        SetBkMode(dc, TRANSPARENT as _);
        TextOutW(dc, 40, 100, text.as_ptr(), text.len() as i32 - 1);
        r.left = 40;
        r.right = 600;
        r.top = 160;
        r.bottom = 180;
        SetDCBrushColor(dc, 0x5d4731);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        r.right = 40 + ((n % FPS) * 560 / FPS) as i32;
        SetDCBrushColor(dc, 0x55cfff);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        if n.is_multiple_of(FPS) {
            PatBlt(dc, 40, 210, 40, 40, WHITENESS);
        }
        for bit in 0..24 {
            if n & (1 << bit) != 0 {
                PatBlt(dc, 40 + bit * 20, 280, 16, 16, WHITENESS);
            }
        }
        SelectObject(dc, old);
    }
}
unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_PRINTCLIENT => paint(wp as HDC),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(dc);
                EndPaint(hwnd, &ps);
            }
            WM_DISPLAYCHANGE => {
                DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}
pub struct Chart {
    pub hwnd: HWND,
    pub dc: HDC,
    old: HGDIOBJ,
    bmp: HBITMAP,
    pub bits: *mut u8,
}
impl Chart {
    pub fn new() -> io::Result<Self> {
        let screen = secondary().ok_or(io::Error::other("secondary required"))?;
        if screen.right - screen.left < WIDTH || screen.bottom - screen.top < HEIGHT {
            return Err(io::Error::other("secondary too small"));
        }
        unsafe {
            let inst = GetModuleHandleW(null_mut());
            let wc = WNDCLASSW {
                hInstance: inst,
                lpszClassName: CLASS,
                lpfnWndProc: Some(callback),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Highlighter · Media"),
                WS_POPUP,
                (screen.left + screen.right - WIDTH) / 2,
                (screen.top + screen.bottom - HEIGHT) / 2,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                inst,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biWidth: WIDTH,
                    biHeight: -HEIGHT,
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biBitCount: 32,
                    biPlanes: 1,
                    ..Default::default()
                },
                ..Default::default()
            };
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let chart = Self {
                hwnd,
                dc,
                old,
                bmp,
                bits: bits.cast(),
            };
            if old.is_null() || bits.is_null() {
                return Err(io::Error::other("DIB allocation failed"));
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(chart)
        }
    }
    pub fn capture(&mut self, n: u32) -> io::Result<&[u8]> {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if IsWindow(self.hwnd) == 0 {
                return Err(io::Error::other("source closed"));
            }
            FRAME.set(n);
            InvalidateRect(self.hwnd, null_mut(), 0);
            UpdateWindow(self.hwnd);
            if PrintWindow(self.hwnd, self.dc, 1) == 0 {
                return Err(io::Error::other("window capture failed"));
            }
            GdiFlush();
            let bytes = std::slice::from_raw_parts(self.bits, (WIDTH * HEIGHT * 4) as usize);
            if (bytes[((220 * WIDTH + 50) * 4) as usize] > 230) != n.is_multiple_of(FPS) {
                return Err(io::Error::other("flash mismatch"));
            }
            Ok(bytes)
        }
    }
}
impl Drop for Chart {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}
