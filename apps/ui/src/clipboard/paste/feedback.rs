//! The GPUI panel stays hidden and keeps its normal size and focus policy.
//! A transient, click-through surface shows no clipboard data and expires
//! with its owning task, without allocating another GPUI renderer.
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("Highlighter.Native.ClipboardPasteResult");
// Four COLORREFs in the window's extra bytes, no borrowed GPUI objects.
const BACKGROUND: i32 = 0;
const TEXT: i32 = 4;
const MUTED: i32 = 8;
const ACCENT: i32 = 12;
pub(super) struct Popup(HWND);

impl Popup {
    pub(super) fn show(panel: HWND, cancelled: bool, p: crate::palette::Palette) -> Option<Self> {
        unsafe {
            let mut bounds = RECT::default();
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            if IsWindowVisible(panel) != 0
                || GetWindowRect(panel, &mut bounds) == 0
                || GetMonitorInfoW(
                    MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) == 0
            {
                return None;
            }
            let work = monitor.rcWork;
            let width = (bounds.right - bounds.left).min(work.right - work.left);
            let height = ((148 * GetDpiForWindow(panel).max(96) as i32 + 48) / 96)
                .min(work.bottom - work.top);
            if width <= 0 || height <= 0 {
                return None;
            }
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                hInstance: instance,
                cbWndExtra: ACCENT + 4,
                lpszClassName: CLASS,
                lpfnWndProc: Some(window_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return None;
            }
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_LAYERED,
                CLASS,
                platform_win::wide(platform_win::locale::tr("粘贴结果")).as_ptr(),
                WS_POPUP,
                bounds.left.clamp(work.left, work.right - width),
                bounds.top.clamp(work.top, work.bottom - height),
                width,
                height,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return None;
            }
            let popup = Self(hwnd);
            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return None;
            }
            // The sign distinguishes cancellation; the magnitude is remaining
            // time in milliseconds. The window procedure never owns a pointer.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, if cancelled { -4000 } else { 4000 });
            for (offset, ink) in [
                (BACKGROUND, p.panel),
                (TEXT, p.text),
                (MUTED, p.muted),
                (ACCENT, p.accent),
            ] {
                let color = u32::from(ink).swap_bytes() & 0x00ff_ffff;
                SetWindowLongW(hwnd, offset, color as i32);
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(popup)
        }
    }

    pub(super) fn remaining(&self, ms: u32) {
        unsafe {
            let sign = GetWindowLongPtrW(self.0, GWLP_USERDATA).signum();
            SetWindowLongPtrW(self.0, GWLP_USERDATA, sign * ms.max(1) as isize);
            let mut bar = RECT::default();
            GetClientRect(self.0, &mut bar);
            bar.top = bar.bottom - thickness(self.0);
            InvalidateRect(self.0, &bar, 0);
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn thickness(hwnd: HWND) -> i32 {
    (2 * unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 + 48) / 96
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
            WM_NCHITTEST => HTTRANSPARENT as _,
            WM_CLOSE => {
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut area = RECT::default();
                GetClientRect(hwnd, &mut area);
                let remaining = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                let color = |slot| GetWindowLongW(hwnd, slot) as u32;
                let brush = GetStockObject(DC_BRUSH);
                SetDCBrushColor(dc, color(BACKGROUND));
                FillRect(dc, &area, brush);
                let top = area.bottom - thickness(hwnd);
                if paint.rcPaint.top < top {
                    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                    let px = |n: i32| (n * dpi + 48) / 96;
                    SetBkMode(dc, TRANSPARENT as _);
                    let label = |text: &str,
                                 size: i32,
                                 bold: bool,
                                 ink: u32,
                                 mut rect: RECT,
                                 flags: u32| {
                        let font = CreateFontW(
                            -px(size),
                            0,
                            0,
                            0,
                            if bold { 600 } else { 400 },
                            0,
                            0,
                            0,
                            DEFAULT_CHARSET as _,
                            OUT_DEFAULT_PRECIS as _,
                            CLIP_DEFAULT_PRECIS as _,
                            CLEARTYPE_QUALITY as _,
                            DEFAULT_PITCH as _,
                            w!("Microsoft YaHei UI"),
                        );
                        let old = SelectObject(dc, font);
                        SetTextColor(dc, ink);
                        DrawTextW(
                            dc,
                            platform_win::wide(platform_win::locale::tr(text)).as_ptr(),
                            -1,
                            &mut rect,
                            flags | DT_NOPREFIX,
                        );
                        SelectObject(dc, old);
                        DeleteObject(font);
                    };
                    label(
                        "Highlighter",
                        11,
                        true,
                        color(ACCENT),
                        RECT {
                            left: px(18),
                            top: px(13),
                            ..area
                        },
                        DT_SINGLELINE,
                    );
                    let mid = area.right / 2;
                    SetDCBrushColor(dc, 0x2c84c3);
                    let old = SelectObject(dc, brush);
                    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
                    Ellipse(dc, mid - px(4), px(39), mid + px(4), px(47));
                    SelectObject(dc, pen);
                    SelectObject(dc, old);
                    label(
                        if remaining < 0 {
                            super::CANCELLED
                        } else {
                            super::COPIED
                        },
                        13,
                        false,
                        color(TEXT),
                        RECT {
                            left: px(22),
                            right: area.right - px(22),
                            top: px(59),
                            bottom: px(100),
                        },
                        DT_CENTER | DT_WORDBREAK,
                    );
                    label(
                        "粘贴结果",
                        9,
                        false,
                        color(MUTED),
                        RECT {
                            top: px(102),
                            ..area
                        },
                        DT_CENTER | DT_SINGLELINE,
                    );
                }
                area.top = top;
                area.right = area.right * remaining.unsigned_abs().min(4000) as i32 / 4000;
                SetDCBrushColor(dc, color(ACCENT));
                FillRect(dc, &area, brush);
                EndPaint(hwnd, &paint);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
