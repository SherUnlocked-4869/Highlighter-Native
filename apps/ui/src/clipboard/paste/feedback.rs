//! The GPUI panel stays hidden and keeps its normal size and focus policy.
//! A transient, click-through surface shows no clipboard data and expires
//! with its owning task, without allocating another GPUI renderer.
use platform_win::{corners, layered::Layer, locale::tr, toolbar_text};
use std::ptr::null_mut;
#[cfg(test)]
mod tests;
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
pub(super) const DURATION: u32 = 4000;
const HEIGHT: i32 = 120;

pub(super) struct Popup {
    hwnd: HWND,
    frame: Frame,
}

fn placement(panel: RECT, work: RECT, dpi: i32) -> Option<RECT> {
    let px = |n: i32| (n * dpi + 48) / 96;
    let width = (panel.right - panel.left)
        .clamp(px(284), px(480))
        .min(work.right - work.left);
    let height = px(HEIGHT).min(work.bottom - work.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let left =
        (panel.left + (panel.right - panel.left - width) / 2).clamp(work.left, work.right - width);
    let top = panel.top.clamp(work.top, work.bottom - height);
    Some(RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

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
            let dpi = GetDpiForWindow(panel).clamp(96, 480) as i32;
            let rect = placement(bounds, work, dpi)?;
            let frame = Frame::new(
                rect.right - rect.left,
                rect.bottom - rect.top,
                dpi,
                cancelled,
                Style::from_palette(p),
            )?;
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                hInstance: instance,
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
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return None;
            }
            let popup = Self { hwnd, frame };
            // A complete alpha frame must be available before the first
            // ShowWindow. No temporary rectangular background or title flash.
            if !popup.frame.layer.present(hwnd, None) {
                return None;
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(popup)
        }
    }

    pub(super) fn remaining(&mut self, ms: u32) {
        if let Some(dirty) = self.frame.advance(ms) {
            unsafe {
                self.frame.layer.present(self.hwnd, Some(dirty));
            }
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Clone, Copy)]
struct Style {
    surface: u32,
    ink: u32,
    muted: u32,
    line: u32,
    accent: u32,
    danger: u32,
    radius: i32,
    contrast: bool,
}

impl Style {
    fn from_palette(p: crate::palette::Palette) -> Self {
        let rgb = |c: gpui::Rgba| u32::from(c) >> 8;
        Self {
            surface: rgb(p.surface),
            ink: rgb(p.text),
            muted: rgb(p.muted),
            line: rgb(p.line),
            accent: rgb(p.accent),
            danger: rgb(p.danger),
            radius: f32::from(p.radius).round().clamp(0., 12.) as i32,
            contrast: crate::tones::high_contrast(),
        }
    }
}

struct Frame {
    layer: Layer,
    track: RECT,
    end: i32,
    track_color: u32,
}

// Keep the action on its own line instead of leaving the final word alone
// on narrow panels. Use the translated text, including its punctuation.
fn message(cancelled: bool) -> String {
    let text = tr(if cancelled {
        super::CANCELLED
    } else {
        super::COPIED
    });
    if let Some((reason, action)) = text.rsplit_once(". ") {
        return format!("{reason}.\n{action}");
    }
    let separator = if cancelled { '，' } else { '。' };
    if let Some((reason, action)) = text.split_once(separator)
        && !action.is_empty()
    {
        return format!("{reason}{separator}\n{action}");
    }
    text.to_owned()
}

impl Frame {
    fn new(w: i32, h: i32, dpi: i32, cancelled: bool, style: Style) -> Option<Self> {
        let px = |n: i32| (n * dpi + 48) / 96;
        let mut layer = Layer::new(w, h)?;
        let margin = px(18);
        let right = w - margin;
        if right <= margin || h < px(84) {
            return None;
        }
        let header = RECT {
            left: margin,
            top: px(14),
            right,
            bottom: px(39),
        };
        let track = RECT {
            left: margin,
            top: h - px(15),
            right,
            bottom: h - px(12),
        };
        let body = RECT {
            left: margin,
            top: px(47),
            right,
            bottom: track.top - px(6),
        };
        let accent = if cancelled {
            style.danger
        } else {
            style.accent
        };
        let dc = layer.dc();
        layer.pixels()?.fill(style.surface);
        // Only fixed, localized result strings are drawn. The clipboard
        // content and destination name never enter this transient surface.
        let scale = toolbar_text::scale(px(14));
        let mut mask = toolbar_text::Mask::new(
            (right - margin) * scale,
            (body.bottom - body.top).max(header.bottom - header.top) * scale,
        )?;
        let mut label = |text: &str, size: i32, ink: u32, r: RECT, flags: u32| unsafe {
            let font = CreateFontW(
                -px(size) * scale,
                0,
                0,
                0,
                if size == 14 { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                OUT_DEFAULT_PRECIS as _,
                CLIP_DEFAULT_PRECIS as _,
                ANTIALIASED_QUALITY as _,
                DEFAULT_PITCH as _,
                w!("Microsoft YaHei UI"),
            );
            if font.is_null() {
                return false;
            }
            let drawn = mask
                .draw(
                    font,
                    &platform_win::wide(text),
                    flags,
                    (r.right - r.left) * scale,
                    (r.bottom - r.top) * scale,
                )
                .is_some_and(|glyphs| glyphs.blend(dc, r, ink, scale));
            DeleteObject(font);
            drawn
        };
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let show_brand = w >= px(260);
        let title = if show_brand {
            RECT {
                right: right - px(86),
                ..header
            }
        } else {
            header
        };
        if !label(tr("粘贴结果"), 14, accent, title, single)
            || (show_brand
                && !label(
                    "Highlighter",
                    11,
                    style.muted,
                    RECT {
                        left: right - px(84),
                        ..header
                    },
                    single | DT_RIGHT,
                ))
            || !label(
                &message(cancelled),
                13,
                style.ink,
                body,
                DT_WORDBREAK | DT_END_ELLIPSIS,
            )
        {
            return None;
        }
        let pixels = layer.pixels()?;
        let radius = if style.contrast {
            0
        } else {
            px(style.radius) as usize
        };
        corners::premultiply(pixels, w as usize, radius, Some(style.line));
        for y in track.top..track.bottom {
            pixels[(w * y + track.left) as usize..(w * y + track.right) as usize]
                .fill(0xff000000 | accent);
        }
        Some(Self {
            layer,
            track,
            end: track.right,
            track_color: 0xff000000
                | if style.contrast {
                    style.surface
                } else {
                    style.line
                },
        })
    }

    // The monotonic countdown only clears the newly elapsed strip. Text,
    // corners and the rest of the backing store stay intact between ticks.
    fn advance(&mut self, ms: u32) -> Option<RECT> {
        let w = self.layer.size().cx;
        let end = self.track.left
            + (self.track.right - self.track.left) * ms.min(DURATION) as i32 / DURATION as i32;
        if end >= self.end {
            return None;
        }
        let dirty = RECT {
            left: end,
            right: self.end,
            ..self.track
        };
        let pixels = self.layer.pixels()?;
        for y in dirty.top..dirty.bottom {
            pixels[(w * y + dirty.left) as usize..(w * y + dirty.right) as usize]
                .fill(self.track_color);
        }
        self.end = end;
        Some(dirty)
    }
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
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
